//! The MCP tools (ADR-024): traffic (list, get, wait), the proxy (status, logs, HTTPS check),
//! rules and options, and sending requests. Each returns text for the model to read.

use std::fmt::Write as _;
use std::time::Duration;

use serde_json::{Value, json};

use super::feed::{Feed, State, ask};
use super::redact;
use crate::search::Term;
use crate::settings::StatusFilter;
use crate::store::{BodyState, Exchange};
use crate::ui::list::{Filter, flags, format_bytes};

/// Characters of each body a tool returns unless asked for more.
const BODY_CHARS: usize = 8000;

pub struct Tool {
    pub name: &'static str,
    pub description: String,
    pub schema: Value,
    /// Changes nothing (the config, the traffic): no confirmation needed.
    pub read_only: bool,
}

fn filter_props() -> Value {
    json!({
        "url": {"type": "string", "description": "Regular expression (JavaScript syntax) matched against the URL, as the window's URL pattern."},
        "status": {"type": "string", "description": "2xx, 3xx, 4xx, 5xx or errors (4xx and 5xx)."},
        "method": {"type": "string", "description": "GET, POST…"},
        "search": {"type": "string", "description": "Text to find in URLs, headers or bodies (ignoring case)."},
        "replaced_only": {"type": "boolean", "description": "Only requests URL replace changed."}
    })
}

fn with(mut base: Value, more: Value) -> Value {
    if let (Some(b), Some(m)) = (base.as_object_mut(), more.as_object()) {
        for (k, v) in m {
            b.insert(k.clone(), v.clone());
        }
    }
    base
}

fn object(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required})
}

const REVEAL: &str = "Show secrets (cookies, tokens, OAuth codes, credential headers) unmasked. Only when the user agreed: they go into this conversation.";

