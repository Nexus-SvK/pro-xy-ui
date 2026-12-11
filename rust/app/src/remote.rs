//! Watching a pro-xy on another machine: a small socket.io 4 client for pro-xy-ws-api 1.x
//! (protocol 2, https://github.com/Nexus-SvK/pro-xy-ws-api), over a plain WebSocket.
//!
//! Only what pro-xy-ws-api uses: Engine.IO 4 over WebSocket (open, ping/pong, message),
//! socket.io connect with `auth.token`, events, and binary events whose attachments carry
//! body chunks. Traffic becomes the same `pro_xy::events::Event`s the in-process proxy sends.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use pro_xy::events::Event;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

/// The pro-xy-ws-api protocol this app speaks (its `hello` event says which it serves).
pub const PROTOCOL: u64 = 2;
pub const UPGRADE_HINT: &str = "npm i -g github:Nexus-SvK/pro-xy-ws-api#v1.0.0";
/// Request bodies kept per request while they arrive (the store cuts them to its own limit).
const MAX_REQUEST_BODY: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Connected,
    /// Lost or not reachable; retrying. The reason, phrased for people.
    Retrying(String),
    /// The proxy said no (token); not retried.
    Refused(String),
}

#[derive(Debug, Clone)]
pub enum RemoteEvent {
    Status(Status),
    Hello {
        plugin: String,
        version: String,
        protocol: u64,
    },
    Config(Value),
    Traffic(Event),
}

enum Command {
    Send(String),
    Close,
}

/// A connection to a remote proxy; drop or `close` to end it.
pub struct Remote {
    pub url: String,
    commands: mpsc::UnboundedSender<Command>,
    events: mpsc::UnboundedReceiver<RemoteEvent>,
}

impl Remote {
    pub fn connect(
        runtime: &tokio::runtime::Runtime,
        url: &str,
        token: Option<String>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, String> {
        let ws_url = websocket_url(url)?;
        let (commands, command_rx) = mpsc::unbounded_channel();
        let (event_tx, events) = mpsc::unbounded_channel();
        runtime.spawn(run(ws_url, token, command_rx, event_tx, wake));
        Ok(Self {
            url: url.trim().to_owned(),
            commands,
            events,
        })
    }

    pub fn try_recv(&mut self) -> Option<RemoteEvent> {
        self.events.try_recv().ok()
    }

    /// pro-xy's setConfig on the remote machine (`configreplace`).
    pub fn replace_config(&self, config: &Value) -> bool {
        self.commands
            .send(Command::Send(emit("configreplace", Some(config))))
            .is_ok()
    }

    /// Asks the remote pro-xy to exit (`kill`).
    pub fn kill(&self) -> bool {
        self.commands
            .send(Command::Send(emit("kill", None)))
            .is_ok()
    }

    pub fn close(&self) {
        let _ = self.commands.send(Command::Close);
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.close();
    }
}

/// `http://server:8000`, `server:8000` or `ws://…` to the WebSocket endpoint.
pub fn websocket_url(input: &str) -> Result<String, String> {
    let s = input.trim().trim_end_matches('/');
    let rest = s
        .strip_prefix("http://")
        .or_else(|| s.strip_prefix("ws://"))
        .unwrap_or(s);
    if s.starts_with("https://") || s.starts_with("wss://") {
        return Err("pro-xy serves plain HTTP only: use http://host:port".into());
    }
    if rest.is_empty() || rest.contains('/') || rest.contains(' ') {
        return Err(format!(
            "\"{input}\" is not an address like http://server:8000"
        ));
    }
    let host_port = if rest
        .rsplit_once(':')
        .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
    {
        rest.to_owned()
    } else {
        format!("{rest}:8000")
    };
    Ok(format!(
        "ws://{host_port}/socket.io/?EIO=4&transport=websocket"
    ))
}

/// A socket.io EVENT packet as an Engine.IO message: `42["name",arg]`.
pub fn emit(name: &str, arg: Option<&Value>) -> String {
    let mut items = vec![Value::from(name)];
    if let Some(a) = arg {
        items.push(a.clone());
    }
    format!("42{}", Value::Array(items))
}

/// A decoded socket.io packet (Engine.IO "4" message), default namespace only.
#[derive(Debug, PartialEq)]
pub enum Packet {
    Connect,
    ConnectError(String),
    Disconnect,
    /// An event; `attachments` binary frames follow it before it is complete.
    Event {
        attachments: usize,
        args: Vec<Value>,
    },
    Other,
}

pub fn parse_packet(text: &str) -> Packet {
    let mut chars = text.chars();
    let Some(kind) = chars.next() else {
        return Packet::Other;
    };
    let rest = chars.as_str();
    match kind {
        '0' => Packet::Connect,
        '1' => Packet::Disconnect,
        '4' => {
            let message = serde_json::from_str::<Value>(rest)
                .ok()
                .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_owned));
            Packet::ConnectError(message.unwrap_or_else(|| rest.to_owned()))
        }
        '2' | '5' => {
            let (attachments, json) = if kind == '5' {
                match rest.split_once('-') {
                    Some((n, j)) => (n.parse().unwrap_or(0), j),
                    None => (0, rest),
                }
            } else {
                (0, rest)
            };
            // An ack id may precede the array: skip digits.
            let json = json.trim_start_matches(|c: char| c.is_ascii_digit());
            match serde_json::from_str::<Value>(json) {
                Ok(Value::Array(args)) => Packet::Event { attachments, args },
                _ => Packet::Other,
            }
        }
        _ => Packet::Other,
    }
}

