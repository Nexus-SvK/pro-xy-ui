//! The proxy server: pro-xy's lib/proxy.js with httpxy's forwarding, in Rust.
//!
//! For each request: buffer the body, run the plugins in config order, then either answer
//! (auto-responder) or forward to the request's absolute URL. Errors answer 502 with their
//! message, as pro-xy's `handleError` does. Plugins' response hooks run just before the
//! headers are written, also for 502s.

use std::convert::Infallible;
use std::io;
use std::net::{Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::task::{Context as TaskContext, Poll};

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::{Body, Frame, Incoming};
use hyper::header::{HeaderName, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioIo};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use crate::config::{self, Config, ConfigError};
use crate::events::{Event, Id, Sink};
use crate::headers::{JsHeaders, ResHeaders};
use crate::log::{Level, Logger};
use crate::plugins::{self, Context, Patterns, Step, WS_API};
use crate::tls::CertAuthority;

type BoxError = Box<dyn std::error::Error + Send + Sync>;
pub type ResBody = BoxBody<Bytes, BoxError>;

const CATEGORY: &str = "pro-xy";

/// Hop-by-hop headers hyper manages itself on the way out.
const HOP_BY_HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "transfer-encoding",
    "proxy-connection",
];

struct Shared {
    home: PathBuf,
    log: Logger,
    config: RwLock<Arc<Config>>,
    patterns: Patterns,
    sink: Option<Sink>,
    client: Client<hyper_rustls::HttpsConnector<HttpConnector>, Full<Bytes>>,
    next_id: AtomicU64,
    listen: watch::Sender<Listen>,
    file: std::sync::Mutex<FileWatch>,
    reloads: AtomicU64,
    ca: std::sync::Mutex<Option<Arc<CertAuthority>>>,
    /// The client for decrypted HTTPS, which checks the real server's certificate against
    /// the trusted roots (built on first use: loading the system's roots takes a moment).
    verified_client: std::sync::OnceLock<HttpsClient>,
    /// Extra roots to trust for decrypted HTTPS (tests, or a private CA), added before first use.
    extra_roots: std::sync::Mutex<Vec<rustls::pki_types::CertificateDer<'static>>>,
}

type HttpsClient = Client<hyper_rustls::HttpsConnector<HttpConnector>, Full<Bytes>>;

/// Where a request came from, which decides how the real server's certificate is checked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// A plain proxy request, the composer or replay: pro-xy's `secure: false` (any certificate,
    /// for dev servers with self-signed ones).
    Plain,
    /// A request decrypted from an HTTPS tunnel: the browser trusts pro-xy's CA in place of the
    /// real server, so the real server's certificate must be checked (ADR-021).
    Decrypted,
}

/// The config file as last seen, and what is wrong with it, if anything (ADR-019).
#[derive(Default)]
struct FileWatch {
    /// The file's text when last read or written; None when there was no file.
    text: Option<String>,
    problem: Option<String>,
}

/// How often the config file is read for changes.
const WATCH_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// Where the proxy listens: a port, on this machine only or on every interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Listen {
    port: u16,
    all: bool,
}

impl Listen {
    fn of(config: &Config) -> Self {
        Self {
            port: config.port(),
            all: config.listen_all(),
        }
    }
}

/// The answer to a request sent with [`Proxy::send`].
#[derive(Debug, Clone)]
pub struct Sent {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
    pub truncated: bool,
    pub millis: u64,
}

/// A running (or ready to run) proxy. Cheap to clone; all clones are the same proxy.
#[derive(Clone)]
pub struct Proxy {
    shared: Arc<Shared>,
}

impl Proxy {
    /// `echo_log` also prints log lines (headless mode); `sink` receives traffic events.
    pub fn new(home: &Path, config: Config, echo_log: bool, sink: Option<Sink>) -> Self {
        let log = Logger::new(
            &config::log_path(home),
            Level::parse(config.log_level()),
            echo_log,
        );
        let (listen, _) = watch::channel(Listen::of(&config));
        Self {
            shared: Arc::new(Shared {
                home: home.to_owned(),
                log,
                config: RwLock::new(Arc::new(config)),
                patterns: Patterns::default(),
                sink,
                client: Client::builder(TokioExecutor::new()).build(https_connector()),
                next_id: AtomicU64::new(1),
                listen,
                file: std::sync::Mutex::new(FileWatch {
                    text: std::fs::read_to_string(config::config_path(home)).ok(),
                    problem: None,
                }),
                reloads: AtomicU64::new(0),
                ca: std::sync::Mutex::new(None),
                verified_client: std::sync::OnceLock::new(),
                extra_roots: std::sync::Mutex::new(Vec::new()),
            }),
        }
    }

    /// Also trusts `root` when checking real servers' certificates for decrypted HTTPS. Takes
    /// effect only before the first decrypted request (tests, or a private CA).
    pub fn trust_upstream_root(&self, root: rustls::pki_types::CertificateDer<'static>) {
        self.shared
            .extra_roots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(root);
    }

    fn verified_client(&self) -> HttpsClient {
        self.shared
            .verified_client
            .get_or_init(|| {
                let extra = self
                    .shared
                    .extra_roots
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let (connector, count) = verifying_connector(extra);
                self.shared.log.log(
                    Level::Debug,
                    CATEGORY,
                    &format!("Checking decrypted HTTPS servers against {count} trusted roots"),
                );
                Client::builder(TokioExecutor::new()).build(connector)
            })
            .clone()
    }

