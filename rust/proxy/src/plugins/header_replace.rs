//! pro-xy-header-replace 0.1.2 (npm), lib/proxyHeaderReplace.js, with three of its bugs fixed
//! (KNOWN-BUGS.md): a rule with an invalid pattern is skipped and logged once (Node answered
//! 502 to every matching request), request headers are found whatever the case of the name in the config
//! (Node looked up the name as written, but its keys are lowercase, so "X-Env" never
//! matched), and a request without the header is left alone (Node tested `""` in its place,
//! so a pattern matching "", like `^$`, added the header).

use serde_json::Value;

use super::{Context, Request, Response, Step, js_pattern, js_string, pattern_or_skip};
use crate::config::truthy;
use crate::headers::Value as H;
use crate::log::Level;

pub const NAME: &str = "pro-xy-header-replace";

pub fn exec(ctx: &Context, req: &mut Request, res: &mut Response) -> Result<Step, String> {
    let Some(section) = ctx.section(NAME).filter(|s| !truthy(s.get("disabled"))) else {
        ctx.log(
            Level::Trace,
            NAME,
            format!(
                "Header replace not enabled replace not enabled ({})",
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
        let header = js_string(get("header"));
        let replacement = js_string(get("replacement"));
        if truthy(get("request")) {
            // `req.headers[replace.header]`, with the name lowercased as Node's keys are. A
            // missing header is skipped; one present with an empty value is still tested.
            let header = header.to_ascii_lowercase();
            let value = req.headers.get(&header).map(H::js_string);
            if let Some(value) = value
                && regex.test(&value)
            {
                let new_value = regex.replace(&value, &replacement, true);
                ctx.log(Level::Debug, NAME, format!("Value \"{value}\" of request header \"{header}\" replaced for \"{new_value}\" in {}", req.url));
                req.headers.set(&header, H::One(new_value));
            }
        }
        if !truthy(get("response")) {
            continue;
        }
        res.add_hook(Box::new(move |headers| {
            let values = headers.get(&header).map(H::as_list).unwrap_or_default();
            let replaced = values
                .iter()
                .map(|v| regex.replace(v, &replacement, true))
                .collect();
            headers.set(&header, H::Many(replaced));
        }));
    }
    Ok(Step::Continue)
}