pub fn list() -> Vec<Tool> {
    vec![
        Tool {
            name: "status",
            description: "Whether a pro-xy runs for this user, its port, uptime, config file, HTTPS decryption and CA, and how many requests this server has seen. Start here.".into(),
            schema: object(json!({}), &[]),
            read_only: true,
        },
        Tool {
            name: "list_requests",
            description: "The latest requests through the proxy (including the proxy's last 500 from before this server started), one line each: id, method, status, URL, size, time, notes such as 'Replaced: <original URL>'. Filters as in the window.".into(),
            schema: object(
                with(filter_props(), json!({
                    "limit": {"type": "integer", "description": "How many (newest last), default 30, at most 200."},
                    "after_id": {"type": "integer", "description": "Only requests with a higher id (to see what is new)."}
                })),
                &[],
            ),
            read_only: true,
        },
        Tool {
            name: "get_request",
            description: "One request in full: URL before and after URL replace, request and response headers and bodies (decoded, JSON formatted), timing, and what the proxy did to it. Secrets are masked unless reveal is true.".into(),
            schema: object(json!({
                "id": {"type": "integer", "description": "The id from list_requests."},
                "body_chars": {"type": "integer", "description": "Characters of each body, default 8000."},
                "reveal": {"type": "boolean", "description": REVEAL}
            }), &["id"]),
            read_only: true,
        },
        Tool {
            name: "wait_for_request",
            description: "Waits for the next finished request matching the filters (only requests arriving after the call), then returns it in full like get_request. Use it while the user reproduces something in their browser.".into(),
            schema: object(
                with(filter_props(), json!({
                    "timeout_secs": {"type": "integer", "description": "How long to wait, default 120, at most 600."},
                    "body_chars": {"type": "integer"},
                    "reveal": {"type": "boolean", "description": REVEAL}
                })),
                &[],
            ),
            read_only: true,
        },
        Tool {
            name: "logs",
            description: "The last lines of the proxy's log (~/pro-xy-logs/pro-xy.log): rules applied, skipped rules, HTTPS handshake failures, config reloads.".into(),
            schema: object(json!({
                "lines": {"type": "integer", "description": "Default 60, at most 1000."},
                "search": {"type": "string", "description": "Only lines containing this text (ignoring case)."},
                "reveal": {"type": "boolean", "description": REVEAL}
            }), &[]),
            read_only: true,
        },
        Tool {
            name: "https_check",
            description: "For an HTTPS host: whether decryption is on, the proxy's CA (subject, SHA-256 fingerprint: a browser must trust exactly this certificate), the certificate the proxy gives browsers for the host, and whether the real server's certificate checks out (a TLS handshake only). For 'Your connection is not private' / ERR_CERT_AUTHORITY_INVALID and 502s on HTTPS.".into(),
            schema: object(json!({
                "host": {"type": "string"},
                "port": {"type": "integer", "description": "Default 443."}
            }), &["host"]),
            read_only: true,
        },
        Tool {
            name: "rules_list",
            description: "The rules in ~/.pro-xyrc.json, numbered, on or off, with problems the proxy would have with them (⚠).".into(),
            schema: object(json!({
                "kind": {"type": "string", "enum": ["url-replace", "auto-respond", "delay", "header-replace", "cookie-replace"]}
            }), &[]),
            read_only: true,
        },
        Tool {
            name: "rules_add",
            description: format!(
                "Adds a rule to ~/.pro-xyrc.json; the running proxy applies it within a second. A rule the proxy would skip (a broken pattern…) is refused unless force. Options per kind (as `pro-xy-native rules add`; give them without the dashes, switches as true):\n{}",
                crate::cli::rules::help()
            ),
            schema: object(json!({
                "kind": {"type": "string", "enum": ["url-replace", "auto-respond", "delay", "header-replace", "cookie-replace"]},
                "options": {"type": "object", "description": "For example {\"pattern\": \"^https://dev\\\\.example\\\\.com/api/\", \"replacement\": \"http://localhost:8080/api/\", \"name\": \"local api\"}.", "additionalProperties": {"type": ["string", "number", "boolean"]}},
                "first": {"type": "boolean", "description": "Put it before the other rules of its kind."},
                "force": {"type": "boolean"}
            }), &["kind", "options"]),
            read_only: false,
        },
        Tool {
            name: "rules_remove",
            description: "Removes rule number N of a kind (numbers from rules_list).".into(),
            schema: object(json!({
                "kind": {"type": "string", "enum": ["url-replace", "auto-respond", "delay", "header-replace", "cookie-replace"]},
                "number": {"type": "integer"}
            }), &["kind", "number"]),
            read_only: false,
        },
        Tool {
            name: "rules_switch",
            description: "Switches rule number N of a kind on or off, or the whole kind when number is left out.".into(),
            schema: object(json!({
                "kind": {"type": "string", "enum": ["url-replace", "auto-respond", "delay", "header-replace", "cookie-replace"]},
                "number": {"type": "integer"},
                "on": {"type": "boolean"}
            }), &["kind", "on"]),
            read_only: false,
        },
        Tool {
            name: "set_option",
            description: "Sets a proxy option in ~/.pro-xyrc.json (applied within a second): forwardedHeaders (true: replaced requests carry X-Forwarded-Host/-Proto/-Port of the original address, for OAuth2 logins behind URL replace), replaceBackHeaders (response headers whose URLs are changed back, default [\"location\", \"link\"]), decryptHttps (true: decrypt HTTPS so rules apply; browsers must trust the proxy's CA), listenAll (true: other machines may use the proxy; ask the user first), logLevel (trace, debug, info, warn, error).".into(),
            schema: object(json!({
                "name": {"type": "string", "enum": ["forwardedHeaders", "replaceBackHeaders", "decryptHttps", "listenAll", "logLevel"]},
                "value": {"description": "true/false, a list of header names, or a level."}
            }), &["name", "value"]),
            read_only: false,
        },
        Tool {
            name: "send_request",
            description: "Sends a request through the proxy and its rules (as the window's composer does) and returns the response. It also shows up in the traffic.".into(),
            schema: object(json!({
                "method": {"type": "string", "description": "Default GET."},
                "url": {"type": "string"},
                "headers": {"type": "object", "additionalProperties": {"type": "string"}},
                "body": {"type": "string"},
                "body_chars": {"type": "integer"},
                "reveal": {"type": "boolean", "description": REVEAL}
            }), &["url"]),
            read_only: false,
        },
        Tool {
            name: "replay",
            description: "Sends a captured request again (as the client sent it, before URL replace, so the current rules apply), optionally changed, and returns the response.".into(),
            schema: object(json!({
                "id": {"type": "integer"},
                "method": {"type": "string"},
                "url": {"type": "string"},
                "set_headers": {"type": "object", "additionalProperties": {"type": "string"}},
                "remove_headers": {"type": "array", "items": {"type": "string"}},
                "body": {"type": "string"},
                "body_chars": {"type": "integer"},
                "reveal": {"type": "boolean", "description": REVEAL}
            }), &["id"]),
            read_only: false,
        },
        Tool {
            name: "save_case",
            description: "Saves requests as a HAR file (for a bug report, or a regression test in pro-xy-native's repository). Secrets are masked in the file unless mask is false.".into(),
            schema: object(json!({
                "ids": {"type": "array", "items": {"type": "integer"}},
                "path": {"type": "string", "description": "Where to write it; default ~/pro-xy-cases/case-<time>.har."},
                "mask": {"type": "boolean", "description": "Default true."}
            }), &["ids"]),
            read_only: false,
        },
    ]
}

