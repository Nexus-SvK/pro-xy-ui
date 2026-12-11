//! Proxy::send: a request sent in-process (composer, replay) goes through the plugins and is
//! reported to the window like a browser's.

use std::sync::Arc;

use bytes::Bytes;
use pro_xy::Proxy;
use pro_xy::config::Config;
use pro_xy::events::{Event, Sink};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn sends_through_the_plugins_and_reports_events() {
    // The target: answers with what it received.
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = target.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = target.accept().await.unwrap();
        let mut buf = vec![0; 4096];
        let n = s.read(&mut buf).await.unwrap();
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let first = req.lines().next().unwrap_or("").to_owned();
        let host = req
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("host:"))
            .unwrap_or("")
            .to_owned();
        let body = format!("{first} | {host}");
        let reply = format!(
            "HTTP/1.1 201 Created\r\ncontent-type: text/plain\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        s.write_all(reply.as_bytes()).await.unwrap();
    });

    let home = tempfile::tempdir().unwrap();
    let config = Config::from_value(serde_json::json!({
        "port": 1,
        "plugins": ["pro-xy-url-replace", "pro-xy-ws-api"],
        "pro-xy-url-replace": {"replaces": [{"name": "t", "pattern": "//api\\.test/", "replacement": format!("//127.0.0.1:{port}/")}]}
    }))
    .unwrap();
    let (sink, mut events) = Sink::new(Arc::new(|| {}));
    let proxy = Proxy::new(home.path(), config, false, Some(sink));
    let sent = proxy
        .send(
            "POST",
            "http://api.test/items?x=1",
            &[("content-type".into(), "application/json".into())],
            Bytes::from_static(b"{}"),
            1024,
        )
        .await
        .unwrap();
    assert_eq!(sent.status, 201);
    assert_eq!(
        std::str::from_utf8(&sent.body).unwrap(),
        format!("POST /items?x=1 HTTP/1.1 | host: 127.0.0.1:{port}")
    );
    assert!(!sent.truncated);

    let mut seen = Vec::new();
    while let Ok(e) = events.try_recv() {
        seen.push(e);
    }
    assert!(
        matches!(&seen[0], Event::Request { orig_url: Some(o), url, .. } if o == "http://api.test/items?x=1" && url.ends_with("/items?x=1"))
    );
    assert!(
        seen.iter()
            .any(|e| matches!(e, Event::Response { status: 201, .. }))
    );
    assert!(matches!(
        seen.last(),
        Some(Event::End { aborted: false, .. })
    ));
}

#[tokio::test]
async fn cuts_the_answer_at_the_limit_and_reports_errors_as_502() {
    let home = tempfile::tempdir().unwrap();
    let config = Config::from_value(serde_json::json!({"plugins": []})).unwrap();
    let proxy = Proxy::new(home.path(), config, false, None);
    // Nothing listens on port 1: pro-xy answers 502 with the error.
    let sent = proxy
        .send("GET", "http://127.0.0.1:1/", &[], Bytes::new(), 4)
        .await
        .unwrap();
    assert_eq!(sent.status, 502);
    assert!(sent.truncated, "the error text is longer than 4 bytes");
    assert_eq!(sent.body.len(), 4);
}

#[tokio::test]
async fn a_complete_body_with_a_length_is_not_reported_as_aborted() {
    // Target: HTTP/1.0 style, content-length and close (python's http.server does this).
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tport = target.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = target.accept().await.unwrap();
        let mut buf = vec![0; 4096];
        let _ = s.read(&mut buf).await.unwrap();
        s.write_all(
            b"HTTP/1.0 200 OK\r\ncontent-type: text/plain\r\ncontent-length: 5\r\n\r\nhello",
        )
        .await
        .unwrap();
    });
    let proxy_port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let home = tempfile::tempdir().unwrap();
    let config =
        Config::from_value(serde_json::json!({"port": proxy_port, "plugins": []})).unwrap();
    let (sink, mut events) = Sink::new(Arc::new(|| {}));
    let proxy = Proxy::new(home.path(), config, false, Some(sink));
    let runner = proxy.clone();
    tokio::spawn(async move { runner.run().await });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    let mut client = tokio::net::TcpStream::connect(("127.0.0.1", proxy_port))
        .await
        .unwrap();
    client
        .write_all(
            format!("GET http://127.0.0.1:{tport}/x HTTP/1.1\r\nhost: 127.0.0.1:{tport}\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut got = Vec::new();
    let mut buf = [0u8; 1024];
    while !got.ends_with(b"hello") {
        let n = client.read(&mut buf).await.unwrap();
        assert!(
            n > 0,
            "connection closed early: {}",
            String::from_utf8_lossy(&got)
        );
        got.extend_from_slice(&buf[..n]);
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let mut end = None;
    while let Ok(e) = events.try_recv() {
        if let Event::End { bytes, aborted, .. } = e {
            end = Some((bytes, aborted));
        }
    }
    assert_eq!(end, Some((5, false)));
}
