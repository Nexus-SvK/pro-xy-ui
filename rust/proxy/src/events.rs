//! Traffic as it happens, for the window: what pro-xy-ws-api sent over the socket in the
//! Node setup, now passed in-process. Body chunks are `Bytes`, shared with the stream to the
//! client, not copied; the window decides how much of each body it keeps.

use std::sync::Arc;

use bytes::Bytes;
use tokio::sync::mpsc;

pub type Id = u64;

#[derive(Debug, Clone)]
pub enum Event {
    /// The request as plugins left it at pro-xy-ws-api's place in the plugin order
    /// (after url-replace in the default order), with its whole body.
    Request {
        id: Id,
        method: String,
        url: String,
        orig_url: Option<String>,
        headers: Vec<(String, String)>,
        body: Bytes,
    },
    /// A request's body, when it arrives after the request (from a remote proxy, which
    /// sends it in pieces). `bytes` is its full size; `body` may hold only the start.
    RequestBody { id: Id, body: Bytes, bytes: u64 },
    /// The response headers as the client receives them.
    Response {
        id: Id,
        status: u16,
        headers: Vec<(String, String)>,
    },
    /// A piece of the response body.
    Chunk { id: Id, data: Bytes },
    /// The response body ended (or the connection broke: `aborted`).
    End { id: Id, bytes: u64, aborted: bool },
}

/// Where events go: a channel, and a callback that wakes the window up.
#[derive(Clone)]
pub struct Sink {
    tx: mpsc::UnboundedSender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Sink {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx, wake }, rx)
    }

    /// Wakes the window without an event (the config changed, say).
    pub fn wake(&self) {
        (self.wake)();
    }

    pub fn send(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            (self.wake)();
        }
    }
}