fn s<'a>(args: &'a Value, k: &str) -> Option<&'a str> {
    args.get(k)
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
}

fn n(args: &Value, k: &str) -> Option<u64> {
    args.get(k).and_then(Value::as_u64)
}

fn yes(args: &Value, k: &str) -> bool {
    args.get(k).and_then(Value::as_bool) == Some(true)
}

pub fn call(feed: &Feed, name: &str, args: &Value) -> Result<String, String> {
    if matches!(
        name,
        "status" | "list_requests" | "get_request" | "wait_for_request" | "replay" | "save_case"
    ) {
        feed.settle();
    }
    match name {
        "status" => Ok(status(feed)),
        "list_requests" => list_requests(feed, args),
        "get_request" => {
            let id = n(args, "id").ok_or("id is required")?;
            let state = feed.lock();
            let ex = state.store.get(id).ok_or_else(|| {
                format!("No request #{id} (it may have left the list; see list_requests).")
            })?;
            Ok(detail(ex, &Shown::from(args)))
        }
        "wait_for_request" => wait_for_request(feed, args),
        "logs" => logs(feed, args),
        "https_check" => https_check(feed, args),
        "rules_list" => rules(feed, &["list".into()], s(args, "kind")),
        "rules_add" => rules_add(feed, args),
        "rules_remove" => {
            let kind = s(args, "kind").ok_or("kind is required")?;
            let number = n(args, "number").ok_or("number is required")?;
            rules(
                feed,
                &["remove".into(), kind.into(), number.to_string()],
                None,
            )
        }
        "rules_switch" => {
            let kind = s(args, "kind").ok_or("kind is required")?;
            let action = if yes(args, "on") { "enable" } else { "disable" };
            let mut a = vec![action.to_owned(), kind.to_owned()];
            if let Some(number) = n(args, "number") {
                a.push(number.to_string());
            }
            rules(feed, &a, None)
        }
        "set_option" => set_option(feed, args),
        "send_request" => send_request(feed, args),
        "replay" => replay(feed, args),
        "save_case" => save_case(feed, args),
        other => Err(format!("unknown tool {other}")),
    }
}

/// How much to show, and whether secrets are masked.
struct Shown {
    body_chars: usize,
    reveal: bool,
}

impl Shown {
    fn from(args: &Value) -> Self {
        Self {
            body_chars: n(args, "body_chars").map_or(BODY_CHARS, |c| c as usize),
            reveal: yes(args, "reveal"),
        }
    }
    fn url(&self, u: &str) -> String {
        if self.reveal {
            u.to_owned()
        } else {
            redact::url(u)
        }
    }
    fn header(&self, k: &str, v: &str) -> String {
        if self.reveal {
            v.to_owned()
        } else {
            redact::header_value(k, v)
        }
    }
    fn text(&self, t: &str) -> String {
        if self.reveal {
            t.to_owned()
        } else {
            redact::text(t)
        }
    }
}

fn ago(ex: &Exchange) -> String {
    let secs = ex.started.elapsed().as_secs();
    match secs {
        0..60 => format!("{secs} s ago"),
        60..3600 => format!("{} min ago", secs / 60),
        _ => format!("{} h ago", secs / 3600),
    }
}

fn millis(ex: &Exchange) -> Option<u128> {
    ex.finished
        .map(|f| f.duration_since(ex.started).as_millis())
}

fn summary(ex: &Exchange, shown: &Shown) -> String {
    let status = match (ex.status, ex.res.state) {
        (Some(s), _) => s.to_string(),
        (None, _) if ex.finished.is_some() => "-".into(),
        (None, _) => "…".into(),
    };
    let mut line = format!(
        "#{}  {} {}  {}  {}",
        ex.seq,
        ex.method,
        status,
        shown.url(&ex.url),
        format_bytes(ex.res.bytes)
    );
    if let Some(ms) = millis(ex) {
        let _ = write!(line, "  {ms} ms");
    }
    let _ = write!(line, "  {}", ago(ex));
    let notes: Vec<String> = flags(ex)
        .into_iter()
        .map(|(_, why)| shown.url(&why))
        .collect();
    if !notes.is_empty() {
        let _ = write!(line, "  [{}]", notes.join("; "));
    }
    line
}