    /// Returns the proxy's Root CA, loading or generating it under `home/.pro-xy-ca/` on first use.
    pub fn ensure_ca(&self) -> Result<Arc<CertAuthority>, String> {
        let mut guard = self.shared.ca.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ca) = &*guard {
            return Ok(Arc::clone(ca));
        }
        let ca = Arc::new(CertAuthority::load_or_create(&self.shared.home)?);
        *guard = Some(Arc::clone(&ca));
        Ok(ca)
    }

    /// What decrypting HTTPS for `host` involves, for `pro-xy-native mcp` (ADR-024): this
    /// proxy's CA (whose fingerprint a browser must trust), the certificate it gives browsers
    /// for the host, and whether the real server's certificate checks out (a TLS handshake
    /// only, no request). Doesn't create a CA when decryption is off and there is none.
    pub async fn https_check(&self, host: &str, port: u16) -> Value {
        let config = self.config();
        let ca_path = crate::tls::ca_cert_path(&self.shared.home);
        let mut out = serde_json::json!({
            "host": host,
            "port": port,
            "decryptHttps": config.decrypt_https(),
            "caPath": ca_path.display().to_string(),
        });
        if host.is_empty() {
            out["error"] = "no host given".into();
            return out;
        }
        if config.decrypt_https() || ca_path.is_file() {
            match self.ensure_ca() {
                Ok(ca) => {
                    out["ca"] = crate::tls::describe(ca.ca_cert_der());
                    out["leaf"] = match ca.cert_for(host) {
                        Ok(key) => key
                            .cert
                            .first()
                            .map_or(Value::Null, |c| crate::tls::describe(c)),
                        Err(e) => serde_json::json!({"error": e}),
                    };
                }
                Err(e) => out["ca"] = serde_json::json!({"error": e}),
            }
        } else {
            out["ca"] = Value::Null;
            out["note"] = "No CA yet: it is created when HTTPS decryption is switched on.".into();
        }
        let extra = self
            .shared
            .extra_roots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        out["upstream"] = upstream_check(host, port, extra).await;
        out
    }

    pub fn home(&self) -> &Path {
        &self.shared.home
    }

    pub fn log(&self) -> &Logger {
        &self.shared.log
    }

    pub fn config(&self) -> Arc<Config> {
        self.shared
            .config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// pro-xy's `setConfig`: writes the file (tabs, port first), applies it to new requests,
    /// and moves the server when the port changed.
    pub fn set_config(&self, value: Value) -> Result<(), ConfigError> {
        let path = config::config_path(&self.shared.home);
        let config = Config::from_value(value).map_err(|_| ConfigError::NotObject(path))?;
        config::save(&self.shared.home, &config)?;
        {
            // Our own write: the file watch must not report it as a change from outside.
            let mut file = self.shared.file.lock().unwrap_or_else(|e| e.into_inner());
            file.text = Some(config::to_text(config.value()));
            file.problem = None;
        }
        self.shared.log.log(
            Level::Debug,
            CATEGORY,
            &format!(
                "Config written to {}",
                config::config_path(&self.shared.home).display()
            ),
        );
        self.apply(config);
        Ok(())
    }

    /// Makes `config` the one in use: for new requests, the log level, and the listener.
    fn apply(&self, config: Config) {
        self.shared.log.set_level(Level::parse(config.log_level()));
        let listen = Listen::of(&config);
        *self
            .shared
            .config
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Arc::new(config);
        self.shared.listen.send_if_modified(|l| {
            let changed = *l != listen;
            *l = listen;
            changed
        });
    }

    /// How many times the config was reloaded from the file after an outside change.
    pub fn reloads(&self) -> u64 {
        self.shared.reloads.load(Ordering::Relaxed)
    }

    /// Why the config file's current contents are not in use, if they aren't.
    pub fn file_problem(&self) -> Option<String> {
        self.shared
            .file
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .problem
            .clone()
    }

    fn set_file_problem(&self, problem: Option<String>) {
        let mut file = self.shared.file.lock().unwrap_or_else(|e| e.into_inner());
        if file.problem != problem {
            if let Some(p) = &problem {
                self.shared.log.log(Level::Warn, CATEGORY, p);
            }
            file.problem = problem;
            if let Some(sink) = &self.shared.sink {
                sink.wake();
            }
        }
    }

    /// Reads the config file and, when it changed from outside, applies it if it is valid
    /// (a port change moves the listener, as setConfig does). An invalid or missing file
    /// keeps the config in use and says why (`file_problem`). Node pro-xy read the file only
    /// at start.
    pub fn check_config_file(&self) {
        let path = config::config_path(&self.shared.home);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => Some(t),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => {
                self.set_file_problem(Some(format!(
                    "Config file can't be read, the proxy keeps its current config: {}: {e}",
                    path.display()
                )));
                return;
            }
        };
        {
            let mut file = self.shared.file.lock().unwrap_or_else(|e| e.into_inner());
            if file.text == text {
                return;
            }
            file.text = text.clone();
        }
        let Some(text) = text else {
            self.set_file_problem(Some(format!(
                "Config file was deleted, the proxy keeps its current config (saving a change writes it again): {}",
                path.display()
            )));
            return;
        };
        let parsed = serde_json::from_str::<Value>(&text)
            .map_err(|e| ConfigError::Json(path.clone(), e))
            .and_then(|v| Config::from_value(v).map_err(|_| ConfigError::NotObject(path.clone())));
        match parsed {
            Err(e) => self.set_file_problem(Some(format!(
                "Config file not applied, the proxy keeps its current config until it is fixed: {e}"
            ))),
            Ok(config) => {
                self.set_file_problem(None);
                if config == *self.config() {
                    return;
                }
                self.apply(config);
                self.shared.reloads.fetch_add(1, Ordering::Relaxed);
                self.shared.log.log(
                    Level::Info,
                    CATEGORY,
                    &format!("Config reloaded from {}", path.display()),
                );
                if let Some(sink) = &self.shared.sink {
                    sink.wake();
                }
            }
        }
    }

    async fn watch_config_file(&self) {
        let mut tick = tokio::time::interval(WATCH_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            self.check_config_file();
        }
    }

    /// Logs the start-up lines pro-xy wrote.
    pub fn log_start(&self) {
        let config = self.config();
        let log = &self.shared.log;
        log.log(
            Level::Info,
            CATEGORY,
            &format!("Starting with config {}", config::to_text(config.value())),
        );
        for name in config.plugins() {
            if plugins::KNOWN.contains(&name.as_str()) {
                log.log(
                    Level::Info,
                    CATEGORY,
                    &format!("Initialized plugin \"{name}\""),
                );
            } else {
                log.log(
                    Level::Warn,
                    CATEGORY,
                    &format!("Unknown plugin \"{name}\": only the built-in plugins run; skipped"),
                );
            }
        }
    }

    /// Serves until the process ends, moving when the config's port or `listenAll` changes,
    /// and applies the config file when it changes (ADR-019). Fails when the port can't be
    /// opened (in use, say).
    pub async fn run(&self) -> io::Result<()> {
        tokio::select! {
            result = self.serve() => result,
            () = self.watch_config_file() => Ok(()),
        }
    }

    async fn serve(&self) -> io::Result<()> {
        let mut listen_rx = self.shared.listen.subscribe();
        loop {
            let listen = *listen_rx.borrow_and_update();
            let port = listen.port;
            let listeners = bind(listen, &self.shared.log).await?;
            self.shared.log.log(
                Level::Info,
                CATEGORY,
                &format!(
                    "Proxy server started on port {port} ({})",
                    if listen.all {
                        "open to other machines"
                    } else {
                        "this machine only"
                    }
                ),
            );
            loop {
                tokio::select! {
                    accepted = listeners.accept() => {
                        let Ok((stream, _)) = accepted else { continue };
                        let proxy = self.clone();
                        tokio::spawn(async move {
                            let service = service_fn(move |req| {
                                let proxy = proxy.clone();
                                async move { Ok::<_, Infallible>(proxy.handle(req).await) }
                            });
                            let _ = http1::Builder::new()
                                .preserve_header_case(false)
                                .serve_connection(TokioIo::new(stream), service)
                                .with_upgrades()
                                .await;
                        });
                    }
                    changed = listen_rx.changed() => {
                        if changed.is_err() {
                            return Ok(());
                        }
                        let new = *listen_rx.borrow();
                        let why = if new.port == port {
                            "Restarting: listenAll changed".to_owned()
                        } else {
                            format!("Restarting due to port change from {port} to {}", new.port)
                        };
                        self.shared.log.log(Level::Info, CATEGORY, &why);
                        self.shared.log.log(Level::Info, CATEGORY, "Proxy server stopped.");
                        break;
                    }
                }
            }
        }
    }

    fn emit(&self, event: Event) {
        if let Some(sink) = &self.shared.sink {
            sink.send(event);
        }
    }

    async fn handle(&self, req: hyper::Request<Incoming>) -> hyper::Response<ResBody> {
        if req.method() == hyper::Method::CONNECT {
            return if self.config().decrypt_https() {
                self.decrypt_tunnel(req).await
            } else {
                self.tunnel(req).await
            };
        }
        let url = req.uri().to_string();
        self.handle_with_url(req, &url, Origin::Plain).await
    }

    async fn handle_https(
        &self,
        req: hyper::Request<Incoming>,
        fallback_authority: &str,
    ) -> hyper::Response<ResBody> {
        let url = if req.uri().scheme().is_some() {
            req.uri().to_string()
        } else {
            let host = req
                .headers()
                .get(hyper::header::HOST)
                .and_then(|v| v.to_str().ok())
                .filter(|s| !s.is_empty())
                .unwrap_or(fallback_authority);
            let pq = req.uri().path_and_query().map_or("/", |p| p.as_str());
            format!("https://{host}{pq}")
        };
        self.handle_with_url(req, &url, Origin::Decrypted).await
    }

    async fn handle_with_url(
        &self,
        mut req: hyper::Request<Incoming>,
        url: &str,
        origin: Origin,
    ) -> hyper::Response<ResBody> {
        // A WebSocket (or other upgrade) inside a decrypted tunnel: keep the client's side of
        // the connection, to join it to the server's once the server switches protocols.
        let upgrade = (origin == Origin::Decrypted
            && req.headers().contains_key(hyper::header::UPGRADE))
        .then(|| hyper::upgrade::on(&mut req));
        let (parts, body) = req.into_parts();
        let headers = JsHeaders::from_raw(parts.headers.iter().map(|(k, v)| {
            (
                k.as_str(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        }));
        let body = match body.collect().await {
            Ok(b) => b.to_bytes(),
            Err(e) => {
                let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
                return self.error_response(
                    id,
                    &format!("Reading the request failed: {e}"),
                    &plugins::Response::default(),
                );
            }
        };
        self.process(parts.method.as_str(), url, headers, body, origin, upgrade)
            .await
    }

    /// HTTPS through the proxy: CONNECT opens a TCP tunnel to host:port and passes the bytes
    /// both ways without reading them (they are encrypted). Plugins don't apply: there is no
    /// URL or header inside to change. The window gets one row per tunnel, with the bytes
    /// sent as the request size and the bytes received as the response size. Node pro-xy
    /// had no CONNECT handler and dropped the connection.
    async fn tunnel(&self, mut req: hyper::Request<Incoming>) -> hyper::Response<ResBody> {
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let none = plugins::Response::default();
        let authority = req.uri().authority().cloned();
        self.emit(Event::Request {
            id,
            method: "CONNECT".to_owned(),
            url: authority
                .as_ref()
                .map_or_else(|| req.uri().to_string(), |a| a.as_str().to_owned()),
            orig_url: None,
            headers: req
                .headers()
                .iter()
                .map(|(k, v)| {
                    (
                        k.as_str().to_owned(),
                        String::from_utf8_lossy(v.as_bytes()).into_owned(),
                    )
                })
                .collect(),
            body: Bytes::new(),
        });
        let Some(authority) = authority else {
            let message = format!("Invalid CONNECT target \"{}\"", req.uri());
            return self.error_response(id, &message, &none);
        };
        let host = authority
            .host()
            .trim_start_matches('[')
            .trim_end_matches(']');
        let port = authority.port_u16().unwrap_or(443);
        let upstream = match TcpStream::connect((host, port)).await {
            Ok(s) => s,
            Err(e) => return self.error_response(id, &io_error_text(&e, host, port), &none),
        };
        self.shared
            .log
            .log(Level::Debug, CATEGORY, &format!("Tunnel to {host}:{port}"));
        let on_upgrade = hyper::upgrade::on(&mut req);
        self.emit(Event::Response {
            id,
            status: 200,
            headers: Vec::new(),
        });
        let sink = self.shared.sink.clone();
        tokio::spawn(async move {
            let (up, down, aborted) = match on_upgrade.await {
                Ok(upgraded) => pipe(TokioIo::new(upgraded), upstream).await,
                Err(_) => (0, 0, true),
            };
            if let Some(sink) = sink {
                sink.send(Event::RequestBody {
                    id,
                    body: Bytes::new(),
                    bytes: up,
                });
                sink.send(Event::End {
                    id,
                    bytes: down,
                    aborted,
                });
            }
        });
        let body = Full::new(Bytes::new())
            .map_err(|never| match never {})
            .boxed();
        build_response(200, None, &none.headers, body)
    }

    /// HTTPS through the proxy with decryption: terminates TLS on the upgraded CONNECT stream
    /// using a per-host certificate signed by the proxy's Root CA, then runs every inner
    /// HTTP/1.1 request through `process` so plugins and inspection work on `https://` URLs.
    async fn decrypt_tunnel(&self, mut req: hyper::Request<Incoming>) -> hyper::Response<ResBody> {
        let none = plugins::Response::default();
        let Some(authority) = req.uri().authority().cloned() else {
            let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
            self.emit(Event::Request {
                id,
                method: "CONNECT".to_owned(),
                url: req.uri().to_string(),
                orig_url: None,
                headers: Vec::new(),
                body: Bytes::new(),
            });
            let message = format!("Invalid CONNECT target \"{}\"", req.uri());
            return self.error_response(id, &message, &none);
        };
        let host = authority
            .host()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned();
        let fallback_authority = if authority.port_u16() == Some(443) {
            authority.host().to_owned()
        } else {
            authority.as_str().to_owned()
        };
        let ca = match self.ensure_ca() {
            Ok(ca) => ca,
            Err(e) => {
                let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
                self.emit(Event::Request {
                    id,
                    method: "CONNECT".to_owned(),
                    url: authority.as_str().to_owned(),
                    orig_url: None,
                    headers: Vec::new(),
                    body: Bytes::new(),
                });
                return self.error_response(id, &e, &none);
            }
        };
        self.shared.log.log(
            Level::Debug,
            CATEGORY,
            &format!("Decrypting HTTPS for {}", authority.as_str()),
        );
        let server_cfg = ca.server_config(&host);
        let on_upgrade = hyper::upgrade::on(&mut req);
        let proxy = self.clone();
        let label = authority.as_str().to_owned();
        tokio::spawn(async move {
            let Ok(upgraded) = on_upgrade.await else {
                return;
            };
            let acceptor = tokio_rustls::TlsAcceptor::from(server_cfg);
            let tls_stream = match acceptor.accept(TokioIo::new(upgraded)).await {
                Ok(s) => s,
                Err(e) => {
                    proxy.shared.log.log(
                        Level::Warn,
                        CATEGORY,
                        &format!("HTTPS handshake failed for {label}: {e}"),
                    );
                    return;
                }
            };
            let service = service_fn(move |inner_req: hyper::Request<Incoming>| {
                let proxy = proxy.clone();
                let fallback = fallback_authority.clone();
                async move { Ok::<_, Infallible>(proxy.handle_https(inner_req, &fallback).await) }
            });
            // with_upgrades: WebSockets inside the tunnel switch protocols on this connection.
            let _ = http1::Builder::new()
                .serve_connection(TokioIo::new(tls_stream), service)
                .with_upgrades()
                .await;
        });
        let body = Full::new(Bytes::new())
            .map_err(|never| match never {})
            .boxed();
        build_response(200, None, &none.headers, body)
    }

    /// Sends a request through the proxy without a network hop (composer, replay): the same
    /// plugins, forwarding and events as a request from a browser. Returns the status, the
    /// headers and the first `body_limit` bytes of the body (and whether it was cut).
    pub async fn send(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Bytes,
        body_limit: usize,
    ) -> Result<Sent, String> {
        let headers = JsHeaders::from_raw(headers.iter().map(|(k, v)| (k.as_str(), v.clone())));
        let started = std::time::Instant::now();
        let response = self
            .process(method, url, headers, body, Origin::Plain, None)
            .await;
        let (parts, mut body) = response.into_parts();
        let mut data = Vec::new();
        let mut truncated = false;
        while let Some(frame) = body.frame().await {
            let frame = frame.map_err(|e| e.to_string())?;
            if let Some(chunk) = frame.data_ref() {
                let room = body_limit.saturating_sub(data.len());
                data.extend_from_slice(&chunk[..chunk.len().min(room)]);
                truncated |= chunk.len() > room;
            }
        }
        Ok(Sent {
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

    async fn process(
        &self,
        method: &str,
        url: &str,
        headers: JsHeaders,
        body: Bytes,
        origin: Origin,
        upgrade: Option<hyper::upgrade::OnUpgrade>,
    ) -> hyper::Response<ResBody> {
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let config = self.config();
        let mut preq = plugins::Request {
            method: method.to_owned(),
            url: url.to_owned(),
            headers,
            body,
            orig_url: None,
        };
        let mut pres = plugins::Response::default();
        let ctx = Context {
            config: &config,
            home: &self.shared.home,
            log: &self.shared.log,
            patterns: &self.shared.patterns,
        };

        let mut reported = false;
        let mut answer = None;
        for name in config.plugins() {
            if name == WS_API {
                self.report_request(id, &preq, &mut reported);
                continue;
            }
            match plugins::run(&name, &ctx, &mut preq, &mut pres) {
                Ok(Step::Continue) => {}
                Ok(Step::Wait(d)) => tokio::time::sleep(d).await,
                Ok(Step::Answer(file)) => {
                    answer = Some(file);
                    break;
                }
                Err(message) => {
                    self.report_request(id, &preq, &mut reported);
                    return self.error_response(id, &message, &pres);
                }
            }
        }
        self.report_request(id, &preq, &mut reported);

        match answer {
            Some(file) => self.answer_with_file(id, &file, &pres).await,
            None => self.forward(id, preq, &pres, origin, upgrade).await,
        }
    }

    fn report_request(&self, id: Id, req: &plugins::Request, reported: &mut bool) {
        if *reported || self.shared.sink.is_none() {
            return;
        }
        *reported = true;
        self.emit(Event::Request {
            id,
            method: req.method.clone(),
            url: req.url.clone(),
            orig_url: req.orig_url.clone(),
            headers: req
                .headers
                .lines()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
            body: req.body.clone(),
        });
    }

    async fn answer_with_file(
        &self,
        id: Id,
        file: &Path,
        pres: &plugins::Response,
    ) -> hyper::Response<ResBody> {
        let data = match tokio::fs::read(file).await {
            Ok(d) => Bytes::from(d),
            Err(e) => return self.error_response(id, &format!("{}: {e}", file.display()), pres),
        };
        let mut headers = pres.headers.clone();
        pres.run_hooks(&mut headers);
        let status = pres.status.unwrap_or(200);
        self.respond(id, status, None, headers, data)
    }

    /// A whole response from memory (auto response, 502): events, then the response.
    fn respond(
        &self,
        id: Id,
        status: u16,
        reason: Option<&str>,
        headers: ResHeaders,
        data: Bytes,
    ) -> hyper::Response<ResBody> {
        self.emit(Event::Response {
            id,
            status,
            headers: header_list(&headers),
        });
        self.emit(Event::Chunk {
            id,
            data: data.clone(),
        });
        self.emit(Event::End {
            id,
            bytes: data.len() as u64,
            aborted: false,
        });
        let body = Full::new(data).map_err(|never| match never {}).boxed();
        build_response(
            status,
            reason.or_else(|| node_status_text(status)),
            &headers,
            body,
        )
    }

    /// pro-xy's `handleError`: 502 with the error's message, after the plugins' hooks.
    fn error_response(
        &self,
        id: Id,
        message: &str,
        pres: &plugins::Response,
    ) -> hyper::Response<ResBody> {
        self.shared.log.log(Level::Error, CATEGORY, message);
        let mut headers = pres.headers.clone();
        pres.run_hooks(&mut headers);
        self.respond(id, 502, None, headers, Bytes::from(message.to_owned()))
    }

    async fn forward(
        &self,
        id: Id,
        preq: plugins::Request,
        pres: &plugins::Response,
        origin: Origin,
        upgrade: Option<hyper::upgrade::OnUpgrade>,
    ) -> hyper::Response<ResBody> {
        let target = match url::Url::parse(&preq.url) {
            Ok(u) if matches!(u.scheme(), "http" | "https") => u,
            Ok(u) => {
                return self.error_response(
                    id,
                    &format!(
                        "Protocol \"{}:\" not supported. Expected \"http:\"",
                        u.scheme()
                    ),
                    pres,
                );
            }
            Err(_) => return self.error_response(id, &format!("Invalid URL: {}", preq.url), pres),
        };
        let mut builder = hyper::Request::builder()
            .method(preq.method.as_str())
            .uri(target.as_str());
        for (name, value) in preq.headers.lines() {
            if name.eq_ignore_ascii_case("transfer-encoding") {
                continue; // the body is buffered: sent with a content-length
            }
            let (Ok(n), Ok(v)) = (
                HeaderName::from_bytes(name.as_bytes()),
                HeaderValue::from_str(value),
            ) else {
                return self.error_response(id, &format!("Invalid header \"{name}\""), pres);
            };
            builder = builder.header(n, v);
        }
        let request = match builder.body(Full::new(preq.body.clone())) {
            Ok(r) => r,
            Err(e) => return self.error_response(id, &e.to_string(), pres),
        };
        // A decrypted request goes to the server the browser asked for, which must prove who
        // it is. One that URL replace sent elsewhere goes where the user chose (a dev server,
        // often with a self-signed certificate), as pro-xy's `secure: false` always did.
        let verify = origin == Origin::Decrypted && preq.orig_url.is_none();
        let client = if verify {
            self.verified_client()
        } else {
            self.shared.client.clone()
        };
        let mut response = match client.request(request).await {
            Ok(r) => r,
            Err(e) => {
                let message = untrusted_certificate(&e, &target)
                    .unwrap_or_else(|| node_like_error(&e, &target));
                return self.error_response(id, &message, pres);
            }
        };
        if response.status() == hyper::StatusCode::SWITCHING_PROTOCOLS
            && let Some(client_side) = upgrade
        {
            let server_side = hyper::upgrade::on(&mut response);
            tokio::spawn(async move {
                if let (Ok(c), Ok(s)) = (client_side.await, server_side.await) {
                    let _ =
                        tokio::io::copy_bidirectional(&mut TokioIo::new(c), &mut TokioIo::new(s))
                            .await;
                }
            });
        }

        let (parts, body) = response.into_parts();
        let reason = parts
            .extensions
            .get::<hyper::ext::ReasonPhrase>()
            .and_then(|r| std::str::from_utf8(r.as_bytes()).ok().map(str::to_owned));
        let upstream = JsHeaders::from_raw(parts.headers.iter().map(|(k, v)| {
            (
                k.as_str(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        }));
        let mut headers = pres.headers.clone();
        for (name, value) in upstream.iter() {
            headers.set(name, value.clone());
        }
        pres.run_hooks(&mut headers);
        let status = parts.status.as_u16();
        self.emit(Event::Response {
            id,
            status,
            headers: header_list(&headers),
        });
        let expected = body.size_hint().exact();
        let body = TapBody {
            inner: body,
            id,
            sink: self.shared.sink.clone(),
            bytes: 0,
            expected,
            done: false,
        }
        .boxed();
        build_response(status, reason.as_deref(), &headers, body)
    }
}

/// The 502 text when a decrypted request's server showed a certificate that isn't trusted.
fn untrusted_certificate(
    e: &hyper_util::client::legacy::Error,
    target: &url::Url,
) -> Option<String> {
    let mut source: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(e);
    while let Some(s) = source {
        let text = s.to_string();
        if text.contains("invalid peer certificate") {
            let host = target.host_str().unwrap_or("");
            let why = [
                ("UnknownIssuer", "issued by an authority nobody trusts"),
                ("CaUsedAsEndEntity", "self-signed"),
                ("NotValidForName", "made for a different name"),
                ("Expired", "expired"),
                ("NotValidYet", "not valid yet"),
                ("Revoked", "revoked"),
            ]
            .into_iter()
            .find(|(code, _)| text.contains(code))
            .map_or_else(
                || {
                    text.trim_start_matches("invalid peer certificate: ")
                        .to_owned()
                },
                |(_, words)| words.to_owned(),
            );
            return Some(format!(
                "The server for {host} showed a certificate that isn't trusted ({why}), so pro-xy \
                 didn't connect: with HTTPS decryption, pro-xy checks the real server on the \
                 browser's behalf"
            ));
        }
        source = s.source();
    }
    None
}

/// A TLS handshake with the real server, checked as decrypted requests are.
async fn upstream_check(
    host: &str,
    port: u16,
    extra: Vec<rustls::pki_types::CertificateDer<'static>>,
) -> Value {
    let (tls, _) = verifying_tls(extra);
    let connector = tokio_rustls::TlsConnector::from(Arc::new(tls));
    let Ok(name) = rustls::pki_types::ServerName::try_from(host.to_owned()) else {
        return serde_json::json!({"verified": false, "error": format!("{host:?} is not a host name")});
    };
    let attempt = async {
        let tcp = tokio::net::TcpStream::connect((host, port))
            .await
            .map_err(|e| format!("connect {host}:{port}: {e}"))?;
        connector
            .connect(name, tcp)
            .await
            .map_err(|e| e.to_string())
    };
    match tokio::time::timeout(std::time::Duration::from_secs(8), attempt).await {
        Err(_) => {
            serde_json::json!({"verified": false, "error": format!("no answer from {host}:{port} in 8 s")})
        }
        Ok(Err(e)) => serde_json::json!({"verified": false, "error": e}),
        Ok(Ok(stream)) => {
            let certificate = stream
                .get_ref()
                .1
                .peer_certificates()
                .and_then(|c| c.first())
                .map_or(Value::Null, |c| crate::tls::describe(c));
            serde_json::json!({"verified": true, "certificate": certificate})
        }
    }
}

/// An HTTPS connector that checks certificates against the system's trusted roots and the
/// Mozilla roots bundled in webpki-roots (so a company's own root CA in the system store
/// works too), plus `extra`. Returns it and how many roots it trusts.
fn verifying_connector(
    extra: Vec<rustls::pki_types::CertificateDer<'static>>,
) -> (hyper_rustls::HttpsConnector<HttpConnector>, usize) {
    let (tls, count) = verifying_tls(extra);
    let connector = hyper_rustls::HttpsConnectorBuilder::new()
        .with_tls_config(tls)
        .https_or_http()
        .enable_http1()
        .build();
    (connector, count)
}

/// The TLS client settings that check real servers: bundled roots, the system's, and `extra`.
#[expect(
    deprecated,
    reason = "ring, as in https_connector: aws-lc-rs would need CMake and a C toolchain"
)]
fn verifying_tls(
    extra: Vec<rustls::pki_types::CertificateDer<'static>>,
) -> (rustls::ClientConfig, usize) {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // Unreadable or unparsable system certificates are skipped; the bundled roots remain.
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    for cert in extra {
        let _ = roots.add(cert);
    }
    let count = roots.len();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("INFALLIBLE: ring supports the default protocol versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    (tls, count)
}

fn header_list(headers: &ResHeaders) -> Vec<(String, String)> {
    headers
        .lines()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

fn build_response(
    status: u16,
    reason: Option<&str>,
    headers: &ResHeaders,
    body: ResBody,
) -> hyper::Response<ResBody> {
    let mut response = hyper::Response::new(body);
    *response.status_mut() =
        hyper::StatusCode::from_u16(status).unwrap_or(hyper::StatusCode::BAD_GATEWAY);
    if let Some(phrase) =
        reason.and_then(|r| hyper::ext::ReasonPhrase::try_from(r.as_bytes().to_vec()).ok())
    {
        response.extensions_mut().insert(phrase);
    }
    let map = response.headers_mut();
    let switching = status == 101;
    for (name, value) in headers.lines() {
        // A 101 must say what it switches to (`connection: upgrade`, `upgrade: websocket`).
        if HOP_BY_HOP.contains(&name) && !(switching && name.eq_ignore_ascii_case("connection")) {
            continue;
        }
        if let (Ok(n), Ok(v)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            map.append(n, v);
        }
    }
    response
}

/// Node's wording for the usual network errors, so the 502 text reads as it did.
fn node_like_error(e: &hyper_util::client::legacy::Error, target: &url::Url) -> String {
    let host = target.host_str().unwrap_or("");
    let port = target.port_or_known_default().unwrap_or(80);
    let mut source: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(e);
    while let Some(s) = source {
        if let Some(io) = s.downcast_ref::<io::Error>() {
            return io_error_text(io, host, port);
        }
        if s.to_string().contains("dns error") {
            return format!("getaddrinfo ENOTFOUND {host}");
        }
        source = s.source();
    }
    e.to_string()
}

fn io_error_text(io: &io::Error, host: &str, port: u16) -> String {
    match io.kind() {
        io::ErrorKind::ConnectionRefused => format!("connect ECONNREFUSED {host}:{port}"),
        io::ErrorKind::ConnectionReset => "socket hang up".to_owned(),
        io::ErrorKind::TimedOut => format!("connect ETIMEDOUT {host}:{port}"),
        _ if io.to_string().contains("failed to lookup")
            || io.to_string().contains("Name or service not known") =>
        {
            format!("getaddrinfo ENOTFOUND {host}")
        }
        _ => io.to_string(),
    }
}

/// Passes bytes both ways until both sides are done; returns the bytes sent up, the bytes
/// received, and whether the tunnel broke (a reset or error, rather than both sides closing).
/// One side closing lets the other finish (half-close); an error ends both.
async fn pipe<C>(client: C, upstream: TcpStream) -> (u64, u64, bool)
where
    C: AsyncRead + AsyncWrite + Unpin,
{
    let (up, down) = (AtomicU64::new(0), AtomicU64::new(0));
    let (mut client_read, mut client_write) = tokio::io::split(client);
    let (mut up_read, mut up_write) = upstream.into_split();
    let to_server = copy_counting(&mut client_read, &mut up_write, &up);
    let to_client = copy_counting(&mut up_read, &mut client_write, &down);
    tokio::pin!(to_server, to_client);
    let (mut server_done, mut client_done) = (false, false);
    let mut broke = false;
    while !(server_done && client_done) {
        let ok = tokio::select! {
            ok = &mut to_server, if !server_done => { server_done = true; ok }
            ok = &mut to_client, if !client_done => { client_done = true; ok }
        };
        if !ok {
            broke = true;
            break;
        }
    }
    (
        up.load(Ordering::Relaxed),
        down.load(Ordering::Relaxed),
        broke,
    )
}

/// Copies until end of file (then closes the writing side); false on an error.
async fn copy_counting<R, W>(from: &mut R, to: &mut W, count: &AtomicU64) -> bool
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        match from.read(&mut buf).await {
            Ok(0) => {
                let _ = to.shutdown().await;
                return true;
            }
            Ok(n) => {
                if to.write_all(&buf[..n]).await.is_err() {
                    return false;
                }
                count.fetch_add(n as u64, Ordering::Relaxed);
            }
            Err(_) => return false,
        }
    }
}

/// Node's status texts where they differ from hyper's (Node's res.statusMessage).
fn node_status_text(status: u16) -> Option<&'static str> {
    Some(match status {
        418 => "I'm a Teapot",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        416 => "Range Not Satisfiable",
        422 => "Unprocessable Entity",
        _ => return None,
    })
}

/// The open listening sockets: one, or two for this machine only (IPv4 and IPv6 loopback).
struct Listeners {
    main: TcpListener,
    extra: Option<TcpListener>,
}

impl Listeners {
    async fn accept(&self) -> io::Result<(TcpStream, SocketAddr)> {
        match &self.extra {
            Some(extra) => tokio::select! {
                a = self.main.accept() => a,
                a = extra.accept() => a,
            },
            None => self.main.accept().await,
        }
    }
}

fn in_use(port: u16, e: io::Error) -> io::Error {
    if e.kind() == io::ErrorKind::AddrInUse {
        io::Error::new(
            e.kind(),
            format!("Port {port} is already in use (listen EADDRINUSE)"),
        )
    } else {
        e
    }
}

/// Every interface: `[::]:port` (IPv4 too, like Node's `listen(port)`), else `0.0.0.0:port`.
/// This machine only: `127.0.0.1:port`, and `[::1]:port` where IPv6 is available, because
/// browsers may try `localhost` as ::1 first.
async fn bind(listen: Listen, log: &Logger) -> io::Result<Listeners> {
    let port = listen.port;
    if listen.all {
        let main = match TcpListener::bind(SocketAddr::from(([0u16; 8], port))).await {
            Ok(l) => l,
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => return Err(in_use(port, e)),
            Err(_) => TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port)))
                .await
                .map_err(|e| in_use(port, e))?,
        };
        return Ok(Listeners { main, extra: None });
    }
    let main = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port)))
        .await
        .map_err(|e| in_use(port, e))?;
    let extra = match TcpListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port))).await {
        Ok(l) => Some(l),
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            log.log(
                Level::Warn,
                CATEGORY,
                &format!("[::1]:{port} is in use by another program; listening on 127.0.0.1 only"),
            );
            None
        }
        Err(_) => None, // no IPv6 on this machine
    };
    Ok(Listeners { main, extra })
}

