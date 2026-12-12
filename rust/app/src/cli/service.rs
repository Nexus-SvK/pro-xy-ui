//! `pro-xy-native service`: run `--headless` in the background as a systemd user service
//! (ADR-022). A user service runs as you, with your HOME and config, and needs no root; with
//! `--at-boot` (systemd "lingering") it starts at boot without anyone logging in.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use super::Args;

const UNIT: &str = "pro-xy-native.service";

fn unit_path() -> Result<PathBuf, String> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or("HOME is not set")?;
    Ok(config.join("systemd/user").join(UNIT))
}

/// The unit for `exe`.
pub fn unit_text(exe: &Path) -> String {
    format!(
        "[Unit]
Description=pro-xy proxy (pro-xy-native --headless)
Documentation=https://github.com/Nexus-SvK/pro-xy-ui/tree/rust-native/rust

[Service]
ExecStart=\"{}\" --headless
Restart=on-failure
RestartSec=3
# Also logged to ~/pro-xy-logs/pro-xy.log; follow traffic with `pro-xy-native tail`.

[Install]
WantedBy=default.target
",
        exe.display()
    )
}

/// Runs `cmd`, says what failed; true when it worked.
fn run_step(what: &str, cmd: &mut Command) -> bool {
    match cmd.output() {
        Ok(o) if o.status.success() => true,
        Ok(o) => {
            eprintln!(
                "{what} failed: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            );
            false
        }
        Err(e) => {
            eprintln!("{what} failed: {e}");
            false
        }
    }
}

fn systemctl(args: &[&str]) -> Command {
    let mut c = Command::new("systemctl");
    c.arg("--user").args(args);
    c
}

fn user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_default()
}

fn install(at_boot: bool) -> Result<ExitCode, String> {
    let exe = std::env::current_exe().map_err(|e| format!("can't find this program: {e}"))?;
    let path = unit_path()?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&path, unit_text(&exe)).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("Wrote {}", path.display());
    if !run_step(
        "systemctl --user daemon-reload",
        &mut systemctl(&["daemon-reload"]),
    ) {
        return Ok(ExitCode::FAILURE);
    }
    if !run_step(
        "Starting the service",
        &mut systemctl(&["enable", "--now", UNIT]),
    ) {
        println!("If the proxy's port is taken (the window's proxy, say), stop that first.");
        return Ok(ExitCode::FAILURE);
    }
    println!("The service is running and starts again when you log in.");
    if at_boot && lingering() {
        println!("It also starts at boot, before anyone logs in (already turned on).");
    } else if at_boot {
        let me = user();
        if run_step(
            "Starting at boot (loginctl enable-linger)",
            Command::new("loginctl").args(["enable-linger", &me]),
        ) {
            println!("It also starts at boot, before anyone logs in.");
        } else {
            println!(
                "To start it at boot, an administrator can run: sudo loginctl enable-linger {me}"
            );
        }
    } else {
        println!("To start it at boot without logging in: pro-xy-native service install --at-boot");
    }
    // The proxy needs a moment to open its socket.
    std::thread::sleep(std::time::Duration::from_millis(800));
    if let Some(s) = super::ask_status(&home()?) {
        println!(
            "Proxy: http://localhost:{} — follow it with `pro-xy-native tail`.",
            s.get("port")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Whether this user's services start at boot (systemd "lingering").
fn lingering() -> bool {
    Path::new("/var/lib/systemd/linger").join(user()).exists()
}

fn home() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME is not set".to_owned())
}

fn uninstall() -> Result<ExitCode, String> {
    let path = unit_path()?;
    if !path.exists() {
        println!(
            "The service isn't installed ({} doesn't exist).",
            path.display()
        );
        return Ok(ExitCode::SUCCESS);
    }
    run_step(
        "Stopping the service",
        &mut systemctl(&["disable", "--now", UNIT]),
    );
    std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    run_step(
        "systemctl --user daemon-reload",
        &mut systemctl(&["daemon-reload"]),
    );
    println!("Removed the service. (Starting at boot, if you turned it on, stays on for other");
    println!(
        "user services; turn it off with: loginctl disable-linger {})",
        user()
    );
    Ok(ExitCode::SUCCESS)
}

fn status() -> Result<ExitCode, String> {
    let installed = unit_path()?.exists();
    let active = Command::new("systemctl")
        .args(["--user", "is-active", UNIT])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|_| "unknown".into());
    let enabled = Command::new("systemctl")
        .args(["--user", "is-enabled", UNIT])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|_| "unknown".into());
    let linger = lingering();
    println!(
        "Service: {}{}",
        if installed {
            "installed"
        } else {
            "not installed"
        },
        if installed {
            format!(
                ", {active}, {enabled} at login{}",
                if linger { " and at boot" } else { "" }
            )
        } else {
            String::new()
        }
    );
    println!("Logs: journalctl --user -u {UNIT}   and ~/pro-xy-logs/pro-xy.log");
    Ok(if active == "active" {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let a = Args::parse(args, &["at-boot"])?;
    if let Some(bad) = a.unknown(&["at-boot"]) {
        return Err(format!("unknown option {bad}"));
    }
    match a.words.first().map(String::as_str) {
        Some("install") => install(a.has("at-boot")),
        Some("uninstall") | Some("remove") => uninstall(),
        Some("status") | None => status(),
        Some("print") => {
            // For a system-wide setup, or to read before installing.
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            print!("{}", unit_text(&exe));
            Ok(ExitCode::SUCCESS)
        }
        Some(other) => Err(format!(
            "unknown action {other:?}: use install [--at-boot], uninstall, status or print"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unit_runs_this_program_headless_and_restarts_on_failure() {
        let unit = unit_text(Path::new("/opt/pro xy/pro-xy-native"));
        assert!(unit.contains("ExecStart=\"/opt/pro xy/pro-xy-native\" --headless"));
        assert!(unit.contains("Restart=on-failure"));
        assert!(unit.contains("WantedBy=default.target"));
    }
}
