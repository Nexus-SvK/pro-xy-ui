//! Captured requests for other tools: "Copy as curl" for one request, and HAR 1.2
//! (http://www.softwareishard.com/blog/har-12-spec/) for the rows on view, which browser
//! DevTools and other HTTP tools can open.

use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::store::{Body, BodyState, Exchange, header};

/// Headers curl sets itself, or that only describe pro-xy's own work.
const CURL_LEAVE_OUT: &[&str] = &[
    "host",
    "content-length",
    "connection",
    "proxy-connection",
    "x-pro-xy-url-replace",
    "x-pro-xy-delay",
];

/// Why a request can't be copied as curl, if it can't.
pub fn cannot_curl(ex: &Exchange) -> Option<&'static str> {
    if ex.method == "CONNECT" {
        return Some("An HTTPS tunnel has no request to copy: its contents are encrypted.");
    }
    if ex.req.state != BodyState::Done {
        return Some("The request body hasn't arrived yet.");
    }
    if ex.req.bytes > 0 && ex.req.text.is_none() {
        return Some("The request body is binary; the app keeps only text bodies.");
    }
    if ex.req.cut {
        return Some("Only the start of the request body was kept (body limit).");
    }
    None
}

/// Single quotes for a POSIX shell: `it's` becomes `'it'\''s'`.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The request as the client sent it (its original URL, before pro-xy's replaces), as a curl
/// command for a POSIX shell.
pub fn curl(ex: &Exchange) -> String {
    let url = ex.orig_url.as_deref().unwrap_or(&ex.url);
    let body = ex.req.sent_text().unwrap_or("");
    let mut parts = vec!["curl".to_owned()];
    match (ex.method.as_str(), body.is_empty()) {
        ("HEAD", _) => parts.push("--head".to_owned()),
        ("GET", true) | ("POST", false) => {}
        (m, _) => parts.push(format!("-X {}", quote(m))),
    }
    parts.push(quote(url));
    let mut compressed = false;
    for (k, v) in &ex.req_headers {
        let lower = k.to_ascii_lowercase();
        if CURL_LEAVE_OUT.contains(&lower.as_str()) {
            continue;
        }
        if lower == "accept-encoding" {
            // curl --compressed asks for what it can decode and decodes it for the terminal.
            compressed = true;
            continue;
        }
        parts.push(format!("-H {}", quote(&format!("{k}: {v}"))));
    }
    if compressed {
        parts.push("--compressed".to_owned());
    }
    if !body.is_empty() {
        parts.push(format!("--data-raw {}", quote(body)));
    }
    parts.join(" \\\n  ")
}

/// UTC date and time as ISO 8601 with milliseconds (`2026-12-12T08:19:19.565Z`).
fn iso8601(t: SystemTime) -> String {
    let d = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs();
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        d.subsec_millis()
    )
}

fn name_values(list: &[(String, String)]) -> Vec<Value> {
    list.iter()
        .map(|(k, v)| json!({"name": k, "value": v}))
        .collect()
}

/// `a=1&b=x%20y` as HAR's queryString (names and values decoded).
fn query_string(url: &str) -> Vec<Value> {
    url::Url::parse(url)
        .map(|u| {
            u.query_pairs()
                .map(|(k, v)| json!({"name": k, "value": v}))
                .collect()
        })
        .unwrap_or_default()
}

/// A note on what of the body is missing, for HAR's `comment`.
fn body_note(body: &Body) -> Option<String> {
    if body.bytes > 0 && body.text.is_none() {
        return Some(format!(
            "binary body of {} bytes not kept by pro-xy",
            body.bytes
        ));
    }
    if body.cut {
        return Some(format!(
            "only the start of {} bytes kept (body limit)",
            body.bytes
        ));
    }
    None
}

