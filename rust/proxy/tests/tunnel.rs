//! HTTPS through the proxy (CONNECT tunnels) and where the proxy listens.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use pro_xy::Proxy;
use pro_xy::config::Config;
use pro_xy::events::{Event, Sink};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

/// Starts a proxy with `extra` config; returns its port and its events.
async fn start_proxy(
    extra: serde_json::Value,
) -> (u16, Proxy, tokio::sync::mpsc::UnboundedReceiver<Event>) {
    let port = free_port();
    let home = tempfile::tempdir().unwrap().keep();
    let mut value = serde_json::json!({"port": port, "plugins": []});
    value
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let (sink, events) = Sink::new(Arc::new(|| {}));
    let proxy = Proxy::new(&home, Config::from_value(value).unwrap(), false, Some(sink));
    let runner = proxy.clone();
    tokio::spawn(async move { runner.run().await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    (port, proxy, events)
}

async fn start(extra: serde_json::Value) -> (u16, tokio::sync::mpsc::UnboundedReceiver<Event>) {
    let (port, _, events) = start_proxy(extra).await;
    (port, events)
}

async fn read_head(s: &mut TcpStream) -> String {
    let mut got = Vec::new();
    let mut byte = [0u8; 1];
    while !got.ends_with(b"\r\n\r\n") {
        assert_eq!(s.read(&mut byte).await.unwrap(), 1, "closed early");
        got.push(byte[0]);
    }
    String::from_utf8(got).unwrap()
}

fn drain(events: &mut tokio::sync::mpsc::UnboundedReceiver<Event>) -> Vec<Event> {
    let mut seen = Vec::new();
    while let Ok(e) = events.try_recv() {
        seen.push(e);
    }
    seen
}

#[tokio::test]
async fn tunnels_bytes_both_ways_and_reports_their_sizes() {
    // The target: an echo server, standing in for an HTTPS site (the proxy never reads it).
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tport = target.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = target.accept().await.unwrap();
        let mut buf = [0u8; 64];
        let n = s.read(&mut buf).await.unwrap();
        s.write_all(&buf[..n]).await.unwrap();
        s.write_all(b"!").await.unwrap();
    });
    let (port, mut events) = start(serde_json::json!({})).await;

    let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    client
        .write_all(
            format!("CONNECT 127.0.0.1:{tport} HTTP/1.1\r\nhost: 127.0.0.1:{tport}\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let head = read_head(&mut client).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    client.write_all(b"hello").await.unwrap();
    let mut got = [0u8; 6];
    client.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"hello!");
    drop(client);
    tokio::time::sleep(Duration::from_millis(200)).await;

    let seen = drain(&mut events);
    assert!(
        matches!(&seen[0], Event::Request { method, url, .. } if method == "CONNECT" && *url == format!("127.0.0.1:{tport}"))
    );
    assert!(matches!(&seen[1], Event::Response { status: 200, .. }));
    assert!(matches!(&seen[2], Event::RequestBody { bytes: 5, .. }));
    assert!(matches!(&seen[3], Event::End { bytes: 6, .. }));
}

#[tokio::test]
async fn a_tunnel_to_a_closed_port_answers_502() {
    let (port, mut events) = start(serde_json::json!({})).await;
    let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    client
        .write_all(b"CONNECT 127.0.0.1:1 HTTP/1.1\r\nhost: 127.0.0.1:1\r\n\r\n")
        .await
        .unwrap();
    let head = read_head(&mut client).await;
    assert!(head.starts_with("HTTP/1.1 502"), "{head}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let seen = drain(&mut events);
    assert!(matches!(
        seen.last(),
        Some(Event::End { aborted: false, .. })
    ));
    assert!(
        seen.iter()
            .any(|e| matches!(e, Event::Chunk { data, .. } if data.as_ref() == b"connect ECONNREFUSED 127.0.0.1:1"))
    );
}

/// An address of this machine other than loopback, if it has one (CI machines may not).
fn outside_address() -> Option<IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?; // TEST-NET: nothing is sent
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

#[tokio::test]
async fn listens_on_this_machine_only_unless_listen_all() {
    let (port, _events) = start(serde_json::json!({})).await;
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_ok());
    if std::net::TcpListener::bind("[::1]:0").is_ok() {
        assert!(
            TcpStream::connect(("::1", port)).await.is_ok(),
            "no IPv6 loopback"
        );
    }
    let (open_port, _events2) = start(serde_json::json!({"listenAll": true})).await;
    assert!(TcpStream::connect(("127.0.0.1", open_port)).await.is_ok());
    let Some(ip) = outside_address() else {
        eprintln!("no address besides loopback: skipping the outside check");
        return;
    };
    assert!(
        TcpStream::connect(SocketAddr::new(ip, port)).await.is_err(),
        "the proxy answered on {ip}, outside this machine"
    );
    assert!(
        TcpStream::connect(SocketAddr::new(ip, open_port))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn switching_listen_all_while_running_moves_the_listener() {
    let Some(ip) = outside_address() else {
        eprintln!("no address besides loopback: skipping");
        return;
    };
    let (port, proxy, _events) = start_proxy(serde_json::json!({})).await;
    assert!(TcpStream::connect(SocketAddr::new(ip, port)).await.is_err());
    let mut value = proxy.config().value().clone();
    value["listenAll"] = true.into();
    proxy.set_config(value.clone()).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(TcpStream::connect(SocketAddr::new(ip, port)).await.is_ok());
    value.as_object_mut().unwrap().remove("listenAll");
    proxy.set_config(value).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(TcpStream::connect(SocketAddr::new(ip, port)).await.is_err());
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_ok());
}

#[tokio::test]
async fn decrypts_https_and_runs_plugins() {
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tport = target.local_addr().unwrap().port();
    let (seen_tx, seen_rx) = tokio::sync::oneshot::channel::<String>();
    tokio::spawn(async move {
        let (mut s, _) = target.accept().await.unwrap();
        let head = read_head(&mut s).await;
        let _ = seen_tx.send(head);
        s.write_all(b"HTTP/1.1 200 OK\r\nx-decrypted: no\r\ncontent-length: 2\r\n\r\nok")
            .await
            .unwrap();
    });

    let (port, proxy, mut events) = start_proxy(serde_json::json!({
        "decryptHttps": true,
        "plugins": ["pro-xy-url-replace", "pro-xy-header-replace"],
        "pro-xy-url-replace": {
            "replaces": [{
                "pattern": "^https://example\\.test/hello$",
                "replacement": format!("http://127.0.0.1:{tport}/rewritten")
            }]
        },
        "pro-xy-header-replace": {
            "replaces": [{
                "urlPattern": ".*",
                "response": true,
                "header": "x-decrypted",
                "pattern": "no",
                "replacement": "yes"
            }]
        }
    }))
    .await;

    let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    client
        .write_all(b"CONNECT example.test:443 HTTP/1.1\r\nhost: example.test:443\r\n\r\n")
        .await
        .unwrap();
    let connect_head = read_head(&mut client).await;
    assert!(connect_head.starts_with("HTTP/1.1 200"), "{connect_head}");

    let ca = proxy.ensure_ca().unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca.ca_cert_der().clone()).unwrap();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls_cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(tls_cfg));
    let server_name = rustls_pki_types::ServerName::try_from("example.test").unwrap();
    let mut tls = connector.connect(server_name, client).await.unwrap();

    tls.write_all(b"GET /hello HTTP/1.1\r\nhost: example.test\r\nconnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = Vec::new();
    tls.read_to_end(&mut response).await.unwrap();
    let response_text = String::from_utf8(response).unwrap();
    assert!(
        response_text.starts_with("HTTP/1.1 200 OK"),
        "{response_text}"
    );
    assert!(
        response_text
            .to_ascii_lowercase()
            .contains("x-decrypted: yes"),
        "{response_text}"
    );
    assert!(response_text.ends_with("\r\n\r\nok"), "{response_text}");

    let target_head = seen_rx.await.unwrap();
    assert!(
        target_head.starts_with("GET /rewritten HTTP/1.1"),
        "{target_head}"
    );

    tokio::time::sleep(Duration::from_millis(100)).await;
    let seen = drain(&mut events);
    assert!(seen.iter().any(|e| matches!(
        e,
        Event::Request { method, url, orig_url: Some(orig), .. }
            if method == "GET"
                && url == &format!("http://127.0.0.1:{tport}/rewritten")
                && orig == "https://example.test/hello"
    )));
}

/// What the stand-in for a real HTTPS site does with a request.
#[derive(Clone, Copy)]
enum Site {
    /// Answers 200 "site ok".
    Page,
    /// Switches to a WebSocket and echoes what it receives.
    WebSocket,
}

/// An HTTPS server whose certificate is issued by `site_ca` (a CA nobody trusts unless told
/// to), standing in for a real site. Returns its port.
async fn https_site(site_ca: Arc<pro_xy::tls::CertAuthority>, site: Site) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let acceptor = tokio_rustls::TlsAcceptor::from(site_ca.server_config("127.0.0.1"));
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else {
                    return;
                };
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if tls.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                match site {
                    Site::Page => {
                        let _ = tls
                            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 7\r\n\r\nsite ok")
                            .await;
                    }
                    Site::WebSocket => {
                        let _ = tls
                            .write_all(b"HTTP/1.1 101 Switching Protocols\r\nconnection: Upgrade\r\nupgrade: websocket\r\n\r\n")
                            .await;
                        let mut buf = [0u8; 64];
                        while let Ok(n) = tls.read(&mut buf).await {
                            if n == 0 || tls.write_all(&buf[..n]).await.is_err() {
                                return;
                            }
                        }
                    }
                }
            });
        }
    });
    port
}

