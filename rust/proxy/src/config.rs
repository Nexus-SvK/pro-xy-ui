//! `~/.pro-xyrc.json`, read and written the way pro-xy does it.

use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub const DEFAULT_PORT: u16 = 8000;

pub fn config_path(home: &Path) -> PathBuf {
    home.join(".pro-xyrc.json")
}

pub fn log_path(home: &Path) -> PathBuf {
    home.join("pro-xy-logs").join("pro-xy.log")
}

pub fn auto_respond_dir(home: &Path) -> PathBuf {
    home.join(".auto-respond")
}

#[derive(Debug)]
pub enum ConfigError {
    Io(PathBuf, std::io::Error),
    Json(PathBuf, serde_json::Error),
    NotObject(PathBuf),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(p, e) => write!(f, "{}: {e}", p.display()),
            Self::Json(p, e) => write!(
                f,
                "{} is not valid JSON: {e} (line {}, column {})",
                p.display(),
                e.line(),
                e.column()
            ),
            Self::NotObject(p) => write!(f, "{} must hold a JSON object ({{ … }})", p.display()),
        }
    }
}

impl std::error::Error for ConfigError {}

/// The config as pro-xy keeps it in memory: the file's object, with `port` defaulted.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    value: Value,
}

/// JavaScript truthiness, for fields like `disabled` that plugins test with `if (x.disabled)`.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

impl Config {
    /// `Object.assign({port: 8000}, object)`: port first when the object has none.
    pub fn from_value(value: Value) -> Result<Self, &'static str> {
        let Value::Object(obj) = value else {
            return Err("not an object");
        };
        let mut out = Map::new();
        if !obj.contains_key("port") {
            out.insert("port".into(), Value::from(DEFAULT_PORT));
        }
        out.extend(obj);
        Ok(Self {
            value: Value::Object(out),
        })
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn port(&self) -> u16 {
        self.value
            .get("port")
            .and_then(|p| {
                p.as_u64()
                    .or_else(|| p.as_str().and_then(|s| s.parse().ok()))
            })
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(DEFAULT_PORT)
    }

    /// `"listenAll": true` opens the proxy to other machines. Without it the proxy listens on
    /// this machine only (127.0.0.1 and ::1); Node pro-xy listened on every interface.
    pub fn listen_all(&self) -> bool {
        truthy(self.value.get("listenAll"))
    }

    /// `"decryptHttps": true` intercepts CONNECT tunnels with a local Root CA so plugins and
    /// traffic inspection work on `https://` requests.
    pub fn decrypt_https(&self) -> bool {
        truthy(self.value.get("decryptHttps"))
    }

    pub fn plugins(&self) -> Vec<String> {
        self.value
            .get("plugins")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|p| p.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn log_level(&self) -> &str {
        self.value
            .get("logLevel")
            .and_then(Value::as_str)
            .unwrap_or("INFO")
    }

    /// A plugin's section, if it is an object.
    pub fn section(&self, plugin: &str) -> Option<&Map<String, Value>> {
        self.value.get(plugin).and_then(Value::as_object)
    }
}

/// Reads the config. Like pro-xy, a missing file is created as `{}` (headless mode);
/// the window asks before creating the default config instead.
pub fn load(home: &Path, create_if_missing: bool) -> Result<Option<Config>, ConfigError> {
    let path = config_path(home);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if !create_if_missing {
                return Ok(None);
            }
            std::fs::write(&path, "{}").map_err(|e| ConfigError::Io(path.clone(), e))?;
            "{}".to_owned()
        }
        Err(e) => return Err(ConfigError::Io(path, e)),
    };
    let value: Value =
        serde_json::from_str(&text).map_err(|e| ConfigError::Json(path.clone(), e))?;
    Config::from_value(value)
        .map(Some)
        .map_err(|_| ConfigError::NotObject(path))
}

/// `JSON.stringify(config, null, "\t")`, as pro-xy writes it.
pub fn to_text(value: &Value) -> String {
    let mut out = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(b"\t");
    let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
    serde::Serialize::serialize(value, &mut ser).expect("INFALLIBLE: a Value always serializes");
    String::from_utf8(out).expect("INFALLIBLE: serde_json writes UTF-8")
}

pub fn save(home: &Path, config: &Config) -> Result<(), ConfigError> {
    let path = config_path(home);
    std::fs::write(&path, to_text(config.value())).map_err(|e| ConfigError::Io(path, e))
}

/// The default config, the same as the Tauri app's (app/core/src/config.rs).
pub fn default_config() -> Value {
    serde_json::json!({
        "port": DEFAULT_PORT,
        "logLevel": "DEBUG",
        "plugins": [
            "pro-xy-header-replace",
            "pro-xy-cookie-replace",
            "pro-xy-url-replace",
            "pro-xy-ws-api",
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
        "pro-xy-auto-responder": { "disabled": true, "responses": [] },
        "pro-xy-cookie-replace": { "disabled": true, "replaces": [] },
        "pro-xy-header-replace": { "disabled": true, "replaces": [] },
        "pro-xy-delay": { "disabled": true, "rules": [] }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_defaults_first_and_saves_with_tabs() {
        let c =
            Config::from_value(serde_json::json!({"plugins": ["a"], "logLevel": "DEBUG"})).unwrap();
        assert_eq!(c.port(), 8000);
        assert_eq!(c.plugins(), ["a"]);
        assert_eq!(
            to_text(c.value()),
            "{\n\t\"port\": 8000,\n\t\"plugins\": [\n\t\t\"a\"\n\t],\n\t\"logLevel\": \"DEBUG\"\n}"
        );
    }

    #[test]
    fn missing_file_becomes_an_empty_object_like_pro_xy() {
        let home = tempfile::tempdir().unwrap();
        assert!(load(home.path(), false).unwrap().is_none());
        let c = load(home.path(), true).unwrap().unwrap();
        assert_eq!(c.port(), 8000);
        assert_eq!(
            std::fs::read_to_string(config_path(home.path())).unwrap(),
            "{}"
        );
        std::fs::write(config_path(home.path()), "{\n  \"port\": 9,\n}").unwrap();
        let err = load(home.path(), false).unwrap_err().to_string();
        assert!(err.contains("line 3"), "{err}");
    }

    #[test]
    fn javascript_truthiness() {
        use serde_json::json;
        for (v, t) in [
            (json!(true), true),
            (json!(0), false),
            (json!(""), false),
            (json!("x"), true),
            (json!(null), false),
            (json!([]), true),
        ] {
            assert_eq!(truthy(Some(&v)), t, "{v}");
        }
        assert!(!truthy(None));
    }
}
