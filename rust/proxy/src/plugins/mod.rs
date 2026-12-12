//! The five plugins, run in the order of `"plugins"` in the config, as pro-xy runs them.
//!
//! A plugin may change the request (url, headers), add a hook that rewrites the response
//! headers just before they are written (Node plugins wrap `res.writeHead`; the hook added
//! last runs first), make the proxy wait, or answer the request itself. An `Err` is what a
//! thrown exception was in Node: pro-xy answers 502 with its message.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use bytes::Bytes;
use serde_json::Value;

use crate::config::Config;
use crate::headers::{JsHeaders, ResHeaders};
use crate::jsregex::JsRegex;
use crate::log::{Level, Logger};

pub mod auto_responder;
pub mod check;
pub mod cookie_replace;
pub mod delay;
pub mod header_replace;
pub mod url_replace;

pub const WS_API: &str = "pro-xy-ws-api";

/// The request as plugins see and change it (`req` in Node).
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: JsHeaders,
    pub body: Bytes,
    /// Set by url-replace: the URL before the first replace (`req.origUrl`).
    pub orig_url: Option<String>,
}

pub type Hook = Box<dyn Fn(&mut ResHeaders) + Send + Sync>;

/// The response being prepared (`res` before `writeHead`).
#[derive(Default)]
pub struct Response {
    /// `res.statusCode` when a plugin set it (auto-responder).
    pub status: Option<u16>,
    pub headers: ResHeaders,
    hooks: Vec<Hook>,
}

impl Response {
    pub fn add_hook(&mut self, hook: Hook) {
        self.hooks.push(hook);
    }

    /// Runs the hooks as Node's wrapped `writeHead` would: the one added last first.
    pub fn run_hooks(&self, headers: &mut ResHeaders) {
        for hook in self.hooks.iter().rev() {
            hook(headers);
        }
    }
}

pub enum Step {
    Continue,
    /// Wait, then continue (delay).
    Wait(Duration),
    /// Answer with this file (auto-responder); `res` holds the status and headers.
    Answer(PathBuf),
}

/// What plugins share: the config of this request, HOME, the log, compiled patterns.
pub struct Context<'a> {
    pub config: &'a Config,
    pub home: &'a Path,
    pub log: &'a Logger,
    pub patterns: &'a Patterns,
}

impl Context<'_> {
    pub fn section(&self, plugin: &str) -> Option<&serde_json::Map<String, Value>> {
        self.config.section(plugin)
    }

    pub fn log(&self, level: Level, plugin: &str, message: impl AsRef<str>) {
        if self.log.enabled(level) {
            self.log.log(level, plugin, message.as_ref());
        }
    }
}

/// Compiled patterns, shared by all requests; invalid ones reported once per plugin.
#[derive(Default)]
pub struct Patterns {
    compiled: Mutex<HashMap<String, Result<JsRegex, String>>>,
    reported: Mutex<HashSet<(String, String)>>,
}

impl Patterns {
    pub fn get(&self, source: &str) -> Result<JsRegex, String> {
        let mut map = self.compiled.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 10_000 {
            map.clear();
        }
        map.entry(source.to_owned())
            .or_insert_with(|| JsRegex::new(source))
            .clone()
    }

    /// True the first time `plugin` reports `source`.
    pub fn first_report(&self, plugin: &str, source: &str) -> bool {
        self.reported
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((plugin.to_owned(), source.to_owned()))
    }
}

/// The compiled pattern, or None for an invalid one, which is logged once per plugin and
/// pattern so the caller can skip its rule. Node's header-replace, cookie-replace and
/// auto-responder threw instead and answered 502 (KNOWN-BUGS #3, fixed).
pub fn pattern_or_skip(ctx: &Context, plugin: &str, source: &str) -> Option<JsRegex> {
    match ctx.patterns.get(source) {
        Ok(p) => Some(p),
        Err(e) => {
            if ctx.patterns.first_report(plugin, source) {
                ctx.log(
                    Level::Warn,
                    plugin,
                    format!("Ignoring rule with invalid pattern '{source}': {e}"),
                );
            }
            None
        }
    }
}

/// Runs the plugin called `name`; unknown names do nothing (ADR-003).
pub fn run(
    name: &str,
    ctx: &Context,
    req: &mut Request,
    res: &mut Response,
) -> Result<Step, String> {
    match name {
        url_replace::NAME => url_replace::exec(ctx, req, res),
        header_replace::NAME => header_replace::exec(ctx, req, res),
        cookie_replace::NAME => cookie_replace::exec(ctx, req),
        delay::NAME => delay::exec(ctx, req, res),
        auto_responder::NAME => auto_responder::exec(ctx, req, res),
        _ => Ok(Step::Continue),
    }
}

pub const KNOWN: &[&str] = &[
    url_replace::NAME,
    header_replace::NAME,
    cookie_replace::NAME,
    delay::NAME,
    auto_responder::NAME,
    WS_API,
];

// ---- JavaScript conversions the plugins rely on ----

/// `String(value)`; `undefined` (a missing key) is "undefined", as in JavaScript.
pub fn js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".to_owned(),
        Some(Value::Null) => "null".to_owned(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => js_number_string(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::Null => String::new(),
                other => js_string(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_owned(),
    }
}

/// `new RegExp(value)`: a missing value is `new RegExp(undefined)`, which matches everything.
pub fn js_pattern(v: Option<&Value>) -> String {
    match v {
        None => "(?:)".to_owned(),
        other => js_string(other),
    }
}

/// `Number(value)`.
pub fn js_number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else {
                t.parse::<f64>().unwrap_or(f64::NAN)
            }
        }
        Some(Value::Array(a)) if a.is_empty() => 0.0,
        Some(Value::Array(a)) if a.len() == 1 => js_number(a.first()),
        Some(_) => f64::NAN,
    }
}

/// How JavaScript writes a number: `250`, `0.5`, `1e+21`.
pub fn js_number_string(n: f64) -> String {
    if n.is_nan() {
        "NaN".to_owned()
    } else if n.is_infinite() {
        if n > 0.0 { "Infinity" } else { "-Infinity" }.to_owned()
    } else if n.fract() == 0.0 && n.abs() < 1e21 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn javascript_conversions() {
        assert_eq!(js_string(None), "undefined");
        assert_eq!(js_string(Some(&json!(2000))), "2000");
        assert_eq!(js_string(Some(&json!([1, null, "a"]))), "1,,a");
        assert_eq!(js_number(Some(&json!("100"))), 100.0);
        assert_eq!(js_number(Some(&json!(""))), 0.0);
        assert!(js_number(Some(&json!("soon"))).is_nan());
        assert_eq!(js_number_string(250.0), "250");
        assert_eq!(js_number_string(0.5), "0.5");
        assert_eq!(js_pattern(None), "(?:)");
    }
}