fn body_text(body: &crate::store::Body, shown: &Shown) -> String {
    if body.state != BodyState::Done {
        return "(still arriving)".into();
    }
    let mut out = match body.text.as_deref() {
        Some(t) if !t.is_empty() => {
            let mut text: String = t.chars().take(shown.body_chars).collect();
            let more = t.chars().count().saturating_sub(shown.body_chars);
            text = shown.text(&text);
            if more > 0 {
                let _ = write!(
                    text,
                    "\n… ({more} more characters; ask with a larger body_chars)"
                );
            }
            text
        }
        _ if body.bytes == 0 => "(empty)".into(),
        _ => format!("(binary, {} bytes: not shown)", body.bytes),
    };
    for flag in &body.flags {
        let _ = write!(out, "\n{flag}");
    }
    if body.cut {
        let _ = write!(
            out,
            "\n[only the first {} were kept]",
            format_bytes(pro_xy::control_socket::HISTORY_BODY as u64)
        );
    }
    out
}

fn detail(ex: &Exchange, shown: &Shown) -> String {
    let mut out = String::new();
    if !shown.reveal {
        out.push_str("(Secrets are masked as ‹hidden…›; reveal: true shows them.)\n");
    }
    let _ = writeln!(out, "{}", summary(ex, shown));
    if let Some(orig) = &ex.orig_url {
        let _ = writeln!(
            out,
            "URL replace changed {} into {}",
            shown.url(orig),
            shown.url(&ex.url)
        );
    }
    if let Some(source) = &ex.imported {
        let _ = writeln!(out, "Imported from {source}");
    }
    let _ = writeln!(out, "\nREQUEST {} {}", ex.method, shown.url(&ex.url));
    for (k, v) in &ex.req_headers {
        let _ = writeln!(out, "{k}: {}", shown.header(k, v));
    }
    if ex.req.bytes > 0 || ex.req.state != BodyState::Done {
        let _ = writeln!(
            out,
            "\nREQUEST BODY ({} bytes)\n{}",
            ex.req.bytes,
            body_text(&ex.req, shown)
        );
    }
    match ex.status {
        Some(status) => {
            let _ = writeln!(out, "\nRESPONSE {status}");
            for (k, v) in &ex.res_headers {
                let _ = writeln!(out, "{k}: {}", shown.header(k, v));
            }
            let _ = writeln!(
                out,
                "\nRESPONSE BODY ({} bytes{})\n{}",
                ex.res.bytes,
                if ex.res.aborted { ", aborted" } else { "" },
                body_text(&ex.res, shown)
            );
        }
        None if ex.finished.is_some() => {
            let _ = writeln!(out, "\nNO RESPONSE");
        }
        None => {
            let _ = writeln!(out, "\nWAITING FOR THE RESPONSE");
        }
    }
    out
}

struct Query {
    filter: Filter,
    term: Option<Term>,
}

impl Query {
    fn from(args: &Value) -> Result<Self, String> {
        let status = match s(args, "status") {
            Some(t) => crate::cli::tail::status_filter(t)?,
            None => StatusFilter::Any,
        };
        let filter = Filter::new(
            s(args, "url").unwrap_or(""),
            yes(args, "replaced_only"),
            status,
            &s(args, "method").unwrap_or("").to_ascii_uppercase(),
        );
        if let Some(e) = &filter.error {
            return Err(format!("url is not a valid regular expression: {e}"));
        }
        Ok(Self {
            filter,
            term: s(args, "search").and_then(Term::new),
        })
    }

    fn matches(&self, ex: &Exchange) -> bool {
        self.filter.matches(ex) && self.term.as_ref().is_none_or(|t| t.in_exchange(ex))
    }
}

fn connection_note(state: &State) -> Option<&'static str> {
    state.proxy.is_none().then_some(
        "No pro-xy is running for this user right now (start the window, `pro-xy-native --headless` or `pro-xy-native service install`); this server follows it once it starts.",
    )
}

fn list_requests(feed: &Feed, args: &Value) -> Result<String, String> {
    let q = Query::from(args)?;
    let limit = n(args, "limit").unwrap_or(30).clamp(1, 200) as usize;
    let after = n(args, "after_id").unwrap_or(0);
    let shown = Shown::from(args);
    let state = feed.lock();
    let rows: Vec<&Exchange> = state
        .store
        .rows()
        .iter()
        .filter(|ex| ex.seq > after && q.matches(ex))
        .collect();
    let mut out = String::new();
    if let Some(note) = connection_note(&state) {
        let _ = writeln!(out, "{note}");
    }
    let total = state.store.rows().len();
    let from = rows.len().saturating_sub(limit);
    let _ = writeln!(
        out,
        "{} of {} requests match{} (newest last):",
        rows.len(),
        total,
        if from > 0 {
            format!(", showing the last {limit}")
        } else {
            String::new()
        }
    );
    for ex in &rows[from..] {
        let _ = writeln!(out, "{}", summary(ex, &shown));
    }
    Ok(out)
}

