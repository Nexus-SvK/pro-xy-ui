//! pro-xy-url-replace 1.0 (github:Nexus-SvK/pro-xy-url-replace#v1.0.0), lib/proxyUrlReplace.js,
//! plus one option Node doesn't have (ADR-023): `"forwardedHeaders": true` sends the address the
//! browser asked for as X-Forwarded-Host, -Proto and -Port, so a backend behind a replace (Spring's
//! OAuth2 login, say) builds its redirects to that address and not to the replaced one.

use serde_json::Value;

use super::{Context, Request, Response, Step, js_string};
use crate::config::truthy;
use crate::headers::Value as H;
use crate::log::Level;

pub const NAME: &str = "pro-xy-url-replace";

/// Host (with a non-default port) of an absolute URL, as `new URL(url).host`.
fn host_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    let host = u.host_str().filter(|h| !h.is_empty())?;
    Some(match u.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_owned(),
    })
}

/// The differing middle parts: diff_strings("abcdef", "abxyzf") is ("cde", "xyz").
pub fn diff_strings(a: &str, b: &str) -> (String, String) {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut start = 0;
    while start < a.len() && start < b.len() && a[start] == b[start] {
        start += 1;
    }
    let (mut end_a, mut end_b) = (a.len(), b.len());
    while end_a > start && end_b > start && a[end_a - 1] == b[end_b - 1] {
        end_a -= 1;
        end_b -= 1;
    }
    (
        a[start..end_a].iter().collect(),
        b[start..end_b].iter().collect(),
    )
}

pub fn exec(ctx: &Context, req: &mut Request, res: &mut Response) -> Result<Step, String> {
    let Some(section) = ctx.section(NAME).filter(|s| !truthy(s.get("disabled"))) else {
        ctx.log(
            Level::Trace,
            NAME,
            format!("Url replace not enabled ({})", req.url),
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
        let Some(replace) = replace.as_object() else {
            continue;
        };
        if truthy(replace.get("disabled")) {
            continue;
        }
        let Some(source) = replace.get("pattern").and_then(Value::as_str) else {
            continue;
        };
        let pattern = match ctx.patterns.get(source) {
            Ok(p) => p,
            Err(e) => {
                if ctx.patterns.first_report(NAME, source) {
                    ctx.log(
                        Level::Warn,
                        NAME,
                        format!("Ignoring replace with invalid pattern '{source}': {e}"),
                    );
                }
                continue;
            }
        };
        if !pattern.test(&req.url) {
            continue;
        }
        let orig = req.orig_url.get_or_insert_with(|| req.url.clone()).clone();
        req.headers
            .set("x-pro-xy-url-replace", H::One(orig.clone()));
        // `replace.replacement ?? ""`
        let replacement = match replace.get("replacement") {
            None | Some(Value::Null) => String::new(),
            other => js_string(other),
        };
        req.url = pattern.replace(&req.url, &replacement, false);
        match host_of(&req.url) {
            Some(host) => req.headers.set("host", H::One(host)),
            None => ctx.log(
                Level::Warn,
                NAME,
                format!(
                    "Replaced URL '{}' has no host; keeping the Host header '{}'",
                    req.url,
                    req.headers
                        .get("host")
                        .map(H::js_string)
                        .unwrap_or_else(|| "undefined".into())
                ),
            ),
        }
        ctx.log(
            Level::Debug,
            NAME,
            format!("Replaced '{orig}' for '{}'", req.url),
        );
    }
    let Some(orig) = req.orig_url.clone() else {
        ctx.log(Level::Trace, NAME, format!("No replace for {}", req.url));
        return Ok(Step::Continue);
    };

    if truthy(section.get("forwardedHeaders")) {
        set_forwarded(ctx, req, &orig);
    }

    if let Some(names) = section
        .get("replaceBackHeaders")
        .and_then(Value::as_array)
        .filter(|n| !n.is_empty())
    {
        // Headers carrying URLs (location, link): undo the change made to the request URL.
        let (a, b) = diff_strings(&orig, &req.url);
        if !b.is_empty() {
            let names: Vec<String> = names
                .iter()
                .map(|n| js_string(Some(n)).to_lowercase())
                .collect();
            res.add_hook(Box::new(move |headers| {
                for name in &names {
                    let Some(current) = headers.get(name).cloned() else {
                        continue;
                    };
                    let replaced: Vec<String> = current
                        .as_list()
                        .iter()
                        .map(|v| v.split(&b).collect::<Vec<_>>().join(&a))
                        .collect();
                    let value = match current {
                        H::Many(_) => H::Many(replaced),
                        H::One(_) => H::One(replaced.into_iter().next().unwrap_or_default()),
                    };
                    headers.set(name, value);
                }
            }));
        }
    }
    Ok(Step::Continue)
}

/// X-Forwarded-Host, -Proto and -Port from the URL before the replace, replacing any the
/// request came with: what the browser asked for is what the backend should build URLs from.
fn set_forwarded(ctx: &Context, req: &mut Request, orig: &str) {
    let parsed = url::Url::parse(orig).ok();
    let (Some(u), Some(host)) = (parsed, host_of(orig)) else {
        ctx.log(
            Level::Warn,
            NAME,
            format!("No X-Forwarded headers: '{orig}' has no host"),
        );
        return;
    };
    let port = u.port_or_known_default().unwrap_or(80);
    req.headers.set("x-forwarded-host", H::One(host));
    req.headers
        .set("x-forwarded-proto", H::One(u.scheme().to_owned()));
    req.headers
        .set("x-forwarded-port", H::One(port.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_and_diffs() {
        assert_eq!(
            host_of("http://Dev.Example.com:80/x").as_deref(),
            Some("dev.example.com")
        );
        assert_eq!(
            host_of("http://127.0.0.1:4000/x").as_deref(),
            Some("127.0.0.1:4000")
        );
        assert_eq!(host_of("/relative"), None);
        assert_eq!(
            diff_strings("abcdef", "abxyzf"),
            ("cde".into(), "xyz".into())
        );
        assert_eq!(diff_strings("same", "same"), (String::new(), String::new()));
    }
}
