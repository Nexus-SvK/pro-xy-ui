//! Finding and starting the pro-xy process.
//!
//! pro-xy is a Node program. It is started detached, so it keeps running when the
//! window closes (like the legacy app did), and stopped over the socket with `kill`.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

pub const INSTALL_HINT: &str = "npm i -g pro-xy github:Nexus-SvK/pro-xy-ws-api#v1.0.0 github:Nexus-SvK/pro-xy-url-replace#v1.0.0 github:Nexus-SvK/pro-xy-delay#v1.0.0 pro-xy-header-replace pro-xy-cookie-replace pro-xy-auto-responder";

#[derive(Debug)]
pub enum ProxyError {
    /// No pro-xy executable at the configured path, bundled, or on PATH.
    NotFound {
        looked_in: String,
    },
    /// pro-xy is a Node script and no Node was found.
    NoNode,
    /// Something already accepts connections on the port.
    AlreadyRunning {
        port: u16,
    },
    /// pro-xy exited during startup.
    Exited {
        code: Option<i32>,
        stderr: String,
    },
    /// pro-xy kept running but never opened the port.
    NotListening {
        port: u16,
        stderr: String,
    },
    Spawn(std::io::Error),
}

impl fmt::Display for ProxyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { looked_in } => {
                write!(
                    f,
                    "pro-xy was not found ({looked_in}). Install it with:\n  {INSTALL_HINT}\nor set its path in the connection settings."
                )
            }
            Self::NoNode => write!(
                f,
                "pro-xy needs Node.js 22 or newer, and none was found (looked on PATH and in nvm, volta and the usual install folders). Install Node, then start again."
            ),
            Self::AlreadyRunning { port } => write!(
                f,
                "Something is already listening on port {port}; pro-xy may be running already."
            ),
            Self::Exited { code, stderr } => {
                let code = code.map_or_else(|| "a signal".to_owned(), |c| format!("code {c}"));
                write!(f, "pro-xy exited during startup with {code}.")?;
                if !stderr.trim().is_empty() {
                    write!(f, "\n{}", stderr.trim())?;
                }
                Ok(())
            }
            Self::NotListening { port, stderr } => {
                write!(f, "pro-xy started but is not listening on port {port}.")?;
                if !stderr.trim().is_empty() {
                    write!(f, "\n{}", stderr.trim())?;
                }
                Ok(())
            }
            Self::Spawn(e) => write!(f, "Cannot start pro-xy: {e}"),
        }
    }
}

impl std::error::Error for ProxyError {}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    pub pid: u32,
    pub path: String,
}

fn executable_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["pro-xy.cmd", "pro-xy.exe", "pro-xy"]
    } else {
        &["pro-xy"]
    }
}

