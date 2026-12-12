//! The local control socket (ADR-022): how `pro-xy-native tail` and `status` reach a proxy that
//! is already running (the background service, `--headless`, or the window's), over SSH too.
//!
//! A Unix socket under HOME, in a folder only its owner can open (0700), so no other user and
//! nothing on the network can connect. One JSON command per connection, newline-terminated:
//! - `{"cmd":"status"}` answers one JSON line: version, pid, port, listenAll, decryptHttps.
//! - `{"cmd":"events"}` answers a `{"type":"hello",…}` line, then every traffic event as a JSON
//!   line (bodies in base64) until the client disconnects.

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

/// Fans traffic events out to the connected readers.
#[derive(Clone)]
pub struct Hub {
    tx: broadcast::Sender<Event>,
}

impl Default for Hub {
    fn default() -> Self {
        Self {
            tx: broadcast::channel(BACKLOG).0,
        }
    }
}

impl Hub {
    /// Passes an event to every reader (nothing to do when none is connected).
    pub fn publish(&self, event: &Event) {
        if self.tx.receiver_count() > 0 {
            let _ = self.tx.send(event.clone());
        }
    }
}

fn b64(data: &[u8]) -> String {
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

fn unb64(text: &str) -> Option<Vec<u8>> {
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

fn headers_json(headers: &[(String, String)]) -> Value {
    Value::Array(headers.iter().map(|(k, v)| json!([k, v])).collect())
}

fn headers_of(v: &Value) -> Option<Vec<(String, String)>> {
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
            let cmd = serde_json::from_str::<Value>(&line)
                .ok()
                .and_then(|v| v.get("cmd")?.as_str().map(str::to_owned))
                .unwrap_or_default();
            match cmd.as_str() {
                "status" => {
                    let _ = write
                        .write_all(format!("{}\n", status_json(&proxy, started)).as_bytes())
                        .await;
                }
                "events" => {
                    let mut rx = hub.tx.subscribe();
                    let mut hello = status_json(&proxy, started);
                    hello["type"] = "hello".into();
                    if write
                        .write_all(format!("{hello}\n").as_bytes())
                        .await
                        .is_err()
                    {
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
    fn base64_matches_the_standard() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foobar"), "Zm9vYmFy");
        assert_eq!(unb64("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(unb64("Zg==").unwrap(), b"f");
    }
}
