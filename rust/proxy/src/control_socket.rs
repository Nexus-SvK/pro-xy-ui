//! The local control socket (ADR-022): how `pro-xy-native tail` and `status` reach a proxy that
//! is already running (the background service, `--headless`, or the window's), over SSH too.
//!
//! A Unix socket under HOME, in a folder only its owner can open (0700), so no other user and
//! nothing on the network can connect. One JSON command per connection, newline-terminated:
//! - `{"cmd":"status"}` answers one JSON line: version, pid, port, listenAll, decryptHttps.
//! - `{"cmd":"events"}` answers a `{"type":"hello",…}` line, then every traffic event as a JSON
//!   line (bodies in base64) until the client disconnects. With `"history":true`, the last
//!   requests' events come first (ADR-024).
//! - `{"cmd":"send",…}` sends a request through the proxy's plugins (ADR-024).
//! - `{"cmd":"httpsCheck","host":…}` reports on HTTPS decryption for a host (ADR-024).

use std::path::{Path, PathBuf};
use std::time::Instant;

use bytes::Bytes;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::broadcast;

use crate::Proxy;
use crate::events::Event;

/// Events kept for a slow reader before it is told it missed some.
const BACKLOG: usize = 4096;

/// Unix socket paths must be shorter than this (`sockaddr_un.sun_path`, 108 on Linux).
const MAX_SOCKET_PATH: usize = 100;

/// `~/.local/state/pro-xy-native/control.sock`; when HOME's path makes that too long for a
/// Unix socket, `$XDG_RUNTIME_DIR/pro-xy-native-<hash of HOME>.sock` (that folder is the
/// user's own, 0700) — the same for the proxy and for `tail`, and different for each HOME.
pub fn socket_path(home: &Path) -> PathBuf {
    let path = home.join(".local/state/pro-xy-native/control.sock");
    if path.as_os_str().len() <= MAX_SOCKET_PATH {
        return path;
    }
    match std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => {
            // FNV-1a: short, stable across runs and builds (std's hasher is neither).
            let hash = home
                .as_os_str()
                .as_encoded_bytes()
                .iter()
                .fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
                    (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
                });
            PathBuf::from(dir).join(format!("pro-xy-native-{hash:016x}.sock"))
        }
        None => path, // too long, and nowhere else: `serve` says why
    }
}

/// Requests the history keeps (the last ones), and bytes of bodies it keeps in all.
const HISTORY_REQUESTS: usize = 500;
const HISTORY_BYTES: usize = 32 << 20;
/// Bytes of each body the history keeps, plus one so a reader with this limit sees it was cut.
pub const HISTORY_BODY: usize = 1 << 20;

/// The last requests' events, so a reader that connects late (`pro-xy-native mcp`) sees what
/// happened before it did. Bodies are kept up to [`HISTORY_BODY`] bytes.
#[derive(Default)]
struct History {
    events: std::collections::VecDeque<Event>,
    requests: usize,
    bytes: usize,
    /// Response bytes kept so far for each request still receiving its body.
    kept: std::collections::HashMap<crate::events::Id, usize>,
}

fn event_bytes(e: &Event) -> usize {
    match e {
        Event::Request { body, .. } | Event::RequestBody { body, .. } => body.len(),
        Event::Chunk { data, .. } => data.len(),
        _ => 0,
    }
}

fn cut(body: &Bytes) -> Bytes {
    body.slice(..body.len().min(HISTORY_BODY + 1))
}