/// One HAR entry, or None for rows HAR can't describe (tunnels, unfinished requests).
fn entry(ex: &Exchange, now: SystemTime, now_instant: Instant) -> Option<Value> {
    let (Some(status), Some(finished)) = (ex.status, ex.finished) else {
        return None;
    };
    if ex.method == "CONNECT" || ex.res.state != BodyState::Done {
        return None;
    }
    let started = now
        .checked_sub(now_instant.saturating_duration_since(ex.started))
        .unwrap_or(now);
    let time = finished.saturating_duration_since(ex.started).as_secs_f64() * 1000.0;
    let req_type = header(&ex.req_headers, "content-type").unwrap_or("");
    let mut request = json!({
        "method": ex.method,
        "url": ex.url,
        "httpVersion": "HTTP/1.1",
        "cookies": [],
        "headers": name_values(&ex.req_headers),
        "queryString": query_string(&ex.url),
        "headersSize": -1,
        "bodySize": ex.req.bytes,
    });
    if ex.req.bytes > 0 {
        let mut post = json!({"mimeType": req_type, "text": ex.req.sent_text().unwrap_or("")});
        if let Some(note) = body_note(&ex.req) {
            post["comment"] = note.into();
        }
        request["postData"] = post;
    }
    if let Some(orig) = &ex.orig_url {
        request["comment"] = format!("{ORIG_URL_NOTE}{orig}").into();
    }
    let mut content = json!({
        "size": ex.res.sent_text().map_or(ex.res.bytes, |t| t.len() as u64),
        "mimeType": header(&ex.res_headers, "content-type").unwrap_or(""),
    });
    if let Some(text) = ex.res.sent_text() {
        content["text"] = text.into();
    }
    if let Some(note) = body_note(&ex.res) {
        content["comment"] = note.into();
    }
    let mut response = json!({
        "status": status,
        "statusText": crate::ui::list::reason(status).unwrap_or(""),
        "httpVersion": "HTTP/1.1",
        "cookies": [],
        "headers": name_values(&ex.res_headers),
        "content": content,
        "redirectURL": header(&ex.res_headers, "location").unwrap_or(""),
        "headersSize": -1,
        "bodySize": ex.res.bytes,
    });
    if ex.res.aborted {
        response["comment"] = "the response was aborted".into();
    }
    Some(json!({
        "startedDateTime": iso8601(started),
        "time": time,
        "request": request,
        "response": response,
        "cache": {},
        "timings": {"send": 0, "wait": time, "receive": 0},
    }))
}

/// A HAR document of `rows`, and how many were left out (tunnels, unfinished requests).
pub fn har<'a>(rows: impl IntoIterator<Item = &'a Exchange>) -> (Value, usize) {
    let (now, now_instant) = (SystemTime::now(), Instant::now());
    let mut entries = Vec::new();
    let mut skipped = 0;
    for ex in rows {
        match entry(ex, now, now_instant) {
            Some(e) => entries.push(e),
            None => skipped += 1,
        }
    }
    let doc = json!({"log": {
        "version": "1.2",
        "creator": {"name": "pro-xy-native", "version": env!("CARGO_PKG_VERSION")},
        "pages": [],
        "entries": entries,
    }});
    (doc, skipped)
}

/// One request read from a HAR file.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub method: String,
    pub url: String,
    pub orig_url: Option<String>,
    pub req_headers: Vec<(String, String)>,
    pub req_body: Vec<u8>,
    pub req_size: u64,
    pub status: Option<u16>,
    pub res_headers: Vec<(String, String)>,
    /// None when the file has no response body text.
    pub res_body: Option<Vec<u8>>,
    pub res_size: u64,
    pub time_ms: f64,
}

/// What pro-xy's export writes in a request's comment when URL replace changed it.
const ORIG_URL_NOTE: &str = "pro-xy URL replace; the client asked for ";

