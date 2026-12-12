//! Problems in the plugins' rules, found without running a request: what each plugin skips
//! or ignores (and logs, if at all, only when a request arrives). The window shows them while
//! rules are edited. Each check mirrors the plugin's own code in this folder; keep the two
//! in step.

use serde_json::{Map, Value};

use super::{
    auto_responder, cookie_replace, delay, header_replace, js_number, js_pattern, url_replace,
};
use crate::config::truthy;
use crate::jsregex::JsRegex;

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub plugin: &'static str,
    /// The rule's position in its list; None for the section itself.
    pub rule: Option<usize>,
    /// The field at fault, when there is one.
    pub field: Option<&'static str>,
    pub message: String,
    /// The proxy skips the rule (or section); otherwise the rule runs but not as meant.
    pub skipped: bool,
}

/// Every problem in `config`'s plugin sections, in plugin and rule order.
pub fn problems(config: &Value) -> Vec<Problem> {
    let mut out = Vec::new();
    for (plugin, items) in [
        (url_replace::NAME, "replaces"),
        (header_replace::NAME, "replaces"),
        (cookie_replace::NAME, "replaces"),
        (delay::NAME, "rules"),
        (auto_responder::NAME, "responses"),
    ] {
        let Some(section) = config.get(plugin) else {
            continue;
        };
        let Some(section) = section.as_object() else {
            out.push(Problem {
                plugin,
                rule: None,
                field: None,
                message: "is not an object ({ … }), so the plugin does nothing".into(),
                skipped: true,
            });
            continue;
        };
        match section.get(items) {
            None => {}
            Some(Value::Array(list)) => {
                for (i, item) in list.iter().enumerate() {
                    out.extend(rule_problems(plugin, item).into_iter().map(|mut p| {
                        p.rule = Some(i);
                        p
                    }));
                }
            }
            Some(_) => out.push(Problem {
                plugin,
                rule: None,
                field: Some(items),
                message: format!("\"{items}\" is not a list ([ … ]), so the plugin does nothing"),
                skipped: true,
            }),
        }
    }
    out
}

/// The problems of one rule of `plugin` (with `rule` unset).
pub fn rule_problems(plugin: &'static str, item: &Value) -> Vec<Problem> {
    let mut out = Vec::new();
    let mut add = |field: Option<&'static str>, message: String, skipped: bool| {
        out.push(Problem {
            plugin,
            rule: None,
            field,
            message,
            skipped,
        });
    };
    let Some(rule) = item.as_object() else {
        add(
            None,
            "is not an object ({ … }), so it is skipped".into(),
            true,
        );
        return out;
    };
    // A pattern field: `string_only` plugins skip a rule whose pattern isn't text; the others
    // turn any value into text as JavaScript's `new RegExp(value)` does.
    let mut pattern = |key: &'static str, string_only: bool, required: bool| {
        let source = match rule.get(key) {
            Some(Value::String(s)) => s.clone(),
            None | Some(Value::Null) if string_only || required => {
                add(
                    Some(key),
                    format!("has no \"{key}\", so it is skipped"),
                    true,
                );
                return;
            }
            Some(_) if string_only => {
                add(
                    Some(key),
                    format!("\"{key}\" is not text, so the rule is skipped"),
                    true,
                );
                return;
            }
            other => js_pattern(other),
        };
        if let Err(e) = JsRegex::new(&source) {
            add(
                Some(key),
                format!(
                    "\"{key}\" is not a valid regular expression ({e}), so the rule is skipped"
                ),
                true,
            );
        }
    };
    match plugin {
        url_replace::NAME => pattern("pattern", true, true),
        delay::NAME => {
            pattern("urlPattern", true, true);
            let d = js_number(rule.get("delay"));
            if !d.is_finite() || d <= 0.0 {
                add(
                    Some("delay"),
                    "\"delay\" is not a number of milliseconds above 0, so it adds no delay".into(),
                    false,
                );
            }
        }
        header_replace::NAME => {
            pattern("urlPattern", false, false);
            pattern("pattern", false, false);
            if !matches!(rule.get("header"), Some(Value::String(h)) if !h.is_empty()) {
                add(
                    Some("header"),
                    "has no \"header\" name, so it changes no real header".into(),
                    false,
                );
            }
            if !truthy(rule.get("request")) && !truthy(rule.get("response")) {
                add(
                    None,
                    "has neither \"request\" nor \"response\" set to true, so it changes nothing"
                        .into(),
                    false,
                );
            }
        }
        cookie_replace::NAME => {
            pattern("urlPattern", false, false);
            pattern("pattern", false, false);
        }
        auto_responder::NAME => {
            pattern("urlPattern", false, false);
            match rule.get("target") {
                Some(Value::String(t)) if !t.is_empty() => {}
                Some(Value::String(_)) => add(
                    Some("target"),
                    "\"target\" is empty, so it is skipped".into(),
                    true,
                ),
                _ => add(
                    Some("target"),
                    "has no \"target\" file, so it is skipped".into(),
                    true,
                ),
            }
            if truthy(rule.get("status")) {
                match status_of(rule).filter(|&s| s <= u64::from(u16::MAX)) {
                    None => add(
                        Some("status"),
                        "\"status\" is not a whole number, so 200 is sent".into(),
                        false,
                    ),
                    Some(s) if !(100..=999).contains(&s) => add(
                        Some("status"),
                        format!("\"status\" {s} is not an HTTP status (100–999), so 502 is sent"),
                        false,
                    ),
                    Some(_) => {}
                }
            }
        }
        _ => {}
    }
    out
}