fn finished(ex: &Exchange) -> bool {
    ex.finished.is_some() && ex.req.state == BodyState::Done && ex.res.state == BodyState::Done
}

fn wait_for_request(feed: &Feed, args: &Value) -> Result<String, String> {
    let q = Query::from(args)?;
    let shown = Shown::from(args);
    let timeout = n(args, "timeout_secs").unwrap_or(120).clamp(1, 600);
    let after = feed.lock().store.rows().back().map_or(0, |ex| ex.seq);
    let found = feed.wait_for(Duration::from_secs(timeout), |state| {
        state
            .store
            .rows()
            .iter()
            .find(|ex| ex.seq > after && finished(ex) && q.matches(ex))
            .map(|ex| detail(ex, &shown))
    });
    match found {
        Some(text) => Ok(text),
        None => {
            let state = feed.lock();
            let others = state
                .store
                .rows()
                .iter()
                .filter(|ex| ex.seq > after)
                .count();
            let mut out = format!(
                "No matching request finished within {timeout} s ({others} other requests arrived)."
            );
            if let Some(note) = connection_note(&state) {
                let _ = write!(out, "\n{note}");
            }
            Ok(out)
        }
    }
}

fn ca_line(home: &std::path::Path) -> String {
    let path = pro_xy::tls::ca_cert_path(home);
    let Ok(pem) = std::fs::read_to_string(&path) else {
        return format!(
            "none yet ({} is created when HTTPS decryption is switched on)",
            path.display()
        );
    };
    match pro_xy::tls::pem_cert_to_der(&pem) {
        Ok(der) => {
            let d = pro_xy::tls::describe(&der);
            format!(
                "{} (SHA-256 {}, valid until {})",
                path.display(),
                d["sha256"].as_str().unwrap_or("?"),
                d["notAfter"].as_str().unwrap_or("?")
            )
        }
        Err(e) => format!("{}: {e}", path.display()),
    }
}

fn status(feed: &Feed) -> String {
    let mut out = String::new();
    let live = ask(
        &feed.home,
        &json!({"cmd": "status"}),
        Duration::from_secs(3),
    );
    match &live {
        Ok(s) => {
            let flag = |k: &str| s.get(k).and_then(Value::as_bool) == Some(true);
            let _ = writeln!(
                out,
                "pro-xy {} is running (pid {}) for {}, on port {}{}.",
                s.get("version").and_then(Value::as_str).unwrap_or("?"),
                s.get("pid").and_then(Value::as_u64).unwrap_or(0),
                crate::cli::describe_uptime(
                    s.get("uptimeSecs").and_then(Value::as_u64).unwrap_or(0)
                ),
                s.get("port").and_then(Value::as_u64).unwrap_or(0),
                if flag("listenAll") {
                    ", open to other machines"
                } else {
                    " (this machine only)"
                }
            );
            let _ = writeln!(
                out,
                "HTTPS: {}",
                if flag("decryptHttps") {
                    "decrypted (rules apply to https://)"
                } else {
                    "passed through encrypted (rules apply to http:// only)"
                }
            );
            if let Some(c) = s.get("config").and_then(Value::as_str) {
                let _ = writeln!(out, "Config: {c}");
            }
        }
        Err(e) => {
            let _ = writeln!(out, "{e}");
        }
    }
    let _ = writeln!(out, "CA: {}", ca_line(&feed.home));
    let _ = writeln!(
        out,
        "Log: {}",
        pro_xy::config::log_path(&feed.home).display()
    );
    let state = feed.lock();
    let _ = writeln!(
        out,
        "Requests seen: {}{}",
        state.store.rows().len(),
        if state.missed > 0 {
            format!(" ({} events missed: this server fell behind)", state.missed)
        } else {
            String::new()
        }
    );
    out
}

