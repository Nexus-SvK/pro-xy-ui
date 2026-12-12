//! The running proxy's traffic for the MCP tools: a thread follows the control socket (with the
//! proxy's history, ADR-024) into the window's own store, so filters, search and decoding are
//! the window's. It reconnects when the proxy restarts; request ids keep counting up.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde_json::Value;

use crate::store::Store;

/// Requests kept here (the proxy keeps its last 500; these are the ones seen since).
const ROWS: usize = 2000;

pub struct State {
    pub store: Store,
    /// The proxy's hello (status) while connected; None while no proxy answers.
    pub proxy: Option<Value>,
    /// Events the socket dropped because this reader fell behind.
    pub missed: u64,
    /// History events still to come on this connection (the hello says how many).
    history_left: u64,
    /// Connecting was tried at least once (so "no proxy" is an answer, not a guess).
    tried: bool,
}

impl State {
    /// The traffic is as complete as it gets: the history is in, or no proxy answers.
    fn settled(&self) -> bool {
        match self.proxy {
            Some(_) => self.history_left == 0,
            None => self.tried,
        }
    }
}

/// Shared with the feed thread; `changed` is notified on every event.
pub struct Feed {
    pub state: Mutex<State>,
    pub changed: Condvar,
    pub home: PathBuf,
}

impl Feed {
    pub fn start(home: &Path) -> Arc<Self> {
        let feed = Arc::new(Self {
            state: Mutex::new(State {
                store: Store::new(ROWS, pro_xy::control_socket::HISTORY_BODY, Arc::new(|| {})),
                proxy: None,
                missed: 0,
                history_left: 0,
                tried: false,
            }),
            changed: Condvar::new(),
            home: home.to_owned(),
        });
        let follow = feed.clone();
        std::thread::Builder::new()
            .name("mcp-feed".into())
            .spawn(move || follow.run())
            .expect("INFALLIBLE: spawning a thread only fails when the system is out of resources");
        feed
    }

    pub fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.store.poll();
        state
    }

    fn run(&self) {
        loop {
            let stream = connect(&self.home);
            let connected = stream.is_some();
            if let Some(stream) = stream {
                self.follow(stream);
            }
            let mut state = self.lock();
            state.proxy = None;
            state.history_left = 0;
            state.tried = true;
            drop(state);
            self.changed.notify_all();
            if !connected {
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }

    /// Waits (at most 3 s) until the proxy's history has arrived, so a first call sees it and
    /// `wait_for_request` doesn't take it for new requests.
    pub fn settle(&self) {
        let _ = self.wait_for(Duration::from_secs(3), |s| s.settled().then_some(()));
    }

    #[cfg(unix)]
    fn follow(&self, stream: std::os::unix::net::UnixStream) {
        for line in std::io::BufReader::new(stream).lines() {
            let Ok(line) = line else { return };
            let mut state = self.lock();
            if let Some(event) = pro_xy::control_socket::event_from_json(&line) {
                state.store.apply(event);
                state.history_left = state.history_left.saturating_sub(1);
            } else if let Ok(v) = serde_json::from_str::<Value>(&line) {
                match v.get("type").and_then(Value::as_str) {
                    Some("hello") => {
                        // A new connection replays the history: start from it, not on top.
                        state.store.clear();
                        state.history_left = v.get("history").and_then(Value::as_u64).unwrap_or(0);
                        state.proxy = Some(v);
                    }
                    Some("missed") => {
                        state.missed += v.get("events").and_then(Value::as_u64).unwrap_or(0);
                    }
                    _ => {}
                }
            }
            drop(state);
            self.changed.notify_all();
        }
    }

    #[cfg(not(unix))]
    fn follow(&self, _stream: ()) {}

    /// Waits until `done` holds (checked on each event and every 200 ms, while decodes
    /// finish), or `timeout` passes. Returns what `done` returned last.
    pub fn wait_for<T>(
        &self,
        timeout: Duration,
        mut done: impl FnMut(&State) -> Option<T>,
    ) -> Option<T> {
        let until = std::time::Instant::now() + timeout;
        let mut state = self.lock();
        loop {
            if let Some(t) = done(&state) {
                return Some(t);
            }
            let left = until.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return None;
            }
            state = self
                .changed
                .wait_timeout(state, left.min(Duration::from_millis(200)))
                .map(|(s, _)| s)
                .unwrap_or_else(|e| e.into_inner().0);
            state.store.poll();
        }
    }
}

#[cfg(unix)]
fn connect(home: &Path) -> Option<std::os::unix::net::UnixStream> {
    let path = pro_xy::control_socket::socket_path(home);
    let mut stream = std::os::unix::net::UnixStream::connect(path).ok()?;
    stream
        .write_all(b"{\"cmd\":\"events\",\"history\":true}\n")
        .ok()?;
    Some(stream)
}

#[cfg(not(unix))]
fn connect(_home: &Path) -> Option<()> {
    None
}

/// One command to the proxy's control socket and its one-line answer.
#[cfg(unix)]
pub fn ask(home: &Path, request: &Value, timeout: Duration) -> Result<Value, String> {
    let path = pro_xy::control_socket::socket_path(home);
    let mut stream = std::os::unix::net::UnixStream::connect(&path).map_err(|_| {
        format!(
            "No pro-xy is running for this user (nothing answers at {}). Start the window, \
             `pro-xy-native --headless`, or `pro-xy-native service install`.",
            path.display()
        )
    })?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(format!("{request}\n").as_bytes())
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    std::io::BufReader::new(stream)
        .read_line(&mut line)
        .map_err(|e| format!("the proxy didn't answer: {e}"))?;
    let v: Value = serde_json::from_str(&line).map_err(|e| format!("bad answer: {e}"))?;
    match v.get("error").and_then(Value::as_str) {
        Some(e) => Err(e.to_owned()),
        None => Ok(v),
    }
}

#[cfg(not(unix))]
pub fn ask(_home: &Path, _request: &Value, _timeout: Duration) -> Result<Value, String> {
    Err("the control socket needs Linux or another Unix".into())
}