/// The status auto-responder reads from `rule`, as it reads it (a number, or text that
/// parses as one); None when it reads none and sends 200.
fn status_of(rule: &Map<String, Value>) -> Option<u64> {
    let v = rule.get("status")?;
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn messages(config: Value) -> Vec<(Option<usize>, Option<&'static str>, bool)> {
        problems(&config)
            .into_iter()
            .map(|p| (p.rule, p.field, p.skipped))
            .collect()
    }

    #[test]
    fn good_rules_have_no_problems() {
        let config = json!({
            "pro-xy-url-replace": {"replaces": [{"pattern": "//a/", "replacement": "//b/"}]},
            "pro-xy-header-replace": {"replaces": [{"urlPattern": ".*", "request": true, "header": "x", "pattern": "a"}]},
            "pro-xy-cookie-replace": {"replaces": [{"urlPattern": ".*", "pattern": "s=1"}]},
            "pro-xy-delay": {"rules": [{"urlPattern": ".*", "delay": "250"}]},
            "pro-xy-auto-responder": {"responses": [{"urlPattern": "/x", "target": "x.json", "status": 404}]},
        });
        assert_eq!(problems(&config), []);
        // The default config, as the window writes it, is clean too.
        assert_eq!(problems(&crate::config::default_config()), []);
    }

    #[test]
    fn finds_what_each_plugin_skips() {
        assert_eq!(
            messages(json!({"pro-xy-url-replace": {"replaces": [{"pattern": "(["}, {}, 3]}})),
            [
                (Some(0), Some("pattern"), true),
                (Some(1), Some("pattern"), true),
                (Some(2), None, true)
            ]
        );
        assert_eq!(
            messages(
                json!({"pro-xy-delay": {"rules": [{"urlPattern": ".*", "delay": 0}, {"urlPattern": 5, "delay": 9}]}})
            ),
            [
                (Some(0), Some("delay"), false),
                (Some(1), Some("urlPattern"), true)
            ]
        );
        assert_eq!(
            messages(
                json!({"pro-xy-header-replace": {"replaces": [{"urlPattern": "(", "pattern": ")", "request": true, "header": "x"}, {"pattern": "a"}]}})
            ),
            [
                (Some(0), Some("urlPattern"), true),
                (Some(0), Some("pattern"), true),
                (Some(1), Some("header"), false),
                (Some(1), None, false)
            ]
        );
        assert_eq!(
            messages(
                json!({"pro-xy-auto-responder": {"responses": [{"urlPattern": "/x"}, {"target": "", "status": "teapot"}, {"target": "a", "status": 42}, {"target": "a", "status": "404"}]}})
            ),
            [
                (Some(0), Some("target"), true),
                (Some(1), Some("target"), true),
                (Some(1), Some("status"), false),
                (Some(2), Some("status"), false)
            ]
        );
        assert_eq!(
            messages(
                json!({"pro-xy-cookie-replace": {"replaces": {"pattern": "a"}}, "pro-xy-delay": 1})
            ),
            [(None, Some("replaces"), true), (None, None, true)]
        );
    }

    #[test]
    fn missing_patterns_follow_javascript() {
        // header-replace, cookie-replace and auto-responder run `new RegExp(undefined)`,
        // which matches everything: not a problem. Numbers become text, as in JavaScript.
        assert_eq!(
            messages(json!({"pro-xy-cookie-replace": {"replaces": [{}, {"pattern": 12}]}})),
            []
        );
    }
}
