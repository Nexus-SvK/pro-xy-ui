//! Composer, Compose, Replay and "Save as auto response": the same rules as the Tauri app
//! (app/src/lib/compose/request.ts, app/src/lib/config/autoResponse.ts).

use std::path::Path;

use crate::store::{BodyState, Exchange};

pub const SAMPLE_REQUEST: &str =
    "POST http://httpbin.org/post\ncontent-type: application/json\naccept: */*\n\n{\"sample\": 1}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

fn is_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+.^_`|~-".contains(&b))
}

/// `METHOD URL`, header lines, a blank line, the body. Errors name their line (from 1).
pub fn parse_request(text: &str) -> Result<Outgoing, (usize, String)> {
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let first = lines[0].trim();
    if first.is_empty() {
        return Err((
            1,
            "The first line needs a method and a URL, like: GET http://example.com/".into(),
        ));
    }
    let (method, url) = match first.split_once(char::is_whitespace) {
        Some((m, u)) => (m, u.trim()),
        None => (first, ""),
    };
    if !is_token(method) {
        return Err((1, format!("\"{method}\" is not a valid method")));
    }
    if url.is_empty() {
        return Err((1, "The first line needs a URL after the method".into()));
    }
    if !url.contains("://") {
        return Err((1, format!("\"{url}\" is not an absolute URL")));
    }
    if !url.to_ascii_lowercase().starts_with("http://")
        && !url.to_ascii_lowercase().starts_with("https://")
    {
        return Err((1, format!("\"{url}\": only http:// and https:// URLs")));
    }
    let mut headers = Vec::new();
    let mut i = 1;
    while i < lines.len() && !lines[i].trim().is_empty() {
        let line = lines[i];
        let Some((name, value)) = line.split_once(':').filter(|(n, _)| is_token(n.trim())) else {
            return Err((
                i + 1,
                format!("\"{}\" is not a header line (name: value)", line.trim()),
            ));
        };
        headers.push((name.trim().to_owned(), value.trim().to_owned()));
        i += 1;
    }
    let body = if i < lines.len() {
        lines[i + 1..].join("\n")
    } else {
        String::new()
    };
    Ok(Outgoing {
        method: method.to_ascii_uppercase(),
        url: url.to_owned(),
        headers,
        body,
    })
}

/// Left out of composer text: pro-xy's own headers, and those the client sets from the URL
/// and body (a captured Host would be wrong once the URL is edited).
const LEAVE_OUT: &[&str] = &[
    "x-pro-xy-url-replace",
    "x-pro-xy-delay",
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "proxy-connection",
];

/// A captured request in composer format, with the original URL when pro-xy replaced it.
pub fn composer_text(ex: &Exchange) -> String {
    let url = ex.orig_url.as_deref().unwrap_or(&ex.url);
    let headers: Vec<String> = ex
        .req_headers
        .iter()
        .filter(|(k, _)| !LEAVE_OUT.contains(&k.to_ascii_lowercase().as_str()))
        .map(|(k, v)| format!("{k}: {v}"))
        .collect();
    let body = ex.req.text.as_deref().unwrap_or("");
    format!("{} {url}\n{}\n\n{body}", ex.method, headers.join("\n"))
}

pub fn cannot_replay(ex: &Exchange) -> Option<String> {
    if ex.req.state != BodyState::Done {
        return Some("The request body hasn't arrived yet.".into());
    }
    if ex.req.text.is_none() {
        return Some("The request body is binary; the app keeps only text bodies.".into());
    }
    if ex.req.cut {
        return Some("Only the start of the request body was kept (body limit).".into());
    }
    None
}

/// The captured request as the client sent it (before pro-xy's replaces).
pub fn replay_request(ex: &Exchange) -> Result<Outgoing, String> {
    let mut out = parse_request(&composer_text(ex)).map_err(|(_, e)| e)?;
    out.body = ex.req.text.as_deref().unwrap_or("").to_owned();
    Ok(out)
}

pub fn cannot_save_auto(ex: &Exchange) -> Option<String> {
    if ex.res.state != BodyState::Done {
        return Some("The response hasn't finished yet.".into());
    }
    if ex.res.text.is_none() {
        return Some("The response body is binary; the app keeps only text bodies.".into());
    }
    if ex.res.cut {
        return Some("Only the start of the response body was kept (body limit).".into());
    }
    if ex.res.aborted {
        return Some("The response was aborted.".into());
    }
    None
}

pub fn escape_regex(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if ".*+?^${}()|[]\\".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Headers that describe the transfer rather than the content: the saved body is decoded.
const DROP_FOR_AUTO: &[&str] = &[
    "content-length",
    "content-encoding",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "date",
    "x-pro-xy-auto-response",
    "x-pro-xy-delay",
];

/// "users_42_20261207_143005.json": the last two path parts and a timestamp.
pub fn file_name_for(url: &str, content_type: &str, stamp: &str) -> String {
    let path = url
        .split_once("://")
        .map_or(url, |(_, r)| r.find('/').map_or("", |i| &r[i..]));
    let path = path.split(['?', '#']).next().unwrap_or("");
    let parts: Vec<&str> = path
        .trim_end_matches('/')
        .split('/')
        .filter(|p| !p.is_empty())
        .collect();
    let tail = &parts[parts.len().saturating_sub(2)..];
    let mut base: String = tail
        .join("_")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    if base.is_empty() {
        base = "root".into();
    }
    let ext = match content_type {
        t if t.contains("json") => "json",
        t if t.contains("html") => "html",
        t if t.contains("xml") => "xml",
        t if t.contains("javascript") => "js",
        t if t.contains("css") => "css",
        _ => "txt",
    };
    format!("{base}_{stamp}.{ext}")
}

/// The rule for an auto response: exactly this URL and method, with the content headers.
pub fn auto_rule(ex: &Exchange, target: &str) -> serde_json::Value {
    let mut headers = serde_json::Map::new();
    for (k, v) in &ex.res_headers {
        if DROP_FOR_AUTO.contains(&k.to_ascii_lowercase().as_str()) {
            continue;
        }
        match headers.get_mut(k) {
            Some(serde_json::Value::Array(list)) => list.push(v.clone().into()),
            Some(existing) => {
                *existing = serde_json::Value::Array(vec![existing.clone(), v.clone().into()])
            }
            None => {
                headers.insert(k.clone(), v.clone().into());
            }
        }
    }
    serde_json::json!({
        "urlPattern": format!("^{}$", escape_regex(&ex.url)),
        "method": ex.method,
        "status": ex.status.unwrap_or(200),
        "headers": headers,
        "target": target,
        "disabled": false,
    })
}

/// Writes a new file in ~/.auto-respond, never overwriting (adds -2, -3…). Returns its name.
pub fn write_auto_response(home: &Path, name: &str, contents: &str) -> Result<String, String> {
    let dir = pro_xy::config::auto_respond_dir(home);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, Some(e)),
        _ => (name, None),
    };
    for n in 1..1000 {
        let candidate = match (n, ext) {
            (1, _) => name.to_owned(),
            (_, Some(e)) => format!("{stem}-{n}.{e}"),
            (_, None) => format!("{stem}-{n}"),
        };
        let path = dir.join(&candidate);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                use std::io::Write;
                f.write_all(contents.as_bytes())
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                return Ok(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Err(format!("Too many files named like {name}"))
}

/// Local time as yyyyMMdd_HHmmss, from `date` (no timezone dependency).
pub fn timestamp() -> String {
    std::process::Command::new("date")
        .arg("+%Y%m%d_%H%M%S")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| s.len() == 15)
        .unwrap_or_else(|| "00000000_000000".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_like_the_tauri_composer() {
        let r = parse_request("post http://a.test/x?y=1\nContent-Type: text/plain\nX-A: 1\nX-A: 2\nX-Empty:\n\nline 1\n\nline 3").unwrap();
        assert_eq!(r.method, "POST");
        assert_eq!(r.headers.len(), 4);
        assert_eq!(r.body, "line 1\n\nline 3");
        assert_eq!(parse_request("").unwrap_err().0, 1);
        assert_eq!(
            parse_request("G(T http://a.test/").unwrap_err().1,
            "\"G(T\" is not a valid method"
        );
        assert_eq!(
            parse_request("GET http://a.test/\nAccept */*")
                .unwrap_err()
                .0,
            2
        );
        assert!(parse_request("GET /relative").is_err());
    }

    #[test]
    fn names_and_patterns_for_auto_responses() {
        assert_eq!(
            file_name_for(
                "https://api.example.com/v1/users/42?x=1",
                "application/json",
                "20261207_143005"
            ),
            "users_42_20261207_143005.json"
        );
        assert_eq!(
            file_name_for("http://h/", "text/html", "20260102_030405"),
            "root_20260102_030405.html"
        );
        assert_eq!(
            escape_regex("http://a.test/x?y=1"),
            "http://a\\.test/x\\?y=1"
        );
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            write_auto_response(home.path(), "a.json", "1").unwrap(),
            "a.json"
        );
        assert_eq!(
            write_auto_response(home.path(), "a.json", "2").unwrap(),
            "a-2.json"
        );
    }
}