/// The attachment a `{"_placeholder": true, "num": n}` stands for.
fn placeholder(v: &Value, attachments: &[Bytes]) -> Option<Bytes> {
    if v.get("_placeholder").and_then(Value::as_bool) == Some(true) {
        return attachments.get(v.get("num")?.as_u64()? as usize).cloned();
    }
    None
}

fn header_pairs(v: Option<&Value>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(Value::Object(map)) = v {
        for (k, val) in map {
            match val {
                Value::Array(list) => out.extend(list.iter().map(|x| {
                    (
                        k.clone(),
                        x.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| x.to_string()),
                    )
                })),
                Value::String(s) => out.push((k.clone(), s.clone())),
                Value::Null => {}
                other => out.push((k.clone(), other.to_string())),
            }
        }
    }
    out
}

/// Turns pro-xy-ws-api events into app events; request bodies are collected until they end.
#[derive(Default)]
pub struct Adapter {
    request_bodies: HashMap<u64, Vec<u8>>,
}

impl Adapter {
    pub fn translate(&mut self, args: &[Value], attachments: &[Bytes]) -> Vec<RemoteEvent> {
        let Some(name) = args.first().and_then(Value::as_str) else {
            return vec![];
        };
        let data = args.get(1);
        let id = || data.and_then(|d| d.get("id")).and_then(Value::as_u64);
        let field = |k: &str| data.and_then(|d| d.get(k));
        match name {
            "hello" => vec![RemoteEvent::Hello {
                plugin: field("plugin")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                version: field("version")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                protocol: field("protocol").and_then(Value::as_u64).unwrap_or(0),
            }],
            "config" => data.cloned().map(RemoteEvent::Config).into_iter().collect(),
            "request" => {
                let Some(id) = id() else { return vec![] };
                self.request_bodies.insert(id, Vec::new());
                vec![RemoteEvent::Traffic(Event::Request {
                    id,
                    method: field("method")
                        .and_then(Value::as_str)
                        .unwrap_or("GET")
                        .to_owned(),
                    url: field("url")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    orig_url: field("origUrl").and_then(Value::as_str).map(str::to_owned),
                    headers: header_pairs(field("headers")),
                    body: Bytes::new(),
                })]
            }
            "request-body-chunk" => {
                if let (Some(id), Some(chunk)) = (
                    id(),
                    field("chunk").and_then(|c| placeholder(c, attachments)),
                ) && let Some(body) = self.request_bodies.get_mut(&id)
                {
                    let room = MAX_REQUEST_BODY.saturating_sub(body.len());
                    body.extend_from_slice(&chunk[..chunk.len().min(room)]);
                }
                vec![]
            }
            "request-body-end" => {
                let Some(id) = id() else { return vec![] };
                let body = self.request_bodies.remove(&id).unwrap_or_default();
                if body.is_empty() {
                    return vec![];
                }
                let total = field("bytes")
                    .and_then(Value::as_u64)
                    .unwrap_or(body.len() as u64);
                vec![RemoteEvent::Traffic(Event::RequestBody {
                    id,
                    body: Bytes::from(body),
                    bytes: total,
                })]
            }
            "response" => id()
                .map(|id| {
                    RemoteEvent::Traffic(Event::Response {
                        id,
                        status: field("statusCode")
                            .and_then(Value::as_u64)
                            .and_then(|s| u16::try_from(s).ok())
                            .unwrap_or(0),
                        headers: header_pairs(field("headers")),
                    })
                })
                .into_iter()
                .collect(),
            "response-body-chunk" => match (
                id(),
                field("chunk").and_then(|c| placeholder(c, attachments)),
            ) {
                (Some(id), Some(data)) => vec![RemoteEvent::Traffic(Event::Chunk { id, data })],
                _ => vec![],
            },
            "response-body-end" => id()
                .map(|id| {
                    RemoteEvent::Traffic(Event::End {
                        id,
                        bytes: field("bytes").and_then(Value::as_u64).unwrap_or(0),
                        aborted: field("aborted").and_then(Value::as_bool).unwrap_or(false),
                    })
                })
                .into_iter()
                .collect(),
            _ => vec![],
        }
    }
}