impl History {
    fn record(&mut self, event: &Event) {
        let event = match event {
            Event::Request {
                id,
                method,
                url,
                orig_url,
                headers,
                body,
            } => {
                self.requests += 1;
                self.kept.insert(*id, 0);
                Event::Request {
                    id: *id,
                    method: method.clone(),
                    url: url.clone(),
                    orig_url: orig_url.clone(),
                    headers: headers.clone(),
                    body: cut(body),
                }
            }
            Event::RequestBody { id, body, bytes } => Event::RequestBody {
                id: *id,
                body: cut(body),
                bytes: *bytes,
            },
            Event::Chunk { id, data } => {
                let Some(kept) = self.kept.get_mut(id) else {
                    return; // its request left the history
                };
                let room = (HISTORY_BODY + 1).saturating_sub(*kept);
                if room == 0 {
                    return;
                }
                let data = data.slice(..data.len().min(room));
                *kept += data.len();
                Event::Chunk { id: *id, data }
            }
            Event::End { id, .. } => {
                self.kept.remove(id);
                event.clone()
            }
            Event::Response { .. } => event.clone(),
        };
        self.bytes += event_bytes(&event);
        self.events.push_back(event);
        // Over a limit, drop the oldest events; then the rest of a dropped request's events
        // up front (its response, chunks, end), which no reader could place.
        while self.requests > HISTORY_REQUESTS
            || self.bytes > HISTORY_BYTES
            || self
                .events
                .front()
                .is_some_and(|e| !matches!(e, Event::Request { .. }))
        {
            let Some(gone) = self.events.pop_front() else {
                break;
            };
            self.bytes -= event_bytes(&gone);
            if let Event::Request { id, .. } = gone {
                self.requests -= 1;
                self.kept.remove(&id);
            }
        }
    }
}

/// Fans traffic events out to the connected readers, and keeps the last ones.
#[derive(Clone)]
pub struct Hub {
    tx: broadcast::Sender<Event>,
    history: std::sync::Arc<std::sync::Mutex<History>>,
}

impl Default for Hub {
    fn default() -> Self {
        Self {
            tx: broadcast::channel(BACKLOG).0,
            history: Default::default(),
        }
    }
}

impl Hub {
    /// Keeps the event and passes it to every reader.
    pub fn publish(&self, event: &Event) {
        // Under the lock, so a reader joining now gets each event once: in the history or live.
        let mut history = self.history.lock().unwrap_or_else(|e| e.into_inner());
        history.record(event);
        if self.tx.receiver_count() > 0 {
            let _ = self.tx.send(event.clone());
        }
    }

    /// The history so far and the live events after it, without a gap or a repeat.
    fn subscribe(&self, with_history: bool) -> (Vec<Event>, broadcast::Receiver<Event>) {
        let history = self.history.lock().unwrap_or_else(|e| e.into_inner());
        let past = if with_history {
            history.events.iter().cloned().collect()
        } else {
            Vec::new()
        };
        (past, self.tx.subscribe())
    }
}

pub fn b64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, &b)| acc | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn unb64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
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

pub fn headers_json(headers: &[(String, String)]) -> Value {
    Value::Array(headers.iter().map(|(k, v)| json!([k, v])).collect())
}

pub fn headers_of(v: &Value) -> Option<Vec<(String, String)>> {
    v.as_array()?
        .iter()
        .map(|pair| {
            Some((
                pair.get(0)?.as_str()?.to_owned(),
                pair.get(1)?.as_str()?.to_owned(),
            ))
        })
        .collect()
}

/// An event as one JSON line (without the newline).
pub fn event_to_json(event: &Event) -> String {
    let v = match event {
        Event::Request {
            id,
            method,
            url,
            orig_url,
            headers,
            body,
        } => json!({"type": "request", "id": id, "method": method, "url": url,
                    "origUrl": orig_url, "headers": headers_json(headers), "body": b64(body)}),
        Event::RequestBody { id, body, bytes } => {
            json!({"type": "requestBody", "id": id, "body": b64(body), "bytes": bytes})
        }
        Event::Response {
            id,
            status,
            headers,
        } => json!({"type": "response", "id": id, "status": status,
                    "headers": headers_json(headers)}),
        Event::Chunk { id, data } => json!({"type": "chunk", "id": id, "data": b64(data)}),
        Event::End { id, bytes, aborted } => {
            json!({"type": "end", "id": id, "bytes": bytes, "aborted": aborted})
        }
    };
    v.to_string()
}