fn logs(feed: &Feed, args: &Value) -> Result<String, String> {
    use std::io::{Read, Seek, SeekFrom};
    let path = pro_xy::config::log_path(&feed.home);
    let mut file = std::fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    // The end of the file is enough for the last lines.
    let start = len.saturating_sub(1 << 20);
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes);
    let search = s(args, "search").map(str::to_lowercase);
    let want = n(args, "lines").unwrap_or(60).clamp(1, 1000) as usize;
    let lines: Vec<&str> = text
        .lines()
        .skip(usize::from(start > 0)) // a partial first line
        .filter(|l| search.as_ref().is_none_or(|s| l.to_lowercase().contains(s)))
        .collect();
    let shown = Shown::from(args);
    let mut out = format!(
        "{} (last {} lines):\n",
        path.display(),
        want.min(lines.len())
    );
    for l in &lines[lines.len().saturating_sub(want)..] {
        let _ = writeln!(out, "{}", shown.url(l));
    }
    Ok(out)
}

fn https_check(feed: &Feed, args: &Value) -> Result<String, String> {
    let host = s(args, "host").ok_or("host is required")?;
    let host = host
        .trim_start_matches("https://")
        .split(['/', ':'])
        .next()
        .unwrap_or(host);
    let port = n(args, "port").unwrap_or(443);
    let v = ask(
        &feed.home,
        &json!({"cmd": "httpsCheck", "host": host, "port": port}),
        Duration::from_secs(20),
    )?;
    let mut out = String::new();
    let decrypt = v["decryptHttps"] == true;
    let _ = writeln!(
        out,
        "HTTPS decryption: {}",
        if decrypt {
            "on"
        } else {
            "off (browsers get the real server's certificate; nothing to trust)"
        }
    );
    match v.get("ca").filter(|c| !c.is_null()) {
        Some(ca) => {
            let _ = writeln!(
                out,
                "\nThe proxy's CA: {}\n  file {}\n  SHA-256 {}\n  valid {} to {}\n  A browser shows 'Your connection is not private' (ERR_CERT_AUTHORITY_INVALID) unless it trusts a certificate with exactly this fingerprint: a CA imported earlier and since re-created doesn't count. Chromium-based browsers on Linux (Chrome, Brave) read ~/.pki/nssdb when they start: `certutil -d sql:$HOME/.pki/nssdb -L` lists what they trust; Firefox has its own store.",
                ca["subject"].as_str().unwrap_or("?"),
                v["caPath"].as_str().unwrap_or("?"),
                ca["sha256"].as_str().unwrap_or("?"),
                ca["notBefore"].as_str().unwrap_or("?"),
                ca["notAfter"].as_str().unwrap_or("?"),
            );
        }
        None => {
            let _ = writeln!(
                out,
                "\nThe proxy's CA: {}",
                v["note"].as_str().unwrap_or("none")
            );
        }
    }
    if let Some(leaf) = v.get("leaf").filter(|l| !l.is_null()) {
        let _ = writeln!(
            out,
            "\nThe certificate browsers get for {host}: {}\n  names {}\n  issued by {}\n  valid {} to {}",
            leaf["subject"].as_str().unwrap_or("?"),
            leaf["names"],
            leaf["issuer"].as_str().unwrap_or("?"),
            leaf["notBefore"].as_str().unwrap_or("?"),
            leaf["notAfter"].as_str().unwrap_or("?"),
        );
    }
    let up = &v["upstream"];
    if up["verified"] == true {
        let c = &up["certificate"];
        let _ = writeln!(
            out,
            "\nThe real server {host}:{port}: its certificate checks out ({}, issued by {}, valid until {}).",
            c["subject"].as_str().unwrap_or("?"),
            c["issuer"].as_str().unwrap_or("?"),
            c["notAfter"].as_str().unwrap_or("?"),
        );
    } else {
        let _ = writeln!(
            out,
            "\nThe real server {host}:{port}: NOT verified: {}.{}",
            up["error"].as_str().unwrap_or("?"),
            if decrypt {
                " While decrypting, the proxy answers such a site with a 502 that says why (unless URL replace sends the request elsewhere)."
            } else {
                ""
            }
        );
    }
    Ok(out)
}

fn rules(feed: &Feed, args: &[String], kind: Option<&str>) -> Result<String, String> {
    let mut a = args.to_vec();
    if let Some(k) = kind {
        a.push(k.to_owned());
    }
    let o = crate::cli::rules::execute(&a, &feed.home)?;
    let mut out = o.out;
    if !o.notes.is_empty() {
        out.push_str(&o.notes);
    }
    Ok(out)
}