/// Which pro-xy to run: the configured path if given, else the one bundled with the app
/// (`bundled`, if it exists), else the first `pro-xy` on `path_env` (the PATH value).
/// The bundled one comes first because it has the plugin versions this app expects.
pub fn find(
    configured: Option<&Path>,
    bundled: Option<&Path>,
    path_env: Option<OsString>,
) -> Result<PathBuf, ProxyError> {
    if let Some(p) = bundled.filter(|p| configured.is_none() && p.is_file()) {
        return Ok(p.to_owned());
    }
    if let Some(p) = configured {
        return if p.is_file() {
            Ok(p.to_owned())
        } else {
            Err(ProxyError::NotFound {
                looked_in: format!("configured path {}", p.display()),
            })
        };
    }
    let path_env = path_env.unwrap_or_default();
    for dir in std::env::split_paths(&path_env) {
        for name in executable_names() {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err(ProxyError::NotFound {
        looked_in: "not on PATH".to_owned(),
    })
}

/// True for a script run by Node (a `#!…node` first line, or a .js/.mjs/.cjs file).
pub fn is_node_script(path: &Path) -> bool {
    if matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("js" | "mjs" | "cjs")
    ) {
        return true;
    }
    let mut head = [0u8; 128];
    let n = fs::File::open(path)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
        .unwrap_or(0);
    let first = String::from_utf8_lossy(&head[..n]);
    let first = first.lines().next().unwrap_or("");
    first.starts_with("#!") && first.contains("node")
}

/// Version folders like `v22.3.0` sorted as numbers, newest last.
fn version_key(name: &str) -> Vec<u64> {
    name.trim_start_matches('v')
        .split('.')
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

/// A Node executable: on PATH, else in nvm (newest version), volta, or the usual folders.
/// Apps started from the desktop menu don't get the PATH that shells set up for nvm.
pub fn find_node(path_env: Option<OsString>, home: Option<&Path>) -> Option<PathBuf> {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    let path_env = path_env.unwrap_or_default();
    let mut candidates: Vec<PathBuf> = std::env::split_paths(&path_env)
        .map(|d| d.join(name))
        .collect();
    if let Some(home) = home {
        if let Ok(entries) = fs::read_dir(home.join(".nvm/versions/node")) {
            let mut versions: Vec<_> = entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            versions.sort_by_key(|v| version_key(v));
            candidates.extend(versions.iter().rev().map(|v| {
                home.join(".nvm/versions/node")
                    .join(v)
                    .join("bin")
                    .join(name)
            }));
        }
        candidates.push(home.join(".volta/bin").join(name));
        candidates.push(home.join(".local/bin").join(name));
    }
    for dir in ["/usr/local/bin", "/usr/bin", "/opt/homebrew/bin"] {
        candidates.push(Path::new(dir).join(name));
    }
    candidates.into_iter().find(|c| c.is_file())
}

/// True when something accepts TCP connections on `port` on this machine (IPv4 or IPv6).
pub fn is_listening(port: u16) -> bool {
    let addrs: [SocketAddr; 2] = [
        ([127, 0, 0, 1], port).into(),
        (std::net::Ipv6Addr::LOCALHOST, port).into(),
    ];
    addrs
        .iter()
        .any(|a| TcpStream::connect_timeout(a, Duration::from_millis(300)).is_ok())
}

/// Starts pro-xy detached and waits up to `wait` for it to open `port`.
/// Its stderr goes to a temp file, shown only if startup fails: pro-xy's plugins print
/// harmless deprecation warnings there, which the legacy app reported as errors.
/// `node` runs `bin` when it is a Node script, so the `#!/usr/bin/env node` line doesn't
/// depend on PATH.
pub fn start(
    bin: &Path,
    node: Option<&Path>,
    home: &Path,
    port: u16,
    wait: Duration,
) -> Result<Started, ProxyError> {
    if is_listening(port) {
        return Err(ProxyError::AlreadyRunning { port });
    }
    let err_path =
        std::env::temp_dir().join(format!("pro-xy-ui-start-{}-{port}.log", std::process::id()));
    let err_file = fs::File::create(&err_path).map_err(ProxyError::Spawn)?;

    let mut command = if is_node_script(bin) {
        let node = node.ok_or(ProxyError::NoNode)?;
        let mut c = Command::new(node);
        c.arg(bin);
        c
    } else {
        Command::new(bin)
    };
    command
        .current_dir(home)
        // pro-xy finds its config and log through HOME.
        .env("HOME", home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(err_file);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0); // own process group: closing the window doesn't take pro-xy down
    }
    let mut child = command.spawn().map_err(ProxyError::Spawn)?;
    let pid = child.id();
    let read_err = || fs::read_to_string(&err_path).unwrap_or_default();

    let deadline = Instant::now() + wait;
    let outcome = loop {
        if let Ok(Some(status)) = child.try_wait() {
            break Err(ProxyError::Exited {
                code: status.code(),
                stderr: read_err(),
            });
        }
        if is_listening(port) {
            break Ok(Started {
                pid,
                path: bin.display().to_string(),
            });
        }
        if Instant::now() >= deadline {
            break Err(ProxyError::NotListening {
                port,
                stderr: read_err(),
            });
        }
        std::thread::sleep(Duration::from_millis(100));
    };

    if outcome.is_ok() {
        // Reap pro-xy when it exits later, so it doesn't linger as a zombie while the window is open.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    let _ = fs::remove_file(&err_path);
    outcome
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn kill(pid: u32) {
        let _ = Command::new("kill").arg(pid.to_string()).status();
    }

    #[test]
    fn finds_pro_xy_on_path_and_reports_a_bad_configured_path() {
        let dir = tempfile::tempdir().unwrap();
        let bin = script(dir.path(), "pro-xy", "exit 0");
        let path_env =
            std::env::join_paths(["/nonexistent", dir.path().to_str().unwrap()]).unwrap();
        assert_eq!(find(None, None, Some(path_env.clone())).unwrap(), bin);
        assert!(matches!(
            find(None, None, Some(OsString::from("/nonexistent"))),
            Err(ProxyError::NotFound { .. })
        ));
        // The bundled one wins over PATH, but not over a configured path.
        let bundled = script(dir.path(), "bundled-pro-xy", "exit 0");
        assert_eq!(
            find(None, Some(&bundled), Some(path_env.clone())).unwrap(),
            bundled
        );
        assert_eq!(find(Some(&bin), Some(&bundled), None).unwrap(), bin);
        let missing = dir.path().join("no-bundle");
        assert_eq!(find(None, Some(&missing), Some(path_env)).unwrap(), bin);
        let err = find(Some(&dir.path().join("missing")), None, None).unwrap_err();
        assert!(err.to_string().contains("npm i -g pro-xy"), "{err}");
    }

    #[test]
    fn a_proxy_that_crashes_reports_its_exit_code_and_stderr() {
        let dir = tempfile::tempdir().unwrap();
        let bin = script(
            dir.path(),
            "pro-xy",
            "echo 'Error: Cannot find module pro-xy-ws-api' >&2; exit 3",
        );
        let err = start(&bin, None, dir.path(), free_port(), Duration::from_secs(5)).unwrap_err();
        let text = err.to_string();
        assert!(
            matches!(err, ProxyError::Exited { code: Some(3), .. }),
            "{text}"
        );
        assert!(text.contains("Cannot find module pro-xy-ws-api"), "{text}");
    }

    #[test]
    fn a_proxy_that_opens_its_port_is_started_and_warnings_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let port = free_port();
        let bin = script(
            dir.path(),
            "pro-xy",
            &format!(
                "echo 'DeprecationWarning: util.isArray' >&2\nexec node -e \"require('http').createServer().listen({port})\""
            ),
        );
        let started = start(&bin, None, dir.path(), port, Duration::from_secs(10)).unwrap();
        assert!(is_listening(port));
        assert!(matches!(
            start(&bin, None, dir.path(), port, Duration::from_secs(1)),
            Err(ProxyError::AlreadyRunning { .. })
        ));
        kill(started.pid);
    }

    #[test]
    fn runs_node_scripts_through_the_node_it_was_given() {
        let dir = tempfile::tempdir().unwrap();
        let port = free_port();
        let path = dir.path().join("pro-xy");
        fs::write(
            &path,
            format!("#!/usr/bin/env node\nrequire('http').createServer().listen({port});\n"),
        )
        .unwrap();
        // Not executable and no PATH: only works when started as `node <script>`.
        assert!(is_node_script(&path));
        assert!(matches!(
            start(&path, None, dir.path(), port, Duration::from_secs(1)),
            Err(ProxyError::NoNode)
        ));
        let node = find_node(std::env::var_os("PATH"), None).expect("tests need node on PATH");
        let started = start(
            &path,
            Some(&node),
            dir.path(),
            port,
            Duration::from_secs(10),
        )
        .unwrap();
        assert!(is_listening(port));
        kill(started.pid);
        assert!(!is_node_script(&script(dir.path(), "native", "exit 0")));
    }

    #[test]
    fn finds_the_newest_nvm_node_when_path_has_none() {
        let home = tempfile::tempdir().unwrap();
        for v in ["v18.20.0", "v22.3.0", "v9.11.2"] {
            let bin = home.path().join(".nvm/versions/node").join(v).join("bin");
            fs::create_dir_all(&bin).unwrap();
            fs::write(bin.join("node"), "").unwrap();
        }
        let found = find_node(Some(OsString::from("/nonexistent")), Some(home.path())).unwrap();
        assert!(
            found.ends_with("v22.3.0/bin/node") || found.starts_with("/usr"),
            "{found:?}"
        );
        // With no system node in the usual folders, nvm's newest is the answer.
        if !Path::new("/usr/local/bin/node").exists() && !Path::new("/usr/bin/node").exists() {
            assert!(found.ends_with("v22.3.0/bin/node"));
        }
    }

    #[test]
    fn a_proxy_that_never_listens_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let bin = script(dir.path(), "pro-xy", "echo stuck >&2; exec sleep 30");
        let err = start(
            &bin,
            None,
            dir.path(),
            free_port(),
            Duration::from_millis(600),
        )
        .unwrap_err();
        assert!(matches!(err, ProxyError::NotListening { .. }), "{err}");
        assert!(err.to_string().contains("stuck"));
    }
}
