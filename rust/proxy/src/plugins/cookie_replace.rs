//! pro-xy-cookie-replace 0.1.1 (npm), lib/proxyCookieReplace.js.

use serde_json::Value;

use super::{Context, Request, Step, js_pattern, js_string};
use crate::config::truthy;
use crate::headers::Value as H;
use crate::jsregex::JsRegex;
use crate::log::Level;

pub const NAME: &str = "pro-xy-cookie-replace";

pub fn exec(ctx: &Context, req: &mut Request) -> Result<Step, String> {
    let Some(section) = ctx.section(NAME).filter(|s| !truthy(s.get("disabled"))) else {
        ctx.log(
            Level::Trace,
            NAME,
            format!(
                "Cookie replace not enabled replace not enabled ({})",
                req.url
            ),
        );
        return Ok(Step::Continue);
    };
    let Some(replaces) = section
        .get("replaces")
        .and_then(Value::as_array)
        .filter(|r| !r.is_empty())
    else {
        ctx.log(
            Level::Trace,
            NAME,
            format!("No replaces defined ({})", req.url),
        );
        return Ok(Step::Continue);
    };
    if req.headers.get("cookie").is_none() {
        ctx.log(
            Level::Trace,
            NAME,
            format!("No request cookie found ({})", req.url),
        );
    }
    for replace in replaces {
        let get = |k: &str| replace.get(k);
        let url_pattern = JsRegex::new(&js_pattern(get("urlPattern")))
            .map_err(|e| format!("Invalid regular expression: {e}"))?;
        if !url_pattern.test(&req.url) {
            continue;
        }
        ctx.log(Level::Trace, NAME, format!("Url matched \"{}\"", req.url));
        let regex = JsRegex::new(&js_pattern(get("pattern")))
            .map_err(|e| format!("Invalid regular expression: {e}"))?;
        let value = req
            .headers
            .get("cookie")
            .map(H::js_string)
            .unwrap_or_default();
        if regex.test(&value) {
            let new_value = regex.replace(&value, &js_string(get("replacement")), true);
            ctx.log(
                Level::Debug,
                NAME,
                format!(
                    "Cookie value \"{value}\" replaced for \"{new_value}\" in {}",
                    req.url
                ),
            );
            req.headers.set("cookie", H::One(new_value));
        }
    }
    Ok(Step::Continue)
}
