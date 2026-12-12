//! Commands for terminals and servers without a screen (ADR-022): `tail`, `status`, `rules`
//! and `service`. They work over plain SSH; `tail` and `status` reach a running proxy through
//! its control socket, `rules` edits ~/.pro-xyrc.json (which a running proxy reloads).

use std::collections::HashMap;
use std::path::Path;
use std::process::ExitCode;

pub mod rules;
mod service;
pub mod tail;

pub const COMMANDS: [&str; 5] = ["tail", "status", "rules", "service", "mcp"];

pub fn usage() -> &'static str {
    "Commands for terminals (also over SSH):
  pro-xy-native tail [--url REGEX] [--status 2xx|3xx|4xx|5xx|errors] [--method GET]
                     [--search TEXT] [--replaced] [--bodies] [--json]
                   follow the traffic of the running pro-xy, with the window's filters
  pro-xy-native status
                   whether a pro-xy runs here, on which port, since when
  pro-xy-native rules [list|check|add|remove|enable|disable] …
                   list and edit rules in ~/.pro-xyrc.json (pro-xy-native rules --help)
  pro-xy-native service [install [--at-boot]|uninstall|status|print]
                   run --headless in the background as a systemd user service
  pro-xy-native mcp
                   an MCP server for AI assistants on the running pro-xy: traffic,
                   HTTPS checks, rules (claude mcp add pro-xy -- pro-xy-native mcp)"
}

/// Arguments after the command: words, `--name value` options, and `--switch`es.
#[derive(Debug, Default)]
pub struct Args {
    pub words: Vec<String>,
    options: HashMap<String, Vec<String>>,
    switches: Vec<String>,
}

impl Args {
    /// Parses `args`; names in `switches` take no value, every other `--name` takes the next
    /// argument (which may start with `-`: a pattern, say).
    pub fn parse(args: &[String], switches: &[&str]) -> Result<Self, String> {
        let mut out = Self::default();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match a.strip_prefix("--") {
                Some(name) if switches.contains(&name) => out.switches.push(name.to_owned()),
                Some(name) => {
                    let value = it
                        .next()
                        .ok_or_else(|| format!("--{name} needs a value"))?
                        .clone();
                    out.options.entry(name.to_owned()).or_default().push(value);
                }
                None => out.words.push(a.clone()),
            }
        }
        Ok(out)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.options.get(name)?.last().map(String::as_str)
    }

    pub fn has(&self, name: &str) -> bool {
        self.switches.iter().any(|s| s == name)
    }

    /// Options given that `known` doesn't list, for a clear error.
    pub fn unknown(&self, known: &[&str]) -> Option<String> {
        self.options
            .keys()
            .chain(self.switches.iter())
            .find(|k| !known.contains(&k.as_str()))
            .map(|k| format!("--{k}"))
    }
}

pub fn run(command: &str, rest: &[String], home: &Path) -> ExitCode {
    let result = match command {
        "tail" => tail::run(rest, home),
        "status" => status(home),
        "rules" => rules::run(rest, home),
        "service" => service::run(rest),
        "mcp" => crate::mcp::run(rest, home),
        _ => Err(format!("unknown command {command}")),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("pro-xy-native {command}: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Asks the running proxy for its status; None when no proxy serves the socket.
#[cfg(unix)]
pub fn ask_status(home: &Path) -> Option<serde_json::Value> {
    use std::io::{BufRead, Write};
    let path = pro_xy::control_socket::socket_path(home);
    let mut stream = std::os::unix::net::UnixStream::connect(path).ok()?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(3)))
        .ok()?;
    stream.write_all(b"{\"cmd\":\"status\"}\n").ok()?;
    let mut line = String::new();
    std::io::BufReader::new(stream).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

#[cfg(not(unix))]
pub fn ask_status(_home: &Path) -> Option<serde_json::Value> {
    None
}

pub fn describe_uptime(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        3600..86_400 => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
        _ => format!("{} days {} h", secs / 86_400, secs % 86_400 / 3600),
    }
}

fn status(home: &Path) -> Result<ExitCode, String> {
    let Some(s) = ask_status(home) else {
        println!(
            "No pro-xy is running for this user (no answer at {}).",
            pro_xy::control_socket::socket_path(home).display()
        );
        println!(
            "Start one with `pro-xy-native --headless`, or in the background with `pro-xy-native service install`."
        );
        return Ok(ExitCode::FAILURE);
    };
    let flag = |k: &str| s.get(k).and_then(serde_json::Value::as_bool) == Some(true);
    let port = s
        .get("port")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    println!(
        "pro-xy {} is running (pid {}) for {}.",
        s.get("version").and_then(|v| v.as_str()).unwrap_or("?"),
        s.get("pid")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0),
        describe_uptime(
            s.get("uptimeSecs")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        )
    );
    if flag("listenAll") {
        println!("Address: port {port}, open to other machines.");
    } else {
        println!("Address: http://localhost:{port} (this machine only).");
    }
    println!(
        "HTTPS: {}",
        if flag("decryptHttps") {
            "decrypted (rules apply to https://)"
        } else {
            "passed through encrypted"
        }
    );
    if let Some(c) = s.get("config").and_then(|v| v.as_str()) {
        println!("Config: {c}");
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_words_options_and_switches() {
        let args: Vec<String> = [
            "add",
            "url-replace",
            "--pattern",
            "-x$",
            "--json",
            "--header",
            "a: 1",
            "--header",
            "b: 2",
        ]
        .map(String::from)
        .to_vec();
        let a = Args::parse(&args, &["json"]).unwrap();
        assert_eq!(a.words, ["add", "url-replace"]);
        assert_eq!(a.get("pattern"), Some("-x$"));
        assert_eq!(a.get("header"), Some("b: 2"), "the last one counts");
        assert!(a.has("json"));
        assert_eq!(a.unknown(&["pattern", "json", "header"]), None);
        assert_eq!(a.unknown(&["pattern", "json"]).as_deref(), Some("--header"));
        assert_eq!(
            Args::parse(&["--url".to_owned()], &[]).unwrap_err(),
            "--url needs a value"
        );
    }
}
