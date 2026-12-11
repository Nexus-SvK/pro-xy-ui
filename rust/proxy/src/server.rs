//! The proxy server: pro-xy's lib/proxy.js with httpxy's forwarding, in Rust.
//!
//! For each request: buffer the body, run the plugins in config order, then either answer
//! (auto-responder) or forward to the request's absolute URL. Errors answer 502 with their
//! message, as pro-xy's `handleError` does. Plugins' response hooks run just before the
//! headers are written, also for 502s.

use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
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
use tokio::net::TcpListener;
use tokio::sync::watch;

use crate::config::{self, Config, ConfigError};
use crate::events::{Event, Id, Sink};
use crate::headers::{JsHeaders, ResHeaders};
use crate::log::{Level, Logger};
use crate::plugins::{self, Context, Patterns, Step, WS_API};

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
    port: watch::Sender<u16>,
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
        let (port, _) = watch::channel(config.port());
        Self {
            shared: Arc::new(Shared {
                home: home.to_owned(),
                log,
                config: RwLock::new(Arc::new(config)),
                patterns: Patterns::default(),
                sink,
                client: Client::builder(TokioExecutor::new()).build(https_connector()),
                next_id: AtomicU64::new(1),
                port,
            }),
        }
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
        self.shared.log.set_level(Level::parse(config.log_level()));
        self.shared.log.log(
            Level::Debug,
            CATEGORY,
            &format!(
                "Config written to {}",
                config::config_path(&self.shared.home).display()
            ),
        );
        let port = config.port();
        *self
            .shared
            .config
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Arc::new(config);
        self.shared.port.send_if_modified(|p| {
            let changed = *p != port;
            *p = port;
            changed
        });
        Ok(())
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

    /// Serves until the process ends, moving to a new port when the config's port changes.
    /// Fails when the port can't be opened (in use, say).
    pub async fn run(&self) -> io::Result<()> {
        let mut port_rx = self.shared.port.subscribe();
        loop {
            let port = *port_rx.borrow_and_update();
            let listener = bind(port).await?;
            self.shared.log.log(
                Level::Info,
                CATEGORY,
                &format!("Proxy server started on port {port}"),
            );
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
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
                                .await;
                        });
                    }
                    changed = port_rx.changed() => {
                        if changed.is_err() {
                            return Ok(());
                        }
                        let new_port = *port_rx.borrow();
                        self.shared.log.log(Level::Info, CATEGORY, &format!("Restarting due to port change from {port} to {new_port}"));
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
        self.process(parts.method.as_str(), &parts.uri.to_string(), headers, body)
            .await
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
        let response = self.process(method, url, headers, body).await;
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
            None => self.forward(id, preq, &pres).await,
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
        let response = match self.shared.client.request(request).await {
            Ok(r) => r,
            Err(e) => return self.error_response(id, &node_like_error(&e, &target), pres),
        };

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
    for (name, value) in headers.lines() {
        if HOP_BY_HOP.contains(&name) {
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
            return match io.kind() {
                io::ErrorKind::ConnectionRefused => format!("connect ECONNREFUSED {host}:{port}"),
                io::ErrorKind::ConnectionReset => "socket hang up".to_owned(),
                io::ErrorKind::TimedOut => format!("connect ETIMEDOUT {host}:{port}"),
                _ if io.to_string().contains("failed to lookup")
                    || io.to_string().contains("Name or service not known") =>
                {
                    format!("getaddrinfo ENOTFOUND {host}")
                }
                _ => io.to_string(),
            };
        }
        if s.to_string().contains("dns error") {
            return format!("getaddrinfo ENOTFOUND {host}");
        }
        source = s.source();
    }
    e.to_string()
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

/// Binds `[::]:port` (IPv4 too, like Node's `listen(port)`), else `0.0.0.0:port`.
async fn bind(port: u16) -> io::Result<TcpListener> {
    match TcpListener::bind(SocketAddr::from(([0u16; 8], port))).await {
        Ok(l) => Ok(l),
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => Err(io::Error::new(
            e.kind(),
            format!("Port {port} is already in use (listen EADDRINUSE)"),
        )),
        Err(_) => TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port))).await,
    }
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