fn rules_add(feed: &Feed, args: &Value) -> Result<String, String> {
    let kind = s(args, "kind").ok_or("kind is required")?;
    let mut a = vec!["add".to_owned(), kind.to_owned()];
    if let Some(options) = args.get("options").and_then(Value::as_object) {
        for (k, v) in options {
            let name = format!("--{}", k.trim_start_matches('-'));
            match v {
                Value::Bool(true) => a.push(name),
                Value::Bool(false) | Value::Null => {}
                Value::String(text) => a.extend([name, text.clone()]),
                other => a.extend([name, other.to_string()]),
            }
        }
    }
    for switch in ["first", "force"] {
        if yes(args, switch) {
            a.push(format!("--{switch}"));
        }
    }
    rules(feed, &a, None)
}

fn set_option(feed: &Feed, args: &Value) -> Result<String, String> {
    let name = s(args, "name").ok_or("name is required")?;
    let value = args.get("value").cloned().unwrap_or(Value::Null);
    let config = pro_xy::config::load(&feed.home, false)
        .map_err(|e| e.to_string())?
        .ok_or("There is no ~/.pro-xyrc.json yet: start pro-xy once to create it.")?;
    let mut root = config.value().clone();
    let boolean = |v: &Value| -> Result<bool, String> {
        v.as_bool()
            .ok_or_else(|| format!("{name} takes true or false"))
    };
    match name {
        "forwardedHeaders" | "replaceBackHeaders" => {
            let v = if name == "forwardedHeaders" {
                Value::Bool(boolean(&value)?)
            } else {
                let list: Vec<Value> = value
                    .as_array()
                    .ok_or("replaceBackHeaders takes a list of header names")?
                    .iter()
                    .filter_map(|h| h.as_str().map(|h| Value::from(h.to_ascii_lowercase())))
                    .collect();
                Value::Array(list)
            };
            let section = root
                .as_object_mut()
                .ok_or("the config is not a JSON object")?
                .entry("pro-xy-url-replace")
                .or_insert_with(|| json!({"disabled": false, "replaces": []}));
            section
                .as_object_mut()
                .ok_or("\"pro-xy-url-replace\" is not an object")?
                .insert(name.to_owned(), v);
        }
        "decryptHttps" | "listenAll" => root[name] = Value::Bool(boolean(&value)?),
        "logLevel" => {
            let level = value.as_str().unwrap_or("").to_ascii_lowercase();
            if !["trace", "debug", "info", "warn", "error"].contains(&level.as_str()) {
                return Err("logLevel is one of trace, debug, info, warn, error".into());
            }
            root[name] = level.into();
        }
        other => return Err(format!("unknown option {other}")),
    }
    let config = pro_xy::config::Config::from_value(root).map_err(str::to_owned)?;
    pro_xy::config::save(&feed.home, &config).map_err(|e| e.to_string())?;
    let mut out = format!(
        "Saved {name} = {} in {}. A running proxy applies it within a second.",
        value,
        pro_xy::config::config_path(&feed.home).display()
    );
    if name == "decryptHttps" && value == true {
        out.push_str(
            " Browsers must trust the proxy's CA (~/.pro-xy-ca/ca.crt, created with the first decrypted request) or they refuse https:// sites; https_check shows its fingerprint.",
        );
    }
    Ok(out)
}