/// An event read back from [`event_to_json`]; None for other lines (hello, notes).
pub fn event_from_json(line: &str) -> Option<Event> {
    let v: Value = serde_json::from_str(line).ok()?;
    let id = v.get("id")?.as_u64()?;
    let bytes = |k: &str| -> Option<Bytes> { Some(Bytes::from(unb64(v.get(k)?.as_str()?)?)) };
    Some(match v.get("type")?.as_str()? {
        "request" => Event::Request {
            id,
            method: v.get("method")?.as_str()?.to_owned(),
            url: v.get("url")?.as_str()?.to_owned(),
            orig_url: v.get("origUrl").and_then(Value::as_str).map(str::to_owned),
            headers: headers_of(v.get("headers")?)?,
            body: bytes("body")?,
        },
        "requestBody" => Event::RequestBody {
            id,
            body: bytes("body")?,
            bytes: v.get("bytes")?.as_u64()?,
        },
        "response" => Event::Response {
            id,
            status: u16::try_from(v.get("status")?.as_u64()?).ok()?,
            headers: headers_of(v.get("headers")?)?,
        },
        "chunk" => Event::Chunk {
            id,
            data: bytes("data")?,
        },
        "end" => Event::End {
            id,
            bytes: v.get("bytes")?.as_u64()?,
            aborted: v.get("aborted")?.as_bool()?,
        },
        _ => return None,
    })
}

/// `{"cmd":"send","method","url","headers":[[k,v]],"body":base64,"limit"}`: the request goes
/// through this proxy's plugins as the composer's do, and shows up in its traffic.
async fn send(proxy: &Proxy, request: &Value) -> Value {
    let text = |k: &str| request.get(k).and_then(Value::as_str).unwrap_or("");
    let headers = request
        .get("headers")
        .and_then(headers_of)
        .unwrap_or_default();
    let Some(body) = unb64(text("body")) else {
        return json!({"error": "body is not base64"});
    };
    let limit = request
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(HISTORY_BODY, |l| l as usize);
    match proxy
        .send(
            if text("method").is_empty() {
                "GET"
            } else {
                text("method")
            },
            text("url"),
            &headers,
            Bytes::from(body),
            limit,
        )
        .await
    {
        Ok(sent) => json!({
            "status": sent.status,
            "headers": headers_json(&sent.headers),
            "body": b64(&sent.body),
            "truncated": sent.truncated,
            "millis": sent.millis,
        }),
        Err(e) => json!({"error": e}),
    }
}

fn status_json(proxy: &Proxy, started: Instant) -> Value {
    let config = proxy.config();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "port": config.port(),
        "listenAll": config.listen_all(),
        "decryptHttps": config.decrypt_https(),
        "uptimeSecs": started.elapsed().as_secs(),
        "config": crate::config::config_path(proxy.home()).display().to_string(),
    })
}

