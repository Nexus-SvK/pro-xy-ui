//! pro-xy-header-replace 0.1.2 (npm), lib/proxyHeaderReplace.js. Quirks kept: the request
//! header is looked up by the name as written in the config (Node's keys are lowercase), and
//! an empty value counts, so a pattern matching "" adds the header (KNOWN-BUGS.md).

use serde_json::Value;

use super::{Context, Request, Response, Step, js_pattern, js_string};
use crate::config::truthy;
use crate::headers::Value as H;
use crate::jsregex::JsRegex;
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
        // `new RegExp(...)` throws on a bad pattern: pro-xy answers 502 with the message.
        let url_pattern = JsRegex::new(&js_pattern(get("urlPattern")))
            .map_err(|e| format!("Invalid regular expression: {e}"))?;
        if !url_pattern.test(&req.url) {
            continue;
        }
        ctx.log(Level::Trace, NAME, format!("Url matched \"{}\"", req.url));
        let regex = JsRegex::new(&js_pattern(get("pattern")))
            .map_err(|e| format!("Invalid regular expression: {e}"))?;
        let header = js_string(get("header"));
        let replacement = js_string(get("replacement"));
        if truthy(get("request")) {
            // `req.headers[replace.header] || ""`
            let value = req
                .headers
                .get(&header)
                .map(H::js_string)
                .unwrap_or_default();
            if regex.test(&value) {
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
