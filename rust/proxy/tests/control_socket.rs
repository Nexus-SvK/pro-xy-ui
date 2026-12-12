//! The control socket (ADR-022): status and live events for `pro-xy-native tail`.
#![cfg(unix)]

use std::sync::Arc;
use std::time::Duration;

use pro_xy::Proxy;
use pro_xy::config::Config;
use pro_xy::control_socket::{Hub, event_from_json, serve, socket_path};
use pro_xy::events::{Event, Sink};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpStream, UnixStream};

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A running proxy whose events go to the socket, as `--headless` wires it.
async fn running(home: &std::path::Path, port: u16) -> Proxy {
    let config = Config::from_value(serde_json::json!({"port": port, "plugins": []})).unwrap();
    let (sink, mut events) = Sink::new(Arc::new(|| {}));
    let hub = Hub::default();
    let proxy = Proxy::new(home, config, false, Some(sink));
    let fanout = hub.clone();
    tokio::spawn(async move {
        while let Some(e) = events.recv().await {
            fanout.publish(&e);
        }
    });
    let (runner, socket) = (proxy.clone(), proxy.clone());
    tokio::spawn(async move { runner.run().await });
    tokio::spawn(async move { serve(socket, hub).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    proxy
}

async fn ask(home: &std::path::Path, cmd: &str) -> BufReader<UnixStream> {
    let mut s = UnixStream::connect(socket_path(home)).await.unwrap();
    s.write_all(format!("{{\"cmd\":\"{cmd}\"}}\n").as_bytes())
        .await
        .unwrap();
    BufReader::new(s)
}

#[tokio::test]
async fn reports_status_and_streams_traffic() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let port = free_port();
    let _proxy = running(home.path(), port).await;

    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let path = socket_path(home.path());
    assert_eq!(
        mode(path.parent().unwrap()),
        0o700,
        "only its owner can reach it"
    );
    assert_eq!(mode(&path), 0o600);

    let mut line = String::new();
    ask(home.path(), "status")
        .await
        .read_line(&mut line)
        .await
        .unwrap();
    let status: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(status["port"], port);
    assert_eq!(status["pid"], std::process::id());

    // Follow the events, then send a request through the proxy.
    let mut events = ask(home.path(), "events").await;
    line.clear();
    events.read_line(&mut line).await.unwrap();
    assert!(line.contains("\"type\":\"hello\""), "{line}");
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tport = target.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = target.accept().await.unwrap();
        let mut buf = [0u8; 1024];
        let _ = s.read(&mut buf).await;
        let _ = s
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nhello")
            .await;
    });
    let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    client
        .write_all(
            format!("GET http://127.0.0.1:{tport}/x HTTP/1.1\r\nhost: 127.0.0.1:{tport}\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut got = Vec::new();
    while !got.iter().any(|e| matches!(e, Event::End { .. })) {
        line.clear();
        tokio::time::timeout(Duration::from_secs(5), events.read_line(&mut line))
            .await
            .expect("no event within 5 s")
            .unwrap();
        got.extend(event_from_json(line.trim()));
    }
    assert!(matches!(&got[0], Event::Request { url, .. } if url.ends_with("/x")));
    assert!(
        got.iter()
            .any(|e| matches!(e, Event::Response { status: 200, .. }))
    );
    assert!(
        got.iter()
            .any(|e| matches!(e, Event::Chunk { data, .. } if data.as_ref() == b"hello"))
    );
}

#[tokio::test]
async fn a_live_socket_is_kept_and_a_stale_one_replaced() {
    let home = tempfile::tempdir().unwrap();
    let first = running(home.path(), free_port()).await;
    // A second proxy for the same user can't take the socket over.
    let err = serve(first.clone(), Hub::default()).await.unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::AddrInUse);

    // A socket file left by a process that ended is replaced.
    let other = tempfile::tempdir().unwrap();
    let path = socket_path(other.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap()); // file stays, nobody listens
    assert!(path.exists());
    let _proxy = running(other.path(), free_port()).await;
    let mut line = String::new();
    ask(other.path(), "status")
        .await
        .read_line(&mut line)
        .await
        .unwrap();
    assert!(line.contains("\"port\""), "{line}");
}