/// The upstream body, passed through while its pieces are reported to the window.
struct TapBody {
    inner: Incoming,
    id: Id,
    sink: Option<Sink>,
    bytes: u64,
    /// The announced length (content-length), when there is one.
    expected: Option<u64>,
    done: bool,
}

impl TapBody {
    fn finish(&mut self, aborted: bool) {
        if !self.done {
            self.done = true;
            if let Some(sink) = &self.sink {
                sink.send(Event::End {
                    id: self.id,
                    bytes: self.bytes,
                    aborted,
                });
            }
        }
    }
}

impl Body for TapBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        match Pin::new(&mut self.inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    self.bytes += data.len() as u64;
                    if let Some(sink) = &self.sink {
                        sink.send(Event::Chunk {
                            id: self.id,
                            data: data.clone(),
                        });
                    }
                }
                // With a known length, hyper may stop polling once it has written it.
                if self.inner.is_end_stream() {
                    self.finish(false);
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(e))) => {
                self.finish(true);
                Poll::Ready(Some(Err(Box::new(e))))
            }
            Poll::Ready(None) => {
                self.finish(false);
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for TapBody {
    fn drop(&mut self) {
        // Dropped before the end: the client went away, unless every announced byte arrived.
        let complete = self.expected.is_some_and(|n| n == self.bytes);
        self.finish(!complete);
    }
}

/// HTTPS targets without certificate checks, as pro-xy's `secure: false`: url-replace
/// commonly points local URLs at dev servers with self-signed certificates.
#[expect(
    deprecated,
    reason = "ring lacks post-quantum key exchange; aws-lc-rs would need CMake and a C toolchain, and these connections skip certificate checks anyway"
)]
fn https_connector() -> hyper_rustls::HttpsConnector<HttpConnector> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("INFALLIBLE: ring supports the default protocol versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyCert(provider)))
        .with_no_client_auth();
    hyper_rustls::HttpsConnectorBuilder::new()
        .with_tls_config(tls)
        .https_or_http()
        .enable_http1()
        .build()
}

#[derive(Debug)]
struct AcceptAnyCert(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AcceptAnyCert {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}
