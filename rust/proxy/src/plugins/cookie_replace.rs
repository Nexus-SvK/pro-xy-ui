//! pro-xy-cookie-replace 0.1.1 (npm), lib/proxyCookieReplace.js, with two bugs fixed
//! (KNOWN-BUGS.md): a rule with an invalid pattern is skipped and logged once (Node answered
//! 502 to every matching request), and a request without a cookie header is left alone. Node tested `""` in its
//! place, so a pattern matching "", like `^$`, added a cookie.

use serde_json::Value;

use super::{Context, Request, Step, js_pattern, js_string, pattern_or_skip};
use crate::config::truthy;
use crate::headers::Value as H;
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
        // An invalid pattern skips the rule (Node threw and answered 502).
        let Some(url_pattern) = pattern_or_skip(ctx, NAME, &js_pattern(get("urlPattern"))) else {
            continue;
        };
        if !url_pattern.test(&req.url) {
            continue;
        }
        ctx.log(Level::Trace, NAME, format!("Url matched \"{}\"", req.url));
        let Some(regex) = pattern_or_skip(ctx, NAME, &js_pattern(get("pattern"))) else {
            continue;
        };
        // A missing cookie header is skipped; one present with an empty value is still tested.
        let value = req.headers.get("cookie").map(H::js_string);
        if let Some(value) = value
            && regex.test(&value)
        {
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