/// Why a connection attempt failed, phrased for people; `true` when retrying makes no sense.
fn explain(e: &tokio_tungstenite::tungstenite::Error, addr: &str) -> String {
    use tokio_tungstenite::tungstenite::Error as E;
    match e {
        E::Http(response) => match response.status().as_u16() {
            403 => format!(
                "{addr} refused the connection. On the proxy's machine, set \"allowRemoteConnect\": true and a \"token\" in the \"pro-xy-ws-api\" section of ~/.pro-xyrc.json, then restart pro-xy."
            ),
            400 => format!(
                "{addr} answered, but not with pro-xy-ws-api 1.x. If it runs pro-xy-ws-api 0.1.x, upgrade it: {UPGRADE_HINT}"
            ),
            404 => format!(
                "{addr} answered, but has no pro-xy-ws-api: add \"pro-xy-ws-api\" to its \"plugins\"."
            ),
            s => format!("{addr} answered with HTTP {s}."),
        },
        E::Io(io) if io.kind() == std::io::ErrorKind::ConnectionRefused => {
            format!("Nothing is listening at {addr}: is pro-xy running there?")
        }
        other => format!("Cannot reach {addr}: {other}"),
    }
}

async fn run(
    ws_url: String,
    token: Option<String>,
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<RemoteEvent>,
    wake: Arc<dyn Fn() + Send + Sync>,
) {
    let send = |e: RemoteEvent| {
        let ok = events.send(e).is_ok();
        wake();
        ok
    };
    let addr = ws_url
        .trim_start_matches("ws://")
        .split('/')
        .next()
        .unwrap_or("")
        .to_owned();
    let mut delay = Duration::from_millis(500);
    loop {
        send(RemoteEvent::Status(Status::Connecting));
        match session(&ws_url, token.as_deref(), &mut commands, &send, &addr).await {
            Ended::Closed => return,
            Ended::Refused(why) => {
                send(RemoteEvent::Status(Status::Refused(why)));
                // Stay until closed: a wrong token won't fix itself.
                while let Some(c) = commands.recv().await {
                    if matches!(c, Command::Close) {
                        return;
                    }
                }
                return;
            }
            Ended::Lost { why, was_connected } => {
                if !send(RemoteEvent::Status(Status::Retrying(why))) {
                    return;
                }
                if was_connected {
                    delay = Duration::from_millis(500);
                }
            }
        }
        // Wait before retrying, unless told to stop.
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            c = commands.recv() => if matches!(c, None | Some(Command::Close)) { return },
        }
        delay = (delay * 2).min(Duration::from_secs(5));
    }
}