fn name_value_list(v: &Value) -> Vec<(String, String)> {
    v.as_array()
        .map(|list| {
            list.iter()
                .filter_map(|h| {
                    Some((
                        h.get("name")?.as_str()?.to_owned(),
                        h.get("value")?.as_str()?.to_owned(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Standard base64 (with or without padding); None if it isn't.
fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace()) {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

fn size(v: Option<&Value>, fallback: usize) -> u64 {
    v.and_then(Value::as_i64)
        .filter(|&n| n >= 0)
        .map_or(fallback as u64, |n| (n as u64).max(fallback as u64))
}

fn entry_of(e: &Value) -> Option<Imported> {
    let req = e.get("request")?;
    let res = e.get("response")?;
    let method = req.get("method")?.as_str()?.to_owned();
    let url = req.get("url")?.as_str()?.to_owned();
    let orig_url = req
        .get("comment")
        .and_then(Value::as_str)
        .and_then(|c| c.strip_prefix(ORIG_URL_NOTE))
        .map(str::to_owned);
    let req_body = req
        .get("postData")
        .and_then(|p| p.get("text"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .as_bytes()
        .to_vec();
    let req_size = size(req.get("bodySize"), req_body.len());
    // HAR writes 0 for "no response" (a blocked or failed request).
    let status = res
        .get("status")
        .and_then(Value::as_u64)
        .and_then(|s| u16::try_from(s).ok())
        .filter(|&s| s > 0);
    let content = res.get("content");
    let res_body = content
        .and_then(|c| c.get("text"))
        .and_then(Value::as_str)
        .map(|t| {
            if content
                .and_then(|c| c.get("encoding"))
                .and_then(Value::as_str)
                == Some("base64")
            {
                base64(t).unwrap_or_else(|| t.as_bytes().to_vec())
            } else {
                t.as_bytes().to_vec()
            }
        });
    let res_size = size(
        res.get("bodySize")
            .filter(|v| v.as_i64().is_some_and(|n| n >= 0))
            .or_else(|| content.and_then(|c| c.get("size"))),
        res_body.as_ref().map_or(0, Vec::len),
    );
    Some(Imported {
        method,
        url,
        orig_url,
        req_headers: name_value_list(req.get("headers").unwrap_or(&Value::Null)),
        req_body,
        req_size,
        status,
        res_headers: name_value_list(res.get("headers").unwrap_or(&Value::Null)),
        res_body,
        res_size,
        time_ms: e
            .get("time")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .max(0.0),
    })
}

/// The requests of a HAR file, and how many entries could not be read.
pub fn parse_har(text: &str) -> Result<(Vec<Imported>, usize), String> {
    let doc: Value = serde_json::from_str(text)
        .map_err(|e| format!("This is not a HAR file (not JSON: {e})"))?;
    let entries = doc
        .get("log")
        .and_then(|l| l.get("entries"))
        .and_then(Value::as_array)
        .ok_or("This is not a HAR file: it has no log.entries")?;
    let mut out = Vec::new();
    let mut skipped = 0;
    for e in entries {
        match entry_of(e) {
            Some(i) => out.push(i),
            None => skipped += 1,
        }
    }
    Ok((out, skipped))
}

/// HAR files in `dir`, newest first.
pub fn har_files(dir: &Path) -> Vec<(PathBuf, SystemTime, u64)> {
    let mut out: Vec<(PathBuf, SystemTime, u64)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| {
                    e.path()
                        .extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("har"))
                })
                .filter_map(|e| {
                    let m = e.metadata().ok()?;
                    m.is_file()
                        .then(|| (e.path(), m.modified().unwrap_or(UNIX_EPOCH), m.len()))
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|f| std::cmp::Reverse(f.1));
    out
}

/// Where exports go: the desktop's Downloads folder, else HOME.
pub fn downloads_dir(home: &Path) -> PathBuf {
    // xdg-user-dir reads $HOME/.config/user-dirs.dirs: give it the app's HOME, not only the
    // process's (they differ in tests, which must never write to the real Downloads).
    std::process::Command::new("xdg-user-dir")
        .arg("DOWNLOAD")
        .env("HOME", home)
        .output()
        .ok()
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .filter(|p| p.is_absolute() && p.is_dir())
        .or_else(|| Some(home.join("Downloads")).filter(|p| p.is_dir()))
        .unwrap_or_else(|| home.to_owned())
}

/// Serialized HAR ready to write once the user picks a file.
pub struct PreparedHar {
    pub text: String,
    pub count: usize,
    pub skipped: usize,
    pub default_name: String,
}

pub fn prepare_har<'a>(
    rows: impl IntoIterator<Item = &'a Exchange>,
) -> Result<PreparedHar, String> {
    let (doc, skipped) = har(rows);
    let count = doc["log"]["entries"].as_array().map_or(0, Vec::len);
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    let default_name = format!("pro-xy-{}.har", crate::compose::timestamp());
    Ok(PreparedHar {
        text,
        count,
        skipped,
        default_name,
    })
}

pub fn format_saved_message(path: &Path, count: usize, skipped: usize) -> String {
    if skipped == 0 {
        format!("Saved {count} requests to {}", path.display())
    } else {
        format!(
            "Saved {count} requests to {} ({skipped} left out: HTTPS tunnels or unfinished)",
            path.display()
        )
    }
}

/// Writes the HAR of `rows` to `dir/pro-xy-<timestamp>.har`; returns the file, how many
/// requests it holds, and how many were left out.
#[cfg(test)]
pub fn save_har<'a>(
    dir: &Path,
    rows: impl IntoIterator<Item = &'a Exchange>,
) -> Result<(PathBuf, usize, usize), String> {
    let prepared = prepare_har(rows)?;
    let path = dir.join(&prepared.default_name);
    std::fs::write(&path, &prepared.text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((path, prepared.count, prepared.skipped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use bytes::Bytes;
    use pro_xy::events::Event;
    use std::sync::Arc;

    /// A finished exchange built through the store, as the window sees it.
    fn exchange(
        method: &str,
        url: &str,
        orig: Option<&str>,
        headers: &[(&str, &str)],
        body: &str,
        status: u16,
        res_body: &str,
    ) -> Exchange {
        let mut s = Store::new(10, 1 << 20, Arc::new(|| {}));
        let h = |l: &[(&str, &str)]| {
            l.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        s.apply(Event::Request {
            id: 1,
            method: method.into(),
            url: url.into(),
            orig_url: orig.map(Into::into),
            headers: h(headers),
            body: Bytes::from(body.to_owned()),
        });
        s.apply(Event::Response {
            id: 1,
            status,
            headers: h(&[("content-type", "application/json")]),
        });
        s.apply(Event::Chunk {
            id: 1,
            data: Bytes::from(res_body.to_owned()),
        });
        s.apply(Event::End {
            id: 1,
            bytes: res_body.len() as u64,
            aborted: false,
        });
        for _ in 0..200 {
            s.poll();
            let r = &s.rows()[0];
            if r.req.state == BodyState::Done && r.res.state == BodyState::Done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        s.rows()[0].clone()
    }

    #[test]
    fn curl_uses_the_original_url_and_quotes_for_the_shell() {
        let ex = exchange(
            "PUT",
            "http://localhost:3000/items?id=1",
            Some("https://api.test/items?id=1"),
            &[
                ("host", "localhost:3000"),
                ("content-type", "application/json"),
                ("x-note", "it's"),
                ("accept-encoding", "gzip, br"),
                ("x-pro-xy-url-replace", "https://api.test/items?id=1"),
            ],
            r#"{"name":"O'Brien"}"#,
            200,
            "{}",
        );
        assert_eq!(cannot_curl(&ex), None);
        assert_eq!(
            curl(&ex),
            "curl \\\n  -X 'PUT' \\\n  'https://api.test/items?id=1' \\\n  -H 'content-type: application/json' \\\n  -H 'x-note: it'\\''s' \\\n  --compressed \\\n  --data-raw '{\"name\":\"O'\\''Brien\"}'"
        );
        let get = exchange("GET", "http://a.test/", None, &[], "", 200, "");
        assert_eq!(curl(&get), "curl \\\n  'http://a.test/'");
        let post = exchange("POST", "http://a.test/", None, &[], "a=1", 200, "");
        assert_eq!(
            curl(&post),
            "curl \\\n  'http://a.test/' \\\n  --data-raw 'a=1'"
        );
        let head = exchange("HEAD", "http://a.test/", None, &[], "", 200, "");
        assert_eq!(curl(&head), "curl \\\n  --head \\\n  'http://a.test/'");
    }

    #[test]
    fn curl_runs_in_a_shell_as_written() {
        // The quoting survives a real shell: echo the arguments back.
        let ex = exchange(
            "POST",
            "http://a.test/",
            None,
            &[("x-q", "a'b\"c $HOME `x` \\n")],
            "it's \"$PATH\"",
            200,
            "",
        );
        let script = curl(&ex).replacen("curl", "printf '%s\\n'", 1);
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(&script)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            "http://a.test/\n-H\nx-q: a'b\"c $HOME `x` \\n\n--data-raw\nit's \"$PATH\"\n"
        );
    }

    #[test]
    fn har_holds_finished_requests_and_skips_tunnels() {
        let ex = exchange(
            "POST",
            "http://localhost:3000/items?a=1&b=x%20y",
            Some("https://api.test/items?a=1&b=x%20y"),
            &[("content-type", "text/plain")],
            "hello",
            201,
            r#"{"ok":true}"#,
        );
        let mut tunnel = ex.clone();
        tunnel.method = "CONNECT".into();
        let (doc, skipped) = har([&ex, &tunnel]);
        assert_eq!(skipped, 1);
        assert_eq!(doc["log"]["version"], "1.2");
        let e = &doc["log"]["entries"][0];
        assert_eq!(e["request"]["method"], "POST");
        assert_eq!(
            e["request"]["url"],
            "http://localhost:3000/items?a=1&b=x%20y"
        );
        assert_eq!(
            e["request"]["queryString"],
            json!([{"name": "a", "value": "1"}, {"name": "b", "value": "x y"}])
        );
        assert_eq!(
            e["request"]["postData"],
            json!({"mimeType": "text/plain", "text": "hello"})
        );
        assert!(
            e["request"]["comment"]
                .as_str()
                .unwrap()
                .contains("https://api.test/items")
        );
        assert_eq!(e["response"]["status"], 201);
        assert_eq!(e["response"]["statusText"], "Created");
        assert_eq!(e["response"]["content"]["text"], r#"{"ok":true}"#);
        assert_eq!(e["response"]["content"]["mimeType"], "application/json");
        let started = e["startedDateTime"].as_str().unwrap();
        assert_eq!(started.len(), 24, "{started}");
        assert!(started.ends_with('Z'));
    }

    #[test]
    fn dates_are_iso_8601_utc() {
        let t = |s: u64, ms: u64| UNIX_EPOCH + std::time::Duration::from_millis(s * 1000 + ms);
        assert_eq!(iso8601(t(0, 0)), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso8601(t(951_782_400, 5)), "2000-02-29T00:00:00.005Z");
        assert_eq!(iso8601(t(1_797_064_759, 565)), "2026-12-12T08:39:19.565Z");
    }

    #[test]
    fn har_notes_what_of_a_body_is_missing() {
        let mut binary = exchange("GET", "http://a.test/img", None, &[], "", 200, "");
        binary.res.bytes = 2048;
        binary.res.text = None;
        let mut cut = exchange("POST", "http://a.test/up", None, &[], "abc", 200, "{}");
        cut.req.cut = true;
        cut.req.bytes = 9_000_000;
        let mut aborted = exchange("GET", "http://a.test/stream", None, &[], "", 200, "part");
        aborted.res.aborted = true;
        let head = exchange("HEAD", "http://a.test/", None, &[], "", 404, "");
        let gateway = exchange(
            "GET",
            "http://127.0.0.1:1/",
            None,
            &[],
            "",
            502,
            "connect ECONNREFUSED",
        );
        let (doc, skipped) = har([&binary, &cut, &aborted, &head, &gateway]);
        assert_eq!(skipped, 0);
        let e = &doc["log"]["entries"];
        assert!(e[0]["response"]["content"].get("text").is_none());
        assert_eq!(
            e[0]["response"]["content"]["comment"],
            "binary body of 2048 bytes not kept by pro-xy"
        );
        assert_eq!(
            e[1]["request"]["postData"]["comment"],
            "only the start of 9000000 bytes kept (body limit)"
        );
        assert_eq!(e[2]["response"]["comment"], "the response was aborted");
        assert_eq!(e[3]["response"]["statusText"], "Not Found");
        assert_eq!(e[4]["response"]["status"], 502);
        // For checking against the HAR schema by hand: PRO_XY_HAR_SAMPLE=/path/x.har
        if let Some(path) = std::env::var_os("PRO_XY_HAR_SAMPLE") {
            std::fs::write(path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        }
    }

    #[test]
    fn save_har_writes_a_file_others_can_read() {
        let dir = tempfile::tempdir().unwrap();
        let ok = exchange("GET", "http://a.test/", None, &[], "", 200, "hi");
        let mut tunnel = ok.clone();
        tunnel.method = "CONNECT".into();
        let (path, count, skipped) = save_har(dir.path(), [&ok, &tunnel]).unwrap();
        assert_eq!((count, skipped), (1, 1));
        assert_eq!(path.extension().unwrap(), "har");
        let doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            doc["log"]["entries"][0]["response"]["content"]["text"],
            "hi"
        );
        assert!(save_har(&dir.path().join("missing"), [&ok]).is_err());
    }

    #[test]
    fn reads_back_what_it_exports() {
        let ex = exchange(
            "POST",
            "http://localhost:3000/items?a=1",
            Some("https://api.test/items?a=1"),
            &[("content-type", "application/json"), ("x-a", "1")],
            r#"{"b":2,"a":1}"#,
            201,
            r#"{"ok":true}"#,
        );
        let (doc, _) = har([&ex]);
        let (entries, skipped) = parse_har(&doc.to_string()).unwrap();
        assert_eq!(skipped, 0);
        let e = &entries[0];
        assert_eq!(
            (e.method.as_str(), e.url.as_str()),
            ("POST", ex.url.as_str())
        );
        assert_eq!(e.orig_url.as_deref(), Some("https://api.test/items?a=1"));
        assert_eq!(e.req_body, br#"{"b":2,"a":1}"#);
        assert_eq!(e.status, Some(201));
        assert_eq!(e.res_body.as_deref(), Some(&br#"{"ok":true}"#[..]));
        assert_eq!(e.req_headers, ex.req_headers);
    }

    #[test]
    fn reads_browser_har_files() {
        // As Chrome and Firefox write them: base64 bodies, status 0 for blocked requests,
        // -1 sizes, entries that aren't requests.
        let text = r#"{"log": {"version": "1.2", "entries": [
            {"startedDateTime": "2026-12-12T08:00:00.000Z", "time": 12.5,
             "request": {"method": "GET", "url": "https://a.test/img.png", "headers": [{"name": "accept", "value": "image/*"}], "bodySize": 0},
             "response": {"status": 200, "headers": [{"name": "content-type", "value": "image/png"}],
                          "content": {"size": 4, "mimeType": "image/png", "text": "iVBORw==", "encoding": "base64"}, "bodySize": -1}},
            {"request": {"method": "GET", "url": "https://blocked.test/"},
             "response": {"status": 0, "content": {"size": 0}}},
            {"note": "not an entry"}
        ]}}"#;
        let (entries, skipped) = parse_har(text).unwrap();
        assert_eq!((entries.len(), skipped), (2, 1));
        assert_eq!(
            entries[0].res_body.as_deref(),
            Some(&[0x89, b'P', b'N', b'G'][..])
        );
        assert_eq!((entries[0].res_size, entries[0].time_ms), (4, 12.5));
        assert_eq!(entries[1].status, None);
        assert!(parse_har("{}").unwrap_err().contains("no log.entries"));
        assert!(
            parse_har("<html>")
                .unwrap_err()
                .starts_with("This is not a HAR file")
        );
    }

    #[test]
    fn decodes_base64() {
        assert_eq!(base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64("aGVsbG8").unwrap(), b"hello");
        assert_eq!(base64("aGVs\nbG8=").unwrap(), b"hello");
        assert_eq!(base64("a*b"), None);
    }
}
