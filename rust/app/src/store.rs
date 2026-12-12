//! Captured traffic: one `Exchange` per request, built from the proxy's events.
//!
//! Memory rules (as in the Tauri app): at most `max_rows` exchanges (the oldest go first,
//! with everything they hold); at most `body_limit` bytes of each body (the rest is only
//! counted); raw bytes are dropped once a body is decoded to text. Decoding runs on a
//! background thread, so a 1 MB body never stalls the window.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Instant;

use pro_xy::events::Event;

use crate::decode::{DecodeInput, Decoded, decode_body, group_thousands};

pub const DEFAULT_MAX_ROWS: usize = 1000;
/// The path column of a CONNECT row: the tunnel has no path, and what goes through it is
/// encrypted.
pub const TUNNEL_PATH: &str = "(HTTPS tunnel)";
pub const DEFAULT_BODY_LIMIT: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyState {
    Streaming,
    Decoding,
    Done,
}

#[derive(Debug, Clone)]
pub struct Body {
    pub state: BodyState,
    /// Bytes seen (all of them, kept or not).
    pub bytes: u64,
    raw: Vec<u8>,
    /// Only the first `body_limit` bytes were kept.
    pub cut: bool,
    pub aborted: bool,
    /// Decoded text; None while streaming and for binary bodies.
    pub text: Option<Arc<str>>,
    /// The text as sent, when `text` is reformatted for reading (JSON formatted & sorted).
    pub original: Option<Arc<str>>,
    pub flags: Vec<String>,
}

impl Body {
    /// The text as it was sent (not reformatted), for copying as curl, HAR and replay.
    pub fn sent_text(&self) -> Option<&str> {
        self.original.as_deref().or(self.text.as_deref())
    }