enum Ended {
    Closed,
    Refused(String),
    Lost { why: String, was_connected: bool },
}

async fn session(
    ws_url: &str,
    token: Option<&str>,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    send: &impl Fn(RemoteEvent) -> bool,
    addr: &str,
) -> Ended {
    let (mut ws, _) = match tokio::time::timeout(
        Duration::from_secs(10),
        tokio_tungstenite::connect_async(ws_url),
    )
    .await
    {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => {
            return Ended::Lost {
                why: explain(&e, addr),
                was_connected: false,
            };
        }
        Err(_) => {
            return Ended::Lost {
                why: format!("{addr} didn't answer in time."),
                was_connected: false,
            };
        }
    };
    let connect = match token {
        Some(t) if !t.is_empty() => format!("40{}", serde_json::json!({ "token": t })),
        _ => "40".to_owned(),
    };
    let mut connected = false;
    let mut adapter = Adapter::default();
    // A binary event waiting for its attachments.
    let mut partial: Option<(usize, Vec<Value>, Vec<Bytes>)> = None;
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                None | Some(Command::Close) => {
                    let _ = ws.send(Message::text("41")).await;
                    let _ = ws.close(None).await;
                    return Ended::Closed;
                }
                Some(Command::Send(text)) => {
                    if connected && ws.send(Message::text(text)).await.is_err() {
                        return Ended::Lost { why: format!("Lost the connection to {addr}."), was_connected: true };
                    }
                }
            },
            message = ws.next() => {
                let Some(Ok(message)) = message else {
                    return Ended::Lost { why: format!("Lost the connection to {addr}; retrying."), was_connected: connected };
                };
                match message {
                    Message::Text(text) => {
                        let text = text.as_str();
                        match text.as_bytes().first() {
                            Some(b'0') => {
                                if ws.send(Message::text(connect.clone())).await.is_err() {
                                    return Ended::Lost { why: format!("Lost the connection to {addr}."), was_connected: false };
                                }
                            }
                            Some(b'2') => {
                                let _ = ws.send(Message::text("3")).await;
                            }
                            Some(b'1') => return Ended::Lost { why: format!("{addr} closed the connection; retrying."), was_connected: connected },
                            Some(b'4') => match parse_packet(&text[1..]) {
                                Packet::Connect => {
                                    connected = true;
                                    send(RemoteEvent::Status(Status::Connected));
                                }
                                Packet::ConnectError(m) if m.contains("token") => {
                                    return Ended::Refused(format!("{addr} refused the token. Check \"token\" in the \"pro-xy-ws-api\" section of ~/.pro-xyrc.json on that machine."));
                                }
                                Packet::ConnectError(m) => return Ended::Refused(format!("{addr} refused the connection: {m}")),
                                Packet::Disconnect => return Ended::Lost { why: format!("{addr} ended the connection; retrying."), was_connected: connected },
                                Packet::Event { attachments: 0, args } => {
                                    for e in adapter.translate(&args, &[]) {
                                        send(e);
                                    }
                                }
                                Packet::Event { attachments, args } => partial = Some((attachments, args, Vec::new())),
                                Packet::Other => {}
                            },
                            _ => {}
                        }
                    }
                    Message::Binary(data) => {
                        if let Some((needed, args, mut got)) = partial.take() {
                            got.push(data);
                            if got.len() >= needed {
                                for e in adapter.translate(&args, &got) {
                                    send(e);
                                }
                            } else {
                                partial = Some((needed, args, got));
                            }
                        }
                    }
                    Message::Close(_) => return Ended::Lost { why: format!("{addr} closed the connection; retrying."), was_connected: connected },
                    _ => {}
                }
            }
        }
    }
}

