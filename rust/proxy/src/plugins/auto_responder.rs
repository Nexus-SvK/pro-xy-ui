//! pro-xy-auto-responder 0.2.0 (npm), lib/proxyAutoResponder.js, with two bugs fixed
//! (KNOWN-BUGS.md): a rule with an invalid URL pattern, or without a "target", is skipped and
//! logged once (Node answered 502 to every matching request).

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{Context, Request, Response, Step, js_pattern, js_string, pattern_or_skip};
use crate::config::{auto_respond_dir, truthy};
use crate::headers::Value as H;
use crate::log::Level;

pub const NAME: &str = "pro-xy-auto-responder";

/// The file for `target`: absolute, or in ~/.auto-respond; None (logged) when it is missing.
fn file_location(ctx: &Context, target: &str) -> Option<PathBuf> {
    let path = Path::new(target);
    if path.is_absolute() {
        if path.exists() {
            return Some(path.to_owned());
        }
        ctx.log(
            Level::Warn,
            NAME,
            format!("Auto response with absolute target does not exists \"{target}\""),
        );
        return None;
    }
    let home_path = auto_respond_dir(ctx.home).join(target);
    if home_path.exists() {
        return Some(home_path);
    }
    ctx.log(
        Level::Warn,
        NAME,
        format!(
            "Auto response target not found in HOME folder \"{}\"",
            home_path.display()
        ),
    );
    None
}

pub fn exec(ctx: &Context, req: &mut Request, res: &mut Response) -> Result<Step, String> {
    let Some(section) = ctx.section(NAME).filter(|s| !truthy(s.get("disabled"))) else {
        ctx.log(
            Level::Trace,
            NAME,
            format!("Auto responder not enabled ({})", req.url),
        );
        return Ok(Step::Continue);
    };
    let Some(responses) = section
        .get("responses")
        .and_then(Value::as_array)
        .filter(|r| !r.is_empty())
    else {
        ctx.log(
            Level::Trace,
            NAME,
            format!("No auto reponses defined ({})", req.url),
        );
        return Ok(Step::Continue);
    };
    for response in responses {
        let get = |k: &str| response.get(k);
        if truthy(get("disabled")) {
            continue;
        }
        if truthy(get("method"))
            && req.method.to_lowercase() != js_string(get("method")).to_lowercase()
        {
            continue;
        }
        // An invalid pattern skips the rule (Node threw and answered 502).
        let Some(pattern) = pattern_or_skip(ctx, NAME, &js_pattern(get("urlPattern"))) else {
            continue;
        };
        if !pattern.test(&req.url) {
            continue;
        }
        // A rule without a string "target" is skipped and logged once. (Node's
        // `path.isAbsolute(target)` threw, answering 502: KNOWN-BUGS #4, fixed.)
        let Some(Value::String(target)) = get("target") else {
            let url_pattern = js_pattern(get("urlPattern"));
            if ctx
                .patterns
                .first_report(NAME, &format!("no target: {url_pattern}"))
            {
                ctx.log(
                    Level::Warn,
                    NAME,
                    format!(
                        "Ignoring auto response without a \"target\" (urlPattern '{url_pattern}')"
                    ),
                );
            }
            continue;
        };
        let target = target.clone();
        let Some(file) = file_location(ctx, &target) else {
            continue;
        };
        if truthy(get("status"))
            && let Some(status) =
                get("status").and_then(|s| s.as_u64().or_else(|| s.as_str()?.parse().ok()))
        {
            res.status = u16::try_from(status).ok();
        }
        if let Some(headers) = get("headers").and_then(Value::as_object) {
            for (key, value) in headers {
                let v = match value {
                    Value::Array(list) => {
                        H::Many(list.iter().map(|x| js_string(Some(x))).collect())
                    }
                    other => H::One(js_string(Some(other))),
                };
                res.headers.set(key, v);
            }
        }
        res.headers
            .set("x-pro-xy-auto-response", H::One(target.clone()));
        ctx.log(
            Level::Debug,
            NAME,
            format!(
                "Responding with \"{}\" to request \"{}\"",
                file.display(),
                req.url
            ),
        );
        return Ok(Step::Answer(file));
    }
    Ok(Step::Continue)
}