/// Opens a decrypted tunnel to `127.0.0.1:site_port` through the proxy, trusting the proxy's CA
/// as a browser would after importing it.
async fn decrypted_tunnel(
    port: u16,
    proxy: &Proxy,
    site_port: u16,
) -> tokio_rustls::client::TlsStream<TcpStream> {
    let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    client
        .write_all(
            format!(
                "CONNECT 127.0.0.1:{site_port} HTTP/1.1\r\nhost: 127.0.0.1:{site_port}\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let head = read_head(&mut client).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(proxy.ensure_ca().unwrap().ca_cert_der().clone())
        .unwrap();
    #[expect(deprecated, reason = "ring, as the proxy uses")]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls_pki_types::ServerName::try_from("127.0.0.1").unwrap();
    tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, client)
        .await
        .unwrap()
}

async fn get(tls: &mut tokio_rustls::client::TlsStream<TcpStream>, site_port: u16) -> String {
    tls.write_all(
        format!("GET / HTTP/1.1\r\nhost: 127.0.0.1:{site_port}\r\nconnection: close\r\n\r\n")
            .as_bytes(),
    )
    .await
    .unwrap();
    let mut response = Vec::new();
    let _ = tls.read_to_end(&mut response).await;
    String::from_utf8_lossy(&response).into_owned()
}

fn site_ca() -> Arc<pro_xy::tls::CertAuthority> {
    let dir = tempfile::tempdir().unwrap();
    Arc::new(pro_xy::tls::CertAuthority::load_or_create(dir.path()).unwrap())
}

#[tokio::test]
async fn decrypted_https_refuses_a_server_whose_certificate_is_not_trusted() {
    // Without the proxy, a browser would refuse this site; with decryption it must too.
    let site_port = https_site(site_ca(), Site::Page).await;
    let (port, proxy, _events) = start_proxy(serde_json::json!({"decryptHttps": true})).await;
    let mut tls = decrypted_tunnel(port, &proxy, site_port).await;
    let response = get(&mut tls, site_port).await;
    assert!(response.starts_with("HTTP/1.1 502"), "{response}");
    assert!(
        response.contains("showed a certificate that isn't trusted"),
        "{response}"
    );
    assert!(!response.contains("site ok"), "{response}");
}

#[tokio::test]
async fn decrypted_https_reaches_a_server_with_a_trusted_certificate() {
    // The site's CA trusted, as a public CA is: the request goes through.
    let ca = site_ca();
    let site_port = https_site(ca.clone(), Site::Page).await;
    let (port, proxy, _events) = start_proxy(serde_json::json!({"decryptHttps": true})).await;
    proxy.trust_upstream_root(ca.ca_cert_der().clone());
    let mut tls = decrypted_tunnel(port, &proxy, site_port).await;
    let response = get(&mut tls, site_port).await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.ends_with("site ok"), "{response}");
}