/// A request sent through a proxy at `addr` (host:port) over HTTP, in absolute form, as a
/// browser configured to use the proxy sends it. For the composer and Replay when watching
/// a remote proxy. Returns status, headers, the first `limit` bytes, cut?, milliseconds.
pub async fn send_through(
    addr: String,
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Bytes,
    limit: usize,
) -> Result<pro_xy::Sent, String> {
    use http_body_util::{BodyExt, Full};
    let started = std::time::Instant::now();
    let stream = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::net::TcpStream::connect(&addr),
    )
    .await
    .map_err(|_| format!("{addr} didn't answer in time."))?
    .map_err(|e| format!("Cannot reach the proxy at {addr}: {e}"))?;
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .map_err(|e| e.to_string())?;
    tokio::spawn(conn);
    let uri: hyper::Uri = url.parse().map_err(|e| format!("Invalid URL: {e}"))?;
    let mut builder = hyper::Request::builder().method(method.as_str()).uri(&uri);
    let mut has_host = false;
    for (k, v) in &headers {
        has_host |= k.eq_ignore_ascii_case("host");
        if k.eq_ignore_ascii_case("content-length") || k.eq_ignore_ascii_case("transfer-encoding") {
            continue;
        }
        builder = builder.header(k.as_str(), v.as_str());
    }
    if !has_host && let Some(authority) = uri.authority() {
        builder = builder.header("host", authority.as_str());
    }
    let request = builder.body(Full::new(body)).map_err(|e| e.to_string())?;
    let response = sender
        .send_request(request)
        .await
        .map_err(|e| format!("The proxy at {addr} broke off: {e}"))?;
    let (parts, mut body) = response.into_parts();
    let mut data = Vec::new();
    let mut truncated = false;
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|e| e.to_string())?;
        if let Some(chunk) = frame.data_ref() {
            let room = limit.saturating_sub(data.len());
            data.extend_from_slice(&chunk[..chunk.len().min(room)]);
            truncated |= chunk.len() > room;
        }
    }
    Ok(pro_xy::Sent {
        status: parts.status.as_u16(),
        headers: parts
            .headers
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_owned(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect(),
        body: Bytes::from(data),
        truncated,
        millis: started.elapsed().as_millis() as u64,
    })
}

