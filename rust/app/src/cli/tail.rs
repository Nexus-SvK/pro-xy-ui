//! `pro-xy-native tail`: the running proxy's traffic, one line per finished request, filtered
//! and searched as in the window (it uses the window's store, decoding, filters and search).

use std::collections::HashSet;
use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

use super::Args;
use crate::search::Term;
use crate::settings::StatusFilter;
use crate::store::{BodyState, Exchange, Store};
use crate::ui::list::{Filter, flags, format_bytes};

const SWITCHES: [&str; 3] = ["replaced", "bodies", "json"];
const OPTIONS: [&str; 4] = ["url", "status", "method", "search"];
/// Response text printed under a line with --bodies, at most.
const BODY_CHARS: usize = 4000;

pub fn status_filter(text: &str) -> Result<StatusFilter, String> {
    Ok(match text.to_ascii_lowercase().as_str() {
        "any" | "all" => StatusFilter::Any,
        "2xx" | "success" => StatusFilter::Success,
        "3xx" | "redirect" => StatusFilter::Redirect,
        "4xx" => StatusFilter::ClientError,
        "5xx" => StatusFilter::ServerError,
        "errors" | "4xx5xx" | "4xx,5xx" => StatusFilter::Errors,
        other => {
            return Err(format!(
                "--status {other}: use 2xx, 3xx, 4xx, 5xx or errors (4xx and 5xx)"
            ));
        }
    })
}

/// What to show, and how.
struct View {
    filter: Filter,
    term: Option<Term>,
    bodies: bool,
    json: bool,
    color: bool,
    /// The local time zone's offset from UTC, in seconds.
    offset: i64,
}

fn local_offset() -> i64 {
    // `date +%z` prints +0100: a dependency-free way to learn the local time zone.
    std::process::Command::new("date")
        .arg("+%z")
        .output()
        .ok()
        .and_then(|o| {
            let t = String::from_utf8_lossy(&o.stdout).trim().to_owned();
            let sign = if t.starts_with('-') { -1 } else { 1 };
            let digits = t.trim_start_matches(['+', '-']);
            let (h, m) = (
                digits.get(0..2)?.parse::<i64>().ok()?,
                digits.get(2..4)?.parse::<i64>().ok()?,
            );
            Some(sign * (h * 3600 + m * 60))
        })
        .unwrap_or(0)
}

fn clock(offset: i64) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
        + offset;
    let s = secs.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

fn millis(ex: &Exchange) -> Option<u128> {
    ex.finished
        .map(|f| f.duration_since(ex.started).as_millis())
}

/// One line for a finished request: time, method, status, URL, size, time taken, notes.
pub fn line(ex: &Exchange, time: &str, color: bool) -> String {
    let status = ex.status.map_or("-".to_owned(), |s| s.to_string());
    let status = match (color, ex.status) {
        (true, Some(s)) => {
            let code = match s {
                200..300 => "32",
                300..400 => "36",
                400..500 => "33",
                _ => "31",
            };
            format!("\x1b[{code}m{status}\x1b[0m")
        }
        _ => status,
    };
    let mut out = format!(
        "{time}  {:<6} {status}  {}  {}",
        ex.method,
        ex.url,
        format_bytes(ex.res.bytes)
    );
    if let Some(ms) = millis(ex) {
        out.push_str(&format!("  {ms} ms"));
    }
    let notes: Vec<String> = flags(ex).into_iter().map(|(_, why)| why).collect();
    if !notes.is_empty() {
        let notes = format!("  [{}]", notes.join("; "));
        out.push_str(&if color {
            format!("\x1b[2m{notes}\x1b[0m")
        } else {
            notes
        });
    }
    out
}

/// A finished request as one JSON object (for jq and scripts).
pub fn record(ex: &Exchange, time: &str, bodies: bool) -> Value {
    let pairs = |h: &[(String, String)]| -> Value {
        Value::Array(h.iter().map(|(k, v)| json!([k, v])).collect())
    };
    let mut v = json!({
        "time": time,
        "method": ex.method,
        "url": ex.url,
        "origUrl": ex.orig_url,
        "status": ex.status,
        "ms": millis(ex).map(|m| m as u64),
        "contentType": ex.content_type,
        "reqBytes": ex.req.bytes,
        "resBytes": ex.res.bytes,
        "reqHeaders": pairs(&ex.req_headers),
        "resHeaders": pairs(&ex.res_headers),
        "notes": flags(ex).into_iter().map(|(_, why)| why).collect::<Vec<_>>(),
    });
    if bodies {
        v["reqBody"] = ex.req.sent_text().map(Value::from).unwrap_or(Value::Null);
        v["resBody"] = ex.res.sent_text().map(Value::from).unwrap_or(Value::Null);
    }
    v
}