#[tokio::test]
async fn url_replace_may_still_send_decrypted_requests_to_a_dev_server() {
    // URL replace pointing at a server the user chose (often a dev server with a self-signed
    // certificate) keeps pro-xy's `secure: false`.
    let dev_port = https_site(site_ca(), Site::Page).await;
    let (port, proxy, _events) = start_proxy(serde_json::json!({
        "decryptHttps": true,
        "plugins": ["pro-xy-url-replace"],
        "pro-xy-url-replace": {"replaces": [{"pattern": "^https://127\\.0\\.0\\.1:1/", "replacement": format!("https://127.0.0.1:{dev_port}/")}]}
    }))
    .await;
    let mut tls = decrypted_tunnel(port, &proxy, 1).await;
    let response = get(&mut tls, 1).await;
    assert!(response.ends_with("site ok"), "{response}");
}

#[tokio::test]
async fn websockets_work_inside_a_decrypted_tunnel() {
    let ca = site_ca();
    let site_port = https_site(ca.clone(), Site::WebSocket).await;
    let (port, proxy, _events) = start_proxy(serde_json::json!({"decryptHttps": true})).await;
    proxy.trust_upstream_root(ca.ca_cert_der().clone());
    let mut tls = decrypted_tunnel(port, &proxy, site_port).await;
    tls.write_all(
        format!(
            "GET /chat HTTP/1.1\r\nhost: 127.0.0.1:{site_port}\r\nconnection: Upgrade\r\n\
             upgrade: websocket\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             sec-websocket-version: 13\r\n\r\n"
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        assert_eq!(tls.read(&mut byte).await.unwrap(), 1, "closed early");
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
    assert!(head.starts_with("http/1.1 101"), "{head}");
    assert!(head.contains("upgrade: websocket"), "{head}");
    // After the switch, bytes flow both ways.
    tls.write_all(b"hello over the socket").await.unwrap();
    let mut echoed = [0u8; 21];
    tokio::time::timeout(Duration::from_secs(5), tls.read_exact(&mut echoed))
        .await
        .expect("no echo within 5 s: the upgrade didn't connect the two sides")
        .unwrap();
    assert_eq!(&echoed, b"hello over the socket");
}