/// host:port of a remote address as the user typed it (`http://server:8000`).
pub fn proxy_addr(input: &str) -> Option<String> {
    websocket_url(input).ok().map(|ws| {
        ws.trim_start_matches("ws://")
            .split('/')
            .next()
            .unwrap_or("")
            .to_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn addresses() {
        assert_eq!(
            websocket_url("http://dev.box:8000").unwrap(),
            "ws://dev.box:8000/socket.io/?EIO=4&transport=websocket"
        );
        assert_eq!(
            websocket_url("dev.box").unwrap(),
            "ws://dev.box:8000/socket.io/?EIO=4&transport=websocket"
        );
        assert!(websocket_url("https://dev.box:8000").is_err());
        assert!(websocket_url("http://dev.box:8000/path").is_err());
    }

    #[test]
    fn packets() {
        assert_eq!(parse_packet("0{\"sid\":\"x\"}"), Packet::Connect);
        assert_eq!(
            parse_packet("4{\"message\":\"missing or wrong token\"}"),
            Packet::ConnectError("missing or wrong token".into())
        );
        assert_eq!(
            parse_packet("2[\"config\",{\"port\":8000}]"),
            Packet::Event {
                attachments: 0,
                args: vec![json!("config"), json!({"port": 8000})]
            }
        );
        assert_eq!(
            parse_packet(
                "51-[\"response-body-chunk\",{\"id\":3,\"chunk\":{\"_placeholder\":true,\"num\":0}}]"
            ),
            Packet::Event {
                attachments: 1,
                args: vec![
                    json!("response-body-chunk"),
                    json!({"id": 3, "chunk": {"_placeholder": true, "num": 0}})
                ]
            }
        );
        assert_eq!(emit("kill", None), "42[\"kill\"]");
        assert_eq!(
            emit("configreplace", Some(&json!({"port": 1}))),
            "42[\"configreplace\",{\"port\":1}]"
        );
    }

    #[test]
    fn translates_traffic_and_collects_request_bodies() {
        let mut a = Adapter::default();
        let req = a.translate(&[json!("request"), json!({"id": 7, "url": "http://x/", "origUrl": "http://y/", "method": "POST", "headers": {"set-cookie": ["a", "b"], "host": "x"}})], &[]);
        assert!(
            matches!(&req[0], RemoteEvent::Traffic(Event::Request { id: 7, orig_url: Some(o), headers, .. }) if o == "http://y/" && headers.len() == 3)
        );
        let chunk = json!({"id": 7, "chunk": {"_placeholder": true, "num": 0}});
        assert!(
            a.translate(
                &[json!("request-body-chunk"), chunk.clone()],
                &[Bytes::from_static(b"{\"a\"")]
            )
            .is_empty()
        );
        assert!(
            a.translate(
                &[json!("request-body-chunk"), chunk],
                &[Bytes::from_static(b":1}")]
            )
            .is_empty()
        );
        let end = a.translate(
            &[json!("request-body-end"), json!({"id": 7, "bytes": 7})],
            &[],
        );
        assert!(
            matches!(&end[0], RemoteEvent::Traffic(Event::RequestBody { id: 7, body, bytes: 7 }) if body.as_ref() == b"{\"a\":1}")
        );
        let res = a.translate(
            &[
                json!("response-body-chunk"),
                json!({"id": 7, "chunk": {"_placeholder": true, "num": 0}}),
            ],
            &[Bytes::from_static(b"ok")],
        );
        assert!(
            matches!(&res[0], RemoteEvent::Traffic(Event::Chunk { id: 7, data }) if data.as_ref() == b"ok")
        );
        let done = a.translate(
            &[
                json!("response-body-end"),
                json!({"id": 7, "bytes": 2, "aborted": true}),
            ],
            &[],
        );
        assert!(matches!(
            &done[0],
            RemoteEvent::Traffic(Event::End {
                id: 7,
                bytes: 2,
                aborted: true
            })
        ));
    }
}

/// Against a real Node pro-xy with pro-xy-ws-api 1.x. Skipped unless PRO_XY_BIN points to
/// pro-xy's script with its plugins next to it (CI: app/proxy-bundle).
#[cfg(test)]
mod real {
    use super::*;
    use std::io::{Read as _, Write as _};

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    /// Waits for an event matching `pick`, up to `secs`.
    fn wait<T>(
        r: &mut Remote,
        secs: u64,
        mut pick: impl FnMut(&RemoteEvent) -> Option<T>,
    ) -> Option<T> {
        let until = std::time::Instant::now() + Duration::from_secs(secs);
        while std::time::Instant::now() < until {
            while let Some(e) = r.try_recv() {
                if let Some(t) = pick(&e) {
                    return Some(t);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    #[test]
    fn watches_and_edits_a_real_node_pro_xy() {
        let Some(bin) = std::env::var_os("PRO_XY_BIN") else {
            eprintln!("PRO_XY_BIN not set; skipping");
            return;
        };
        // The target: answers with the body it got.
        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let tport = target.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in target.incoming().flatten() {
                let mut s = stream;
                let mut buf = vec![0; 8192];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let body = req.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        let home = tempfile::tempdir().unwrap();
        let port = free_port();
        std::fs::write(
            home.path().join(".pro-xyrc.json"),
            serde_json::json!({
                "port": port,
                "plugins": ["pro-xy-url-replace", "pro-xy-ws-api"],
                "pro-xy-url-replace": {"replaces": [{"name": "t", "pattern": "//api\\.test/", "replacement": format!("//127.0.0.1:{tport}/")}]},
                "pro-xy-ws-api": {"token": "s3cret"}
            })
            .to_string(),
        )
        .unwrap();
        let node = std::env::var_os("NODE").unwrap_or_else(|| "node".into());
        let mut proc = std::process::Command::new(node)
            .arg(&bin)
            .env("HOME", home.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        for _ in 0..100 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let url = format!("http://127.0.0.1:{port}");
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});

        // A wrong token is refused, and not retried.
        let mut wrong = Remote::connect(&rt, &url, Some("nope".into()), wake.clone()).unwrap();
        let refused = wait(&mut wrong, 10, |e| match e {
            RemoteEvent::Status(Status::Refused(why)) => Some(why.clone()),
            _ => None,
        });
        assert!(
            refused.as_deref().is_some_and(|w| w.contains("token")),
            "{refused:?}"
        );
        drop(wrong);

        // The right one connects: hello, config, then traffic.
        let mut r = Remote::connect(&rt, &url, Some("s3cret".into()), wake).unwrap();
        assert_eq!(
            wait(&mut r, 10, |e| matches!(
                e,
                RemoteEvent::Status(Status::Connected)
            )
            .then_some(())),
            Some(())
        );
        let protocol = wait(&mut r, 5, |e| match e {
            RemoteEvent::Hello { protocol, .. } => Some(*protocol),
            _ => None,
        });
        assert_eq!(protocol, Some(PROTOCOL));
        let config = wait(&mut r, 5, |e| match e {
            RemoteEvent::Config(c) => Some(c.clone()),
            _ => None,
        })
        .unwrap();
        assert_eq!(config["port"], serde_json::json!(port));

        let mut client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(client, "POST http://api.test/items HTTP/1.1\r\nhost: api.test\r\ncontent-type: application/json\r\ncontent-length: 7\r\nconnection: close\r\n\r\n{{\"a\":1}}").unwrap();
        let mut answer = String::new();
        let _ = client.read_to_string(&mut answer);
        assert!(answer.ends_with("{\"a\":1}"), "{answer}");
        let mut seen = Vec::new();
        wait(&mut r, 10, |e| {
            if let RemoteEvent::Traffic(t) = e {
                seen.push(t.clone());
            }
            seen.iter()
                .any(|t| matches!(t, Event::End { .. }))
                .then_some(())
        })
        .unwrap();
        assert!(seen.iter().any(|t| matches!(t, Event::Request { orig_url: Some(o), method, .. } if o == "http://api.test/items" && method == "POST")), "{seen:?}");
        assert!(
            seen.iter().any(
                |t| matches!(t, Event::RequestBody { body, .. } if body.as_ref() == b"{\"a\":1}")
            ),
            "{seen:?}"
        );
        assert!(
            seen.iter()
                .any(|t| matches!(t, Event::Response { status: 200, .. })),
            "{seen:?}"
        );
        assert!(
            seen.iter()
                .any(|t| matches!(t, Event::Chunk { data, .. } if data.as_ref() == b"{\"a\":1}")),
            "{seen:?}"
        );

        // A config edit is pro-xy's setConfig there, and comes back.
        let mut edited = config.clone();
        edited["logLevel"] = serde_json::json!("TRACE");
        assert!(r.replace_config(&edited));
        let back = wait(&mut r, 10, |e| match e {
            RemoteEvent::Config(c) if c["logLevel"] == "TRACE" => Some(()),
            _ => None,
        });
        assert_eq!(back, Some(()));

        // The composer path: a request sent through that proxy over HTTP.
        let sent = rt
            .block_on(send_through(
                format!("127.0.0.1:{port}"),
                "PUT".into(),
                "http://api.test/x".into(),
                vec![("content-type".into(), "text/plain".into())],
                Bytes::from_static(b"hi"),
                1024,
            ))
            .unwrap();
        assert_eq!((sent.status, sent.body.as_ref()), (200, b"hi".as_ref()));

        // Stop remote proxy: pro-xy exits, the app retries.
        assert!(r.kill());
        let retrying = wait(&mut r, 10, |e| {
            matches!(e, RemoteEvent::Status(Status::Retrying(_))).then_some(())
        });
        assert_eq!(retrying, Some(()));
        let exited = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            proc.try_wait().ok().flatten().is_some()
        });
        if !exited {
            let _ = proc.kill();
        }
        assert!(exited, "pro-xy didn't exit after kill");
    }
}