fn body_lines(ex: &Exchange) -> String {
    let text = match ex.res.text.as_deref() {
        Some("") | None if ex.res.bytes == 0 => return String::new(),
        Some(t) => t,
        None => return format!("  (binary, {} bytes)\n", ex.res.bytes),
    };
    let mut shown: String = text.chars().take(BODY_CHARS).collect();
    let more = text.chars().count().saturating_sub(BODY_CHARS);
    if more > 0 {
        shown.push_str(&format!("\n… ({more} more characters)"));
    }
    shown
        .lines()
        .map(|l| format!("  {l}\n"))
        .collect::<String>()
}

impl View {
    fn shows(&self, ex: &Exchange) -> bool {
        self.filter.matches(ex) && self.term.as_ref().is_none_or(|t| t.in_exchange(ex))
    }

    fn print(&self, ex: &Exchange, out: &mut impl Write) -> std::io::Result<()> {
        let time = clock(self.offset);
        if self.json {
            writeln!(out, "{}", record(ex, &time, self.bodies))?;
        } else {
            writeln!(out, "{}", line(ex, &time, self.color))?;
            if self.bodies {
                write!(out, "{}", body_lines(ex))?;
            }
        }
        out.flush()
    }
}

/// Prints the requests that finished since the last call; `printed` remembers which.
fn print_finished(
    store: &Store,
    view: &View,
    printed: &mut HashSet<u64>,
    out: &mut impl Write,
) -> std::io::Result<()> {
    for ex in store.rows() {
        let done = ex.req.state == BodyState::Done && ex.res.state == BodyState::Done;
        if done && ex.finished.is_some() && printed.insert(ex.seq) && view.shows(ex) {
            view.print(ex, out)?;
        }
    }
    if let Some(oldest) = store.rows().front().map(|ex| ex.seq) {
        printed.retain(|&seq| seq >= oldest);
    }
    Ok(())
}

/// A line from the socket, or the end of the connection.
enum Incoming {
    Line(String),
    Closed,
}

