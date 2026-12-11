//! pro-xy-delay 1.0 (github:Nexus-SvK/pro-xy-delay#v1.0.0), lib/proxyDelay.js.

use std::time::Duration;

use serde_json::Value;

use super::{Context, Request, Response, Step, js_number, js_number_string};
use crate::config::truthy;
use crate::headers::Value as H;
use crate::log::Level;

pub const NAME: &str = "pro-xy-delay";

pub fn exec(ctx: &Context, req: &mut Request, res: &mut Response) -> Result<Step, String> {
    let Some(section) = ctx.section(NAME).filter(|s| !truthy(s.get("disabled"))) else {
        ctx.log(
            Level::Trace,
            NAME,
            format!("Delay plugin not enabled ({})", req.url),
        );
        return Ok(Step::Continue);
    };
    let Some(rules) = section
        .get("rules")
        .and_then(Value::as_array)
        .filter(|r| !r.is_empty())
    else {
        ctx.log(
            Level::Trace,
            NAME,
            format!("No rules defined ({})", req.url),
        );
        return Ok(Step::Continue);
    };
    let mut total = 0.0;
    for rule in rules {
        let Some(rule) = rule.as_object() else {
            continue;
        };
        if truthy(rule.get("disabled")) {
            continue;
        }
        let Some(source) = rule.get("urlPattern").and_then(Value::as_str) else {
            continue;
        };
        let pattern = match ctx.patterns.get(source) {
            Ok(p) => p,
            Err(e) => {
                if ctx.patterns.first_report(NAME, source) {
                    ctx.log(
                        Level::Warn,
                        NAME,
                        format!("Ignoring delay rule with invalid urlPattern '{source}': {e}"),
                    );
                }
                continue;
            }
        };
        if !pattern.test(&req.url) {
            continue;
        }
        let delay = js_number(rule.get("delay"));
        if !delay.is_finite() || delay <= 0.0 {
            continue;
        }
        ctx.log(Level::Trace, NAME, format!("Url matched \"{}\"", req.url));
        total += delay;
    }
    if total == 0.0 {
        return Ok(Step::Continue);
    }
    let text = js_number_string(total);
    req.headers.set("x-pro-xy-delay", H::One(text.clone()));
    // On both: pro-xy-ws-api runs before this plugin and has already reported the request.
    res.headers.set("x-pro-xy-delay", H::One(text));
    Ok(Step::Wait(Duration::from_secs_f64(total / 1000.0)))
}