/// A target that answers every request with "hello".
async fn hello_target() -> u16 {
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = target.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = target.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf).await;
            let _ = s
                .write_all(
                    b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 5\r\n\r\nhello",
                )
                .await;
        }
    });
    port
}

async fn ask_json(home: &std::path::Path, request: serde_json::Value) -> serde_json::Value {
    let mut s = UnixStream::connect(socket_path(home)).await.unwrap();
    s.write_all(format!("{request}\n").as_bytes())
        .await
        .unwrap();
    let mut line = String::new();
    tokio::time::timeout(
        Duration::from_secs(15),
        BufReader::new(s).read_line(&mut line),
    )
    .await
    .expect("no answer within 15 s")
    .unwrap();
    serde_json::from_str(&line).unwrap()
}

#[tokio::test]
async fn sends_through_the_proxy_and_a_late_reader_gets_the_history() {
    let home = tempfile::tempdir().unwrap();
    let _proxy = running(home.path(), free_port()).await;
    let tport = hello_target().await;
    let sent = ask_json(
        home.path(),
        serde_json::json!({"cmd": "send", "method": "POST", "url": format!("http://127.0.0.1:{tport}/before"),
                           "headers": [["content-type", "text/plain"]], "body": "aGk="}),
    )
    .await;
    assert_eq!(sent["status"], 200, "{sent}");
    assert_eq!(sent["body"], "aGVsbG8=", "hello");

    // Connecting after it, with history: the request comes first, then live events.
    let mut s = UnixStream::connect(socket_path(home.path())).await.unwrap();
    s.write_all(b"{\"cmd\":\"events\",\"history\":true}\n")
        .await
        .unwrap();
    let mut events = BufReader::new(s);
    let mut line = String::new();
    events.read_line(&mut line).await.unwrap();
    let hello: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert!(hello["history"].as_u64().unwrap() >= 4, "{hello}");
    let mut got = Vec::new();
    while !got.iter().any(|e| matches!(e, Event::End { .. })) {
        line.clear();
        tokio::time::timeout(Duration::from_secs(5), events.read_line(&mut line))
            .await
            .expect("history within 5 s")
            .unwrap();
        got.extend(event_from_json(line.trim()));
    }
    assert!(matches!(&got[0], Event::Request { method, url, body, .. }
            if method == "POST" && url.ends_with("/before") && body.as_ref() == b"hi"));
    // Without "history", only what comes next.
    let mut live = ask(home.path(), "events").await;
    line.clear();
    live.read_line(&mut line).await.unwrap();
    assert!(line.contains("\"history\":0"), "{line}");
}

#[tokio::test]
async fn https_check_describes_the_ca_and_the_certificate_browsers_get() {
    let home = tempfile::tempdir().unwrap();
    let proxy = running(home.path(), free_port()).await;
    let closed = free_port();
    // Decryption off and no CA: none is made by asking.
    let off = ask_json(
        home.path(),
        serde_json::json!({"cmd": "httpsCheck", "host": "127.0.0.1", "port": closed}),
    )
    .await;
    assert_eq!(off["decryptHttps"], false);
    assert!(off["ca"].is_null(), "{off}");
    assert!(!pro_xy::tls::ca_cert_path(home.path()).exists());
    assert_eq!(off["upstream"]["verified"], false);
    assert!(
        off["upstream"]["error"]
            .as_str()
            .unwrap()
            .contains("connect"),
        "{off}"
    );

    let mut value = proxy.config().value().clone();
    value["decryptHttps"] = true.into();
    proxy.set_config(value).unwrap();
    let on = ask_json(
        home.path(),
        serde_json::json!({"cmd": "httpsCheck", "host": "shop.example.test", "port": closed}),
    )
    .await;
    let ca = &on["ca"];
    assert_eq!(ca["isCa"], true, "{on}");
    assert_eq!(ca["sha256"].as_str().unwrap().len(), 32 * 3 - 1);
    let leaf = &on["leaf"];
    assert_eq!(leaf["issuer"], ca["subject"], "signed by the CA: {on}");
    assert_eq!(leaf["names"], serde_json::json!(["shop.example.test"]));
    assert_eq!(leaf["isCa"], false);
}