#[cfg(unix)]
fn connect(home: &Path) -> Option<mpsc::Receiver<Incoming>> {
    let path = pro_xy::control_socket::socket_path(home);
    let mut stream = std::os::unix::net::UnixStream::connect(path).ok()?;
    stream.write_all(b"{\"cmd\":\"events\"}\n").ok()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stream).lines() {
            match line {
                Ok(l) => {
                    if tx.send(Incoming::Line(l)).is_err() {
                        return;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(Incoming::Closed);
    });
    Some(rx)
}

#[cfg(not(unix))]
fn connect(_home: &Path) -> Option<mpsc::Receiver<Incoming>> {
    None
}

pub fn run(args: &[String], home: &Path) -> Result<ExitCode, String> {
    let a = Args::parse(args, &SWITCHES)?;
    if let Some(name) = a.unknown(&[&SWITCHES[..], &OPTIONS[..]].concat()) {
        return Err(format!("unknown option {name}\n\n{}", super::usage()));
    }
    let status = a.get("status").map(status_filter).transpose()?;
    let filter = Filter::new(
        a.get("url").unwrap_or(""),
        a.has("replaced"),
        status.unwrap_or_default(),
        &a.get("method").unwrap_or("").to_ascii_uppercase(),
    );
    if let Some(e) = &filter.error {
        return Err(format!("--url is not a valid regular expression: {e}"));
    }
    let view = View {
        filter,
        term: a.get("search").and_then(Term::new),
        bodies: a.has("bodies"),
        json: a.has("json"),
        color: std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
        offset: local_offset(),
    };
    let mut out = std::io::stdout().lock();
    let mut said_waiting = false;
    loop {
        let Some(rx) = connect(home) else {
            if !said_waiting {
                eprintln!(
                    "Waiting for a pro-xy to start (start one with `pro-xy-native --headless` or `pro-xy-native service install`; Ctrl+C to quit)…"
                );
                said_waiting = true;
            }
            std::thread::sleep(Duration::from_secs(1));
            continue;
        };
        said_waiting = false;
        let mut store = Store::new(2000, crate::store::DEFAULT_BODY_LIMIT, Arc::new(|| {}));
        let mut printed = HashSet::new();
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Incoming::Line(l)) => {
                    if let Some(event) = pro_xy::control_socket::event_from_json(&l) {
                        store.apply(event);
                    } else if let Ok(v) = serde_json::from_str::<Value>(&l) {
                        match v.get("type").and_then(Value::as_str) {
                            Some("hello") => eprintln!(
                                "Following pro-xy on port {} (Ctrl+C to quit)",
                                v.get("port").and_then(Value::as_u64).unwrap_or(0)
                            ),
                            Some("missed") => eprintln!(
                                "(missed {} events: this terminal fell behind)",
                                v.get("events").and_then(Value::as_u64).unwrap_or(0)
                            ),
                            _ => {}
                        }
                    }
                }
                Ok(Incoming::Closed) => {
                    eprintln!("The proxy stopped; waiting for it to start again…");
                    said_waiting = true;
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            store.poll();
            if print_finished(&store, &view, &mut printed, &mut out).is_err() {
                return Ok(ExitCode::SUCCESS); // the reader of our output went away (| head)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use pro_xy::events::Event;

    fn finished(store: &mut Store, id: u64, method: &str, url: &str, status: u16, body: &str) {
        store.apply(Event::Request {
            id,
            method: method.into(),
            url: url.into(),
            orig_url: (id == 2).then(|| "https://api.test/v1".to_owned()),
            headers: vec![],
            body: Bytes::new(),
        });
        store.apply(Event::Response {
            id,
            status,
            headers: vec![("content-type".into(), "application/json".into())],
        });
        store.apply(Event::Chunk {
            id,
            data: Bytes::from(body.to_owned()),
        });
        store.apply(Event::End {
            id,
            bytes: body.len() as u64,
            aborted: false,
        });
    }

    fn settle(store: &mut Store) {
        for _ in 0..200 {
            store.poll();
            if store.rows().iter().all(|r| r.res.state == BodyState::Done) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn view(url: &str, status: StatusFilter, method: &str, search: &str) -> View {
        View {
            filter: Filter::new(url, false, status, method),
            term: Term::new(search),
            bodies: false,
            json: false,
            color: false,
            offset: 0,
        }
    }

    #[test]
    fn prints_each_finished_request_once_with_the_filters() {
        let mut store = Store::new(10, 1 << 20, Arc::new(|| {}));
        finished(
            &mut store,
            1,
            "GET",
            "http://a.test/ok",
            200,
            r#"{"id":"ORD-1"}"#,
        );
        finished(
            &mut store,
            2,
            "POST",
            "http://a.test/fail",
            503,
            r#"{"error":"busy"}"#,
        );
        // Still waiting for its response: not printed yet.
        store.apply(Event::Request {
            id: 3,
            method: "GET".into(),
            url: "http://a.test/slow".into(),
            orig_url: None,
            headers: vec![],
            body: Bytes::new(),
        });
        settle(&mut store);
        let run = |v: &View, printed: &mut HashSet<u64>| {
            let mut out = Vec::new();
            print_finished(&store, v, printed, &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        let mut printed = HashSet::new();
        let all = run(&view("", StatusFilter::Any, "", ""), &mut printed);
        assert_eq!(all.lines().count(), 2, "{all}");
        assert!(all.contains("GET    200  http://a.test/ok"), "{all}");
        assert!(all.contains("[Replaced: https://api.test/v1]"), "{all}");
        // Printed once only.
        assert_eq!(run(&view("", StatusFilter::Any, "", ""), &mut printed), "");
        // The filters and search, as in the window.
        let only = |v: View| run(&v, &mut HashSet::new());
        assert_eq!(
            only(view("", StatusFilter::Errors, "", "")).lines().count(),
            1
        );
        assert_eq!(
            only(view("", StatusFilter::Any, "GET", "")).lines().count(),
            1
        );
        assert_eq!(
            only(view("/fail$", StatusFilter::Any, "", ""))
                .lines()
                .count(),
            1
        );
        assert!(only(view("", StatusFilter::Any, "", "ord-1")).contains("/ok"));
        assert_eq!(only(view("", StatusFilter::Any, "", "nowhere")), "");
    }

    #[test]
    fn json_records_hold_what_scripts_need() {
        let mut store = Store::new(10, 1 << 20, Arc::new(|| {}));
        finished(
            &mut store,
            2,
            "POST",
            "http://a.test/x",
            201,
            r#"{"b":1,"a":2}"#,
        );
        settle(&mut store);
        let r = record(&store.rows()[0], "10:00:00", true);
        assert_eq!(r["status"], 201);
        assert_eq!(r["origUrl"], "https://api.test/v1");
        // The body as sent, not as formatted for reading.
        assert_eq!(r["resBody"], r#"{"b":1,"a":2}"#);
        assert_eq!(r["resHeaders"][0][0], "content-type");
    }

    #[test]
    fn statuses_and_colors() {
        assert_eq!(status_filter("4XX").unwrap(), StatusFilter::ClientError);
        assert_eq!(status_filter("errors").unwrap(), StatusFilter::Errors);
        assert!(status_filter("teapot").is_err());
        let mut store = Store::new(10, 1 << 20, Arc::new(|| {}));
        finished(&mut store, 1, "GET", "http://a.test/", 404, "{}");
        settle(&mut store);
        assert!(line(&store.rows()[0], "t", true).contains("\x1b[33m404\x1b[0m"));
        assert!(!line(&store.rows()[0], "t", false).contains('\x1b'));
    }
}