fn headers_from(v: Option<&Value>) -> Vec<(String, String)> {
    match v {
        Some(Value::Object(m)) => m
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    v.as_str().map_or_else(|| v.to_string(), str::to_owned),
                )
            })
            .collect(),
        Some(Value::Array(a)) => {
            pro_xy::control_socket::headers_of(&Value::Array(a.clone())).unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

fn send(
    feed: &Feed,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: &str,
    shown: &Shown,
) -> Result<String, String> {
    let answer = ask(
        &feed.home,
        &json!({
            "cmd": "send",
            "method": method,
            "url": url,
            "headers": pro_xy::control_socket::headers_json(headers),
            "body": pro_xy::control_socket::b64(body.as_bytes()),
        }),
        Duration::from_secs(120),
    )?;
    let res_headers = answer
        .get("headers")
        .and_then(pro_xy::control_socket::headers_of)
        .unwrap_or_default();
    let raw = answer
        .get("body")
        .and_then(Value::as_str)
        .and_then(pro_xy::control_socket::unb64)
        .unwrap_or_default();
    let media_type = crate::store::media_type(&res_headers);
    let charset = crate::store::charset(&res_headers);
    let decoded = crate::decode::decode_body(&crate::decode::DecodeInput {
        bytes: &raw,
        media_type: &media_type,
        charset: charset.as_deref(),
        encoding: crate::store::header(&res_headers, "content-encoding"),
        max_chars: shown.body_chars,
        partial: answer["truncated"] == true,
    });
    let mut out = String::new();
    if !shown.reveal {
        out.push_str("(Secrets are masked as ‹hidden…›; reveal: true shows them.)\n");
    }
    let _ = writeln!(
        out,
        "{method} {} -> {} in {} ms\n",
        shown.url(url),
        answer["status"],
        answer["millis"]
    );
    for (k, v) in &res_headers {
        let _ = writeln!(out, "{k}: {}", shown.header(k, v));
    }
    let body = match decoded.text {
        Some(t) => shown.text(&t),
        None if raw.is_empty() => "(empty)".into(),
        None => format!("(binary, {} bytes: not shown)", raw.len()),
    };
    let _ = writeln!(out, "\n{body}");
    for flag in decoded.flags {
        let _ = writeln!(out, "{flag}");
    }
    Ok(out)
}

fn send_request(feed: &Feed, args: &Value) -> Result<String, String> {
    let url = s(args, "url").ok_or("url is required")?;
    let method = s(args, "method").unwrap_or("GET").to_ascii_uppercase();
    let headers = headers_from(args.get("headers"));
    send(
        feed,
        &method,
        url,
        &headers,
        s(args, "body").unwrap_or(""),
        &Shown::from(args),
    )
}

fn replay(feed: &Feed, args: &Value) -> Result<String, String> {
    let id = n(args, "id").ok_or("id is required")?;
    let mut out = {
        let state = feed.lock();
        let ex = state
            .store
            .get(id)
            .ok_or_else(|| format!("No request #{id}."))?;
        if let Some(why) = crate::compose::cannot_replay(ex) {
            return Err(why);
        }
        crate::compose::replay_request(ex)?
    };
    if let Some(m) = s(args, "method") {
        out.method = m.to_ascii_uppercase();
    }
    if let Some(u) = s(args, "url") {
        out.url = u.to_owned();
    }
    if let Some(remove) = args.get("remove_headers").and_then(Value::as_array) {
        let gone: Vec<String> = remove
            .iter()
            .filter_map(|h| h.as_str().map(str::to_ascii_lowercase))
            .collect();
        out.headers
            .retain(|(k, _)| !gone.contains(&k.to_ascii_lowercase()));
    }
    for (k, v) in headers_from(args.get("set_headers")) {
        out.headers
            .retain(|(have, _)| !have.eq_ignore_ascii_case(&k));
        out.headers.push((k, v));
    }
    if let Some(b) = args.get("body").and_then(Value::as_str) {
        out.body = b.to_owned();
    }
    send(
        feed,
        &out.method,
        &out.url,
        &out.headers,
        &out.body,
        &Shown::from(args),
    )
}

/// Masks the secrets in a HAR document (headers, cookies, query strings, URLs, bodies).
fn mask_har(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if let (Some(Value::String(name)), Some(Value::String(value))) =
                (m.get("name").cloned(), m.get_mut("value"))
            {
                *value = redact::pair_value(&name, value);
            }
            for (k, child) in m.iter_mut() {
                match (k.as_str(), &mut *child) {
                    ("url" | "redirectURL", Value::String(s)) => *s = redact::url(s),
                    ("text", Value::String(s)) => *s = redact::text(s),
                    _ => mask_har(child),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(mask_har),
        _ => {}
    }
}

fn save_case(feed: &Feed, args: &Value) -> Result<String, String> {
    let ids: Vec<u64> = args
        .get("ids")
        .and_then(Value::as_array)
        .ok_or("ids is required")?
        .iter()
        .filter_map(Value::as_u64)
        .collect();
    let (mut doc, skipped, missing) = {
        let state = feed.lock();
        let rows: Vec<&Exchange> = ids.iter().filter_map(|id| state.store.get(*id)).collect();
        let missing = ids.len() - rows.len();
        let (doc, skipped) = crate::export::har(rows);
        (doc, skipped, missing)
    };
    let mask = args.get("mask").and_then(Value::as_bool) != Some(false);
    if mask {
        mask_har(&mut doc);
    }
    let path = match s(args, "path") {
        Some(p) => std::path::PathBuf::from(p),
        None => feed
            .home
            .join("pro-xy-cases")
            .join(format!("case-{}.har", crate::compose::timestamp())),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let count = doc["log"]["entries"].as_array().map_or(0, Vec::len);
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = format!("Saved {count} requests to {}", path.display());
    if missing > 0 {
        let _ = write!(out, "; {missing} ids weren't on the list");
    }
    if skipped > 0 {
        let _ = write!(out, "; {skipped} left out (tunnels or unfinished)");
    }
    out.push_str(if mask {
        ". Secrets in it are masked."
    } else {
        ". It holds secrets unmasked: keep it private."
    });
    Ok(out)
}