/// Serves the control socket for `proxy` until the task is dropped. Fails when another live
/// proxy already serves it; a socket file left by a process that ended is replaced.
#[cfg(unix)]
pub async fn serve(proxy: Proxy, hub: Hub) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let path = socket_path(proxy.home());
    if path.as_os_str().len() > MAX_SOCKET_PATH {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "{} is too long for a Unix socket, and XDG_RUNTIME_DIR isn't set",
                path.display()
            ),
        ));
    }
    let dir = path.parent().expect("INFALLIBLE: the path has a folder");
    if std::env::var_os("XDG_RUNTIME_DIR").is_none_or(|d| Path::new(&d) != dir) {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        // The folder keeps other users out; make sure an existing one does too.
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    if path.exists() {
        if tokio::net::UnixStream::connect(&path).await.is_ok() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                format!("another pro-xy already serves {}", path.display()),
            ));
        }
        std::fs::remove_file(&path)?;
    }
    let listener = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let started = Instant::now();
    loop {
        let (stream, _) = listener.accept().await?;
        let (proxy, hub) = (proxy.clone(), hub.clone());
        tokio::spawn(async move {
            let (read, mut write) = stream.into_split();
            let mut lines = BufReader::new(read).lines();
            let Ok(Some(line)) = lines.next_line().await else {
                return;
            };
            let request = serde_json::from_str::<Value>(&line).unwrap_or(Value::Null);
            let cmd = request
                .get("cmd")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            match cmd.as_str() {
                "send" => {
                    let answer = send(&proxy, &request).await;
                    let _ = write.write_all(format!("{answer}\n").as_bytes()).await;
                }
                "httpsCheck" => {
                    let host = request.get("host").and_then(Value::as_str).unwrap_or("");
                    let port = request
                        .get("port")
                        .and_then(Value::as_u64)
                        .and_then(|p| u16::try_from(p).ok())
                        .unwrap_or(443);
                    let answer = proxy.https_check(host, port).await;
                    let _ = write.write_all(format!("{answer}\n").as_bytes()).await;
                }
                "status" => {
                    let _ = write
                        .write_all(format!("{}\n", status_json(&proxy, started)).as_bytes())
                        .await;
                }
                "events" => {
                    let with_history =
                        request.get("history").and_then(Value::as_bool) == Some(true);
                    let (past, mut rx) = hub.subscribe(with_history);
                    let mut hello = status_json(&proxy, started);
                    hello["type"] = "hello".into();
                    hello["history"] = past.len().into();
                    let mut text = format!("{hello}\n");
                    for event in &past {
                        text.push_str(&event_to_json(event));
                        text.push('\n');
                    }
                    if write.write_all(text.as_bytes()).await.is_err() {
                        return;
                    }
                    loop {
                        let line = match rx.recv().await {
                            Ok(event) => event_to_json(&event),
                            Err(broadcast::error::RecvError::Lagged(n)) => {
                                json!({"type": "missed", "events": n}).to_string()
                            }
                            Err(broadcast::error::RecvError::Closed) => return,
                        };
                        if write
                            .write_all(format!("{line}\n").as_bytes())
                            .await
                            .is_err()
                        {
                            return; // the reader went away
                        }
                    }
                }
                other => {
                    let _ = write
                        .write_all(
                            format!(
                                "{}\n",
                                json!({"error": format!("unknown command {other:?}")})
                            )
                            .as_bytes(),
                        )
                        .await;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_survive_the_round_trip() {
        let events = [
            Event::Request {
                id: 7,
                method: "POST".into(),
                url: "http://a.test/x".into(),
                orig_url: Some("http://b.test/x".into()),
                headers: vec![("content-type".into(), "text/plain".into())],
                body: Bytes::from_static(b"hello \x00\xff world"),
            },
            Event::RequestBody {
                id: 7,
                body: Bytes::from_static(b"ab"),
                bytes: 10,
            },
            Event::Response {
                id: 7,
                status: 201,
                headers: vec![],
            },
            Event::Chunk {
                id: 7,
                data: Bytes::from_static(b"x"),
            },
            Event::End {
                id: 7,
                bytes: 1,
                aborted: true,
            },
        ];
        for e in events {
            let back = event_from_json(&event_to_json(&e)).unwrap();
            assert_eq!(format!("{back:?}"), format!("{e:?}"));
        }
        assert!(event_from_json(r#"{"type":"hello","port":1}"#).is_none());
    }

    #[test]
    fn a_long_home_falls_back_to_the_runtime_folder() {
        let short = socket_path(Path::new("/home/u"));
        assert_eq!(
            short,
            Path::new("/home/u/.local/state/pro-xy-native/control.sock")
        );
        if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
            let long = Path::new("/tmp").join("x".repeat(120));
            let path = socket_path(&long);
            assert!(path.starts_with(&rt), "{}", path.display());
            assert!(path.as_os_str().len() <= MAX_SOCKET_PATH);
            assert_eq!(path, socket_path(&long), "the same for the proxy and tail");
            assert_ne!(path, socket_path(&Path::new("/tmp").join("y".repeat(120))));
        }
    }

    #[test]
    fn the_history_keeps_the_last_requests_and_cuts_big_bodies() {
        let mut h = History::default();
        let request = |id| Event::Request {
            id,
            method: "GET".into(),
            url: format!("http://a.test/{id}"),
            orig_url: None,
            headers: vec![],
            body: Bytes::new(),
        };
        for id in 0..(HISTORY_REQUESTS as u64 + 20) {
            h.record(&request(id));
            h.record(&Event::End {
                id,
                bytes: 0,
                aborted: false,
            });
        }
        assert_eq!(h.requests, HISTORY_REQUESTS);
        assert!(matches!(
            h.events.front(),
            Some(Event::Request { id: 20, .. })
        ));
        // A big body is kept up to the limit and one byte more (so a reader sees the cut).
        h.record(&request(9999));
        for _ in 0..3 {
            h.record(&Event::Chunk {
                id: 9999,
                data: Bytes::from(vec![b'x'; HISTORY_BODY / 2 + 10]),
            });
        }
        let kept: usize = h
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Chunk { id: 9999, data } => Some(data.len()),
                _ => None,
            })
            .sum();
        assert_eq!(kept, HISTORY_BODY + 1);
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foobar"), "Zm9vYmFy");
        assert_eq!(unb64("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(unb64("Zg==").unwrap(), b"f");
    }
}
