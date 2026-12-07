//! The pro-xy config file, `~/.pro-xyrc.json`.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Value, json};

pub const WS_API_PLUGIN: &str = "pro-xy-ws-api";
pub const DEFAULT_PORT: u16 = 8000;

pub fn config_path(home: &Path) -> PathBuf {
    home.join(".pro-xyrc.json")
}

pub fn log_path(home: &Path) -> PathBuf {
    home.join("pro-xy-logs").join("pro-xy.log")
}

#[derive(Debug)]
pub enum ConfigError {
    NotFound(PathBuf),
    AlreadyExists(PathBuf),
    Invalid {
        path: PathBuf,
        line: usize,
        column: usize,
        message: String,
    },
    Io {
        path: PathBuf,
        source: io::Error,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(p) => write!(f, "Config file not found: {}", p.display()),
            Self::AlreadyExists(p) => write!(f, "Config file already exists: {}", p.display()),
            Self::Invalid {
                path,
                line,
                column,
                message,
            } => {
                write!(
                    f,
                    "{} is not valid JSON (line {line}, column {column}): {message}",
                    path.display()
                )
            }
            Self::Io { path, source } => write!(f, "Cannot read {}: {source}", path.display()),
        }
    }
}

impl std::error::Error for ConfigError {}

pub fn read(path: &Path) -> Result<Value, ConfigError> {
    let text = fs::read_to_string(path).map_err(|source| match source.kind() {
        io::ErrorKind::NotFound => ConfigError::NotFound(path.to_owned()),
        _ => ConfigError::Io {
            path: path.to_owned(),
            source,
        },
    })?;
    serde_json::from_str(&text).map_err(|e| ConfigError::Invalid {
        path: path.to_owned(),
        line: e.line(),
        column: e.column(),
        message: e.to_string(),
    })
}

/// What the window needs to know about the config before connecting or starting pro-xy.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSummary {
    pub path: String,
    pub exists: bool,
    pub port: u16,
    pub token: Option<String>,
    pub has_ws_api: bool,
    pub error: Option<String>,
}

pub fn summarize(home: &Path) -> ConfigSummary {
    let path = config_path(home);
    let mut summary = ConfigSummary {
        path: path.display().to_string(),
        exists: path.exists(),
        port: DEFAULT_PORT,
        token: None,
        has_ws_api: false,
        error: None,
    };
    match read(&path) {
        Ok(value) => {
            summary.port = port_of(&value);
            summary.token = token_of(&value);
            summary.has_ws_api = has_plugin(&value, WS_API_PLUGIN);
        }
        Err(ConfigError::NotFound(_)) => {}
        Err(e) => summary.error = Some(e.to_string()),
    }
    summary
}

pub fn port_of(config: &Value) -> u16 {
    config
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p != 0)
        .unwrap_or(DEFAULT_PORT)
}

pub fn token_of(config: &Value) -> Option<String> {
    config
        .get(WS_API_PLUGIN)
        .and_then(|s| s.get("token"))
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

pub fn has_plugin(config: &Value, name: &str) -> bool {
    config
        .get("plugins")
        .and_then(Value::as_array)
        .is_some_and(|plugins| plugins.iter().any(|p| p.as_str() == Some(name)))
}

/// The same defaults the legacy app wrote (`lib/app/service/config.defaultConfig.ts` in 0.6.1, commit `e4edb4a`).
pub fn default_config() -> Value {
    json!({
        "port": DEFAULT_PORT,
        "logLevel": "DEBUG",
        "plugins": [
            "pro-xy-header-replace",
            "pro-xy-cookie-replace",
            "pro-xy-url-replace",
            WS_API_PLUGIN,
            "pro-xy-delay",
            "pro-xy-auto-responder"
        ],
        "pro-xy-url-replace": {
            "disabled": false,
            "replaces": [{
                "name": "my-replace",
                "pattern": "//localhost:..../something/svc/",
                "replacement": "//some.server.com:8080/something/svc/",
                "disabled": false
            }],
            "replaceBackHeaders": ["location", "link"]
        },
        "pro-xy-auto-responder": {
            "disabled": true,
            "responses": [{
                "disabled": false,
                "urlPattern": "ADD SOME PATTERN",
                "status": 200,
                "contentType": "text/plain",
                "target": "/absolute/path/or/relative/to/HOME/.auto-respond/"
            }]
        },
        "pro-xy-cookie-replace": { "disabled": true, "replaces": [] },
        "pro-xy-header-replace": { "disabled": true, "replaces": [] },
        "pro-xy-delay": { "disabled": true, "rules": [] }
    })
}

/// Writes the default config; refuses to overwrite an existing file.
pub fn create_default(path: &Path) -> Result<(), ConfigError> {
    let io_err = |source| ConfigError::Io {
        path: path.to_owned(),
        source,
    };
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => ConfigError::AlreadyExists(path.to_owned()),
            _ => io_err(e),
        })?;
    let text = serde_json::to_string_pretty(&default_config()).map_err(|e| io_err(e.into()))?;
    io::Write::write_all(&mut file, text.as_bytes()).map_err(io_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home_with(config: &str) -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        fs::write(config_path(home.path()), config).unwrap();
        home
    }

    #[test]
    fn summary_of_a_missing_config_uses_defaults_without_error() {
        let home = tempfile::tempdir().unwrap();
        let s = summarize(home.path());
        assert!(!s.exists);
        assert_eq!(s.port, DEFAULT_PORT);
        assert_eq!(s.error, None);
        assert!(!s.has_ws_api);
    }

    #[test]
    fn summary_reads_port_token_and_plugin() {
        let home = home_with(
            r#"{"port": 8123, "plugins": ["pro-xy-ws-api"], "pro-xy-ws-api": {"token": "abc"}}"#,
        );
        let s = summarize(home.path());
        assert!(s.exists);
        assert_eq!(s.port, 8123);
        assert_eq!(s.token.as_deref(), Some("abc"));
        assert!(s.has_ws_api);
    }

    #[test]
    fn broken_json_reports_line_and_column() {
        let home = home_with("{\n  \"port\": 8000,\n  oops\n}");
        let s = summarize(home.path());
        let error = s.error.expect("an error");
        assert!(error.contains("line 3"), "{error}");
        assert_eq!(s.port, DEFAULT_PORT);
    }

    #[test]
    fn odd_values_fall_back_to_defaults() {
        let home = home_with(
            r#"{"port": 70000, "pro-xy-ws-api": {"token": ""}, "plugins": "pro-xy-ws-api"}"#,
        );
        let s = summarize(home.path());
        assert_eq!(s.port, DEFAULT_PORT);
        assert_eq!(s.token, None);
        assert!(!s.has_ws_api);
    }

    #[test]
    fn default_config_is_created_once_and_includes_the_socket_plugin() {
        let home = tempfile::tempdir().unwrap();
        let path = config_path(home.path());
        create_default(&path).unwrap();
        let value = read(&path).unwrap();
        assert!(has_plugin(&value, WS_API_PLUGIN));
        assert_eq!(port_of(&value), DEFAULT_PORT);
        // The keys each plugin reads (pro-xy-delay reads "rules", like the legacy app writes).
        assert!(value["pro-xy-delay"]["rules"].is_array());
        assert!(value["pro-xy-url-replace"]["replaces"].is_array());
        assert!(matches!(
            create_default(&path),
            Err(ConfigError::AlreadyExists(_))
        ));
    }
}