    fn new() -> Self {
        Self {
            state: BodyState::Streaming,
            bytes: 0,
            raw: Vec::new(),
            cut: false,
            aborted: false,
            text: None,
            original: None,
            flags: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Request,
    Response,
}

#[derive(Debug, Clone)]
pub struct Exchange {
    /// Position in arrival order; stable for selection while the row exists.
    pub seq: u64,
    pub method: String,
    pub url: String,
    pub orig_url: Option<String>,
    pub host: String,
    pub path: String,
    pub req_headers: Vec<(String, String)>,
    pub status: Option<u16>,
    pub res_headers: Vec<(String, String)>,
    /// Response media type ("application/json").
    pub content_type: String,
    pub req: Body,
    pub res: Body,
    pub started: Instant,
    pub finished: Option<Instant>,
    /// The HAR file this request was imported from; None for captured traffic.
    pub imported: Option<Arc<str>>,
}

pub fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

pub fn media_type(headers: &[(String, String)]) -> String {
    header(headers, "content-type")
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

pub fn charset(headers: &[(String, String)]) -> Option<String> {
    let ct = header(headers, "content-type")?;
    let at = ct.to_ascii_lowercase().find("charset=")?;
    Some(
        ct[at + 8..]
            .trim_matches(|c: char| c == '"' || c == ' ')
            .split([';', ' '])
            .next()?
            .to_owned(),
    )
}

/// Host (with port) and path (with query) of a URL; one that can't be parsed is all path.
pub fn split_url(url: &str) -> (String, String) {
    if let Some(rest) = url.split_once("://").map(|(_, r)| r) {
        let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let path = if path.is_empty() { "/" } else { path };
        return (host.to_owned(), path.to_owned());
    }
    (String::new(), url.to_owned())
}

struct Job {
    generation: u64,
    seq: u64,
    side: Side,
    bytes: Vec<u8>,
    media_type: String,
    charset: Option<String>,
    encoding: Option<String>,
    max_chars: usize,
    partial: bool,
}

pub struct Store {
    rows: VecDeque<Exchange>,
    /// Proxy event id -> seq, for exchanges still receiving events.
    live: HashMap<u64, u64>,
    next_seq: u64,
    generation: u64,
    pub max_rows: usize,
    pub body_limit: usize,
    /// Requests since the last clear, including ones the row limit dropped.
    pub received: u64,
    /// New requests are not captured (pause); ones already on the list still finish.
    paused: bool,
    /// Requests not captured since the pause began.
    pub skipped: u64,
    /// Changes whenever anything visible changes (for caches in the views).
    pub version: u64,
    jobs: mpsc::Sender<Job>,
    results: mpsc::Receiver<(u64, u64, Side, Decoded)>,
}

impl Store {
    /// `wake` asks the window to redraw when a decode finishes.
    pub fn new(max_rows: usize, body_limit: usize, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (jobs, job_rx) = mpsc::channel::<Job>();
        let (result_tx, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("decode".into())
            .spawn(move || {
                for job in job_rx {
                    let decoded = decode_body(&DecodeInput {
                        bytes: &job.bytes,
                        media_type: &job.media_type,
                        charset: job.charset.as_deref(),
                        encoding: job.encoding.as_deref(),
                        max_chars: job.max_chars,
                        partial: job.partial,
                    });
                    if result_tx
                        .send((job.generation, job.seq, job.side, decoded))
                        .is_err()
                    {
                        break;
                    }
                    wake();
                }
            })
            .expect("INFALLIBLE: spawning a thread only fails when the system is out of resources");
        Self {
            rows: VecDeque::new(),
            live: HashMap::new(),
            next_seq: 1,
            generation: 0,
            max_rows,
            body_limit,
            received: 0,
            paused: false,
            skipped: 0,
            version: 0,
            jobs,
            results,
        }
    }

    pub fn rows(&self) -> &VecDeque<Exchange> {
        &self.rows
    }

    /// Rows are in seq order: a binary search finds one.
    pub fn index_of(&self, seq: u64) -> Option<usize> {
        self.rows.binary_search_by_key(&seq, |e| e.seq).ok()
    }

    pub fn get(&self, seq: u64) -> Option<&Exchange> {
        self.index_of(seq).map(|i| &self.rows[i])
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.live.clear();
        self.received = 0;
        self.generation += 1;
        self.version += 1;
    }

    /// Adds a request read from a HAR file `source`, finished as recorded there. Imports
    /// are not counted as received and ignore the pause.
    pub fn import(&mut self, e: crate::export::Imported, source: &Arc<str>) {
        self.version += 1;
        let seq = self.next_seq;
        self.next_seq += 1;
        let (host, path) = if e.method == "CONNECT" {
            (e.url.clone(), TUNNEL_PATH.to_owned())
        } else {
            split_url(&e.url)
        };
        let started = Instant::now();
        let keep = |body: &[u8], limit: usize| body[..body.len().min(limit)].to_vec();
        let mut req = Body::new();
        let req_raw = keep(&e.req_body, self.body_limit);
        req.bytes = e.req_size.max(e.req_body.len() as u64);
        req.cut = (req_raw.len() as u64) < req.bytes && !e.req_body.is_empty();
        let mut res = Body::new();
        let res_raw = e
            .res_body
            .as_deref()
            .map(|b| keep(b, self.body_limit))
            .unwrap_or_default();
        res.bytes = e
            .res_size
            .max(e.res_body.as_ref().map_or(0, |b| b.len() as u64));
        res.cut = e.res_body.as_ref().is_some_and(|b| res_raw.len() < b.len());
        if e.status.is_none() {
            res.flags.push("[no response in the HAR file]".to_owned());
        } else if e.res_body.is_none() && res.bytes > 0 {
            res.flags.push(format!(
                "[the HAR file has no body text for these {} bytes]",
                group_thousands(res.bytes as usize)
            ));
        }
        self.rows.push_back(Exchange {
            seq,
            method: e.method,
            url: e.url,
            orig_url: e.orig_url,
            host,
            path,
            content_type: media_type(&e.res_headers),
            req_headers: e.req_headers,
            status: e.status,
            res_headers: e.res_headers,
            req,
            res,
            started,
            finished: Some(started + std::time::Duration::from_secs_f64(e.time_ms / 1000.0)),
            imported: Some(source.clone()),
        });
        self.trim();
        self.finish_body(seq, Side::Request, req_raw);
        self.finish_body(seq, Side::Response, res_raw);
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Pausing starts a new count of the requests left out.
    pub fn set_paused(&mut self, paused: bool) {
        if paused && !self.paused {
            self.skipped = 0;
        }
        self.paused = paused;
        self.version += 1;
    }

    pub fn set_max_rows(&mut self, max: usize) {
        self.max_rows = max.max(1);
        self.trim();
    }

    fn trim(&mut self) {
        while self.rows.len() > self.max_rows {
            if let Some(gone) = self.rows.pop_front() {
                self.live.retain(|_, seq| *seq != gone.seq);
            }
            self.version += 1;
        }
    }

    fn row_mut(&mut self, id: u64) -> Option<&mut Exchange> {
        let seq = *self.live.get(&id)?;
        let i = self.index_of(seq)?;
        self.rows.get_mut(i)
    }

    /// Applies decode results that finished. Call once per frame.
    pub fn poll(&mut self) {
        while let Ok((generation, seq, side, decoded)) = self.results.try_recv() {
            if generation != self.generation {
                continue;
            }
            let Some(i) = self.index_of(seq) else {
                continue;
            };
            let ex = &mut self.rows[i];
            let body = match side {
                Side::Request => &mut ex.req,
                Side::Response => &mut ex.res,
            };
            body.state = BodyState::Done;
            body.text = decoded.text.map(Arc::from);
            body.original = decoded.original.map(Arc::from);
            body.cut |= decoded.cut;
            let mut flags = decoded.flags;
            flags.append(&mut body.flags);
            body.flags = flags;
            self.version += 1;
        }
    }

    pub fn apply(&mut self, event: Event) {
        self.version += 1;
        match event {
            Event::Request {
                id,
                method,
                url,
                orig_url,
                headers,
                body,
            } => {
                if self.paused {
                    // Its later events find no live row and are dropped too.
                    self.skipped += 1;
                    return;
                }
                let seq = self.next_seq;
                self.next_seq += 1;
                let (host, path) = if method == "CONNECT" {
                    (url.clone(), TUNNEL_PATH.to_owned())
                } else {
                    split_url(&url)
                };
                let mut req = Body::new();
                req.bytes = body.len() as u64;
                let keep = body.len().min(self.body_limit);
                req.cut = body.len() > keep;
                self.rows.push_back(Exchange {
                    seq,
                    method,
                    url,
                    orig_url,
                    host,
                    path,
                    req_headers: headers,
                    status: None,
                    res_headers: Vec::new(),
                    content_type: String::new(),
                    req,
                    res: Body::new(),
                    started: Instant::now(),
                    finished: None,
                    imported: None,
                });
                self.live.insert(id, seq);
                self.received += 1;
                self.trim();
                self.finish_body(seq, Side::Request, body[..keep].to_vec());
            }
            Event::RequestBody { id, body, bytes } => {
                let limit = self.body_limit;
                let Some(&seq) = self.live.get(&id) else {
                    return;
                };
                let Some(i) = self.index_of(seq) else { return };
                let keep = body.len().min(limit);
                let req = &mut self.rows[i].req;
                req.bytes = bytes.max(body.len() as u64);
                req.cut = (keep as u64) < req.bytes;
                req.flags.clear();
                req.text = None;
                req.original = None;
                self.finish_body(seq, Side::Request, body[..keep].to_vec());
            }
            Event::Response {
                id,
                status,
                headers,
            } => {
                if let Some(ex) = self.row_mut(id) {
                    ex.status = Some(status);
                    ex.content_type = media_type(&headers);
                    ex.res_headers = headers;
                }
            }
            Event::Chunk { id, data } => {
                let limit = self.body_limit;
                if let Some(ex) = self.row_mut(id) {
                    ex.res.bytes += data.len() as u64;
                    let room = limit.saturating_sub(ex.res.raw.len());
                    ex.res.raw.extend_from_slice(&data[..data.len().min(room)]);
                    ex.res.cut |= data.len() > room;
                }
            }
            Event::End { id, bytes, aborted } => {
                let Some(seq) = self.live.remove(&id) else {
                    return;
                };
                let Some(i) = self.index_of(seq) else { return };
                let ex = &mut self.rows[i];
                ex.finished = Some(Instant::now());
                ex.res.bytes = bytes.max(ex.res.bytes);
                ex.res.aborted = aborted;
                let raw = std::mem::take(&mut ex.res.raw);
                self.finish_body(seq, Side::Response, raw);
            }
        }
    }

    /// Flags for cut and aborted bodies, then the bytes to the decoder (or done, if empty).
    fn finish_body(&mut self, seq: u64, side: Side, raw: Vec<u8>) {
        let Some(i) = self.index_of(seq) else { return };
        let ex = &mut self.rows[i];
        let headers = match side {
            Side::Request => &ex.req_headers,
            Side::Response => &ex.res_headers,
        };
        let media_type = media_type(headers);
        let charset = charset(headers);
        // A HAR file holds bodies already decoded, whatever content-encoding says.
        let encoding = header(headers, "content-encoding")
            .filter(|_| ex.imported.is_none())
            .map(str::to_owned);
        let body = match side {
            Side::Request => &mut ex.req,
            Side::Response => &mut ex.res,
        };
        if ex.method == "CONNECT" && ex.status == Some(200) {
            body.cut = false; // nothing was kept on purpose: the bytes are encrypted
            body.flags.push(format!(
                "[encrypted HTTPS tunnel: {} {}]",
                group_thousands(body.bytes as usize),
                if side == Side::Request {
                    "bytes sent"
                } else {
                    "bytes received"
                }
            ));
        }
        if body.aborted {
            body.flags.push("[connection aborted]".to_owned());
        }
        if body.cut {
            body.flags.push(format!(
                "[showing the first {} bytes of {}; raise the body limit to keep more]",
                group_thousands(raw.len()),
                group_thousands(body.bytes as usize)
            ));
        }
        if raw.is_empty() {
            body.state = BodyState::Done;
            body.text = Some(Arc::from(""));
            return;
        }
        body.state = BodyState::Decoding;
        let job = Job {
            generation: self.generation,
            seq,
            side,
            partial: body.cut || body.aborted,
            bytes: raw,
            media_type,
            charset,
            encoding,
            max_chars: self.body_limit,
        };
        if self.jobs.send(job).is_err() {
            body.state = BodyState::Done;
            body.flags.push("[could not decode]".to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;

    fn store(max_rows: usize) -> Store {
        Store::new(max_rows, 2048, Arc::new(|| {}))
    }

    fn request(id: u64, url: &str) -> Event {
        Event::Request {
            id,
            method: "GET".into(),
            url: url.into(),
            orig_url: None,
            headers: vec![],
            body: Bytes::new(),
        }
    }

    fn settle(s: &mut Store) {
        for _ in 0..200 {
            s.poll();
            if s.rows()
                .iter()
                .all(|r| r.res.state == BodyState::Done || r.res.state == BodyState::Streaming)
            {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn keeps_the_newest_rows_and_ignores_events_for_dropped_ones() {
        let mut s = store(3);
        for id in 1..=5 {
            s.apply(request(id, &format!("http://a.test/{id}")));
        }
        s.apply(Event::Response {
            id: 1,
            status: 500,
            headers: vec![],
        });
        s.apply(Event::Response {
            id: 5,
            status: 201,
            headers: vec![],
        });
        let paths: Vec<_> = s.rows().iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, ["/3", "/4", "/5"]);
        assert_eq!(s.rows()[2].status, Some(201));
        assert_eq!(s.received, 5);
        s.set_max_rows(2);
        assert_eq!(s.rows().len(), 2);
    }

    #[test]
    fn keeps_only_body_limit_bytes_and_decodes_in_the_background() {
        let mut s = store(10);
        s.apply(request(1, "http://a.test/big"));
        s.apply(Event::Response {
            id: 1,
            status: 200,
            headers: vec![("content-type".into(), "text/plain".into())],
        });
        s.apply(Event::Chunk {
            id: 1,
            data: Bytes::from(vec![b'y'; 5000]),
        });
        s.apply(Event::End {
            id: 1,
            bytes: 5000,
            aborted: false,
        });
        settle(&mut s);
        let res = &s.rows()[0].res;
        assert_eq!(res.state, BodyState::Done);
        assert_eq!(res.text.as_deref().map(str::len), Some(2048));
        assert_eq!(
            res.flags,
            ["[showing the first 2,048 bytes of 5,000; raise the body limit to keep more]"]
        );
    }

    #[test]
    fn a_request_body_can_arrive_after_the_request() {
        let mut s = store(10);
        s.apply(request(1, "http://a.test/form"));
        s.apply(Event::RequestBody {
            id: 1,
            body: Bytes::from(vec![b'z'; 3000]),
            bytes: 9000,
        });
        for _ in 0..200 {
            s.poll();
            if s.rows()[0].req.state == BodyState::Done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let req = &s.rows()[0].req;
        assert_eq!(req.text.as_deref().map(str::len), Some(2048));
        assert_eq!(req.bytes, 9000);
        assert_eq!(
            req.flags,
            ["[showing the first 2,048 bytes of 9,000; raise the body limit to keep more]"]
        );
    }

    #[test]
    fn same_proxy_id_twice_is_two_rows() {
        let mut s = store(10);
        s.apply(request(1, "http://a.test/a"));
        s.apply(Event::End {
            id: 1,
            bytes: 0,
            aborted: false,
        });
        s.apply(request(1, "http://a.test/b"));
        assert_eq!(s.rows().len(), 2);
        assert_ne!(s.rows()[0].seq, s.rows()[1].seq);
    }

    #[test]
    fn clear_drops_late_decode_results() {
        let mut s = store(10);
        s.apply(request(1, "http://a.test/"));
        s.apply(Event::Response {
            id: 1,
            status: 200,
            headers: vec![],
        });
        s.apply(Event::Chunk {
            id: 1,
            data: Bytes::from_static(b"late"),
        });
        s.apply(Event::End {
            id: 1,
            bytes: 4,
            aborted: false,
        });
        s.clear();
        settle(&mut s);
        assert!(s.rows().is_empty());
    }

    #[test]
    fn splits_urls() {
        assert_eq!(
            split_url("http://a.test:81/x?y=1"),
            ("a.test:81".into(), "/x?y=1".into())
        );
        assert_eq!(split_url("http://a.test"), ("a.test".into(), "/".into()));
        assert_eq!(split_url("/rel"), (String::new(), "/rel".into()));
    }

    #[test]
    fn a_tunnel_shows_its_target_and_sizes_but_no_contents() {
        let mut s = store(10);
        s.apply(Event::Request {
            id: 1,
            method: "CONNECT".into(),
            url: "example.com:443".into(),
            orig_url: None,
            headers: vec![],
            body: Bytes::new(),
        });
        s.apply(Event::Response {
            id: 1,
            status: 200,
            headers: vec![],
        });
        s.apply(Event::RequestBody {
            id: 1,
            body: Bytes::new(),
            bytes: 1500,
        });
        s.apply(Event::End {
            id: 1,
            bytes: 2_000_000,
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
        let ex = &s.rows()[0];
        assert_eq!(
            (ex.host.as_str(), ex.path.as_str()),
            ("example.com:443", TUNNEL_PATH)
        );
        assert_eq!((ex.req.bytes, ex.res.bytes), (1500, 2_000_000));
        assert_eq!(ex.req.flags, ["[encrypted HTTPS tunnel: 1,500 bytes sent]"]);
        assert_eq!(
            ex.res.flags,
            ["[encrypted HTTPS tunnel: 2,000,000 bytes received]"]
        );
    }

    #[test]
    fn a_pause_leaves_out_new_requests_but_lets_listed_ones_finish() {
        let mut s = store(10);
        s.apply(request(1, "http://a.test/before"));
        s.set_paused(true);
        s.apply(request(2, "http://a.test/during"));
        s.apply(Event::Response {
            id: 2,
            status: 200,
            headers: vec![],
        });
        // The request listed before the pause still gets its response.
        s.apply(Event::Response {
            id: 1,
            status: 201,
            headers: vec![],
        });
        assert_eq!(s.rows().len(), 1);
        assert_eq!(s.rows()[0].status, Some(201));
        assert_eq!((s.skipped, s.received), (1, 1));
        s.set_paused(false);
        s.apply(request(3, "http://a.test/after"));
        assert_eq!(s.rows().len(), 2);
        // A new pause counts from zero.
        s.set_paused(true);
        assert_eq!(s.skipped, 0);
    }

    #[test]
    fn imports_a_finished_request_without_decoding_it_again() {
        let mut s = store(10);
        s.set_paused(true); // imports ignore the pause
        let entry = crate::export::Imported {
            method: "GET".into(),
            url: "http://a.test/x?y=1".into(),
            orig_url: None,
            req_headers: vec![],
            req_body: vec![],
            req_size: 0,
            status: Some(200),
            // Already decoded in the file, though the header still says gzip.
            res_headers: vec![
                ("content-type".into(), "application/json".into()),
                ("content-encoding".into(), "gzip".into()),
            ],
            res_body: Some(br#"{"b":1,"a":2}"#.to_vec()),
            res_size: 40,
            time_ms: 250.0,
        };
        s.import(entry.clone(), &Arc::from("x.har"));
        s.import(
            crate::export::Imported {
                status: None,
                res_body: None,
                ..entry
            },
            &Arc::from("x.har"),
        );
        for _ in 0..200 {
            s.poll();
            if s.rows().iter().all(|r| r.res.state == BodyState::Done) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let ex = &s.rows()[0];
        assert_eq!((ex.host.as_str(), ex.path.as_str()), ("a.test", "/x?y=1"));
        assert_eq!(
            ex.res.text.as_deref(),
            Some("{\n  \"a\": 2,\n  \"b\": 1\n}")
        );
        assert_eq!(ex.res.bytes, 40);
        assert_eq!(
            ex.finished.unwrap().duration_since(ex.started).as_millis(),
            250
        );
        assert_eq!(ex.imported.as_deref(), Some("x.har"));
        assert_eq!(s.rows()[1].res.flags, ["[no response in the HAR file]"]);
        assert_eq!((s.received, s.skipped), (0, 0));
    }
}
