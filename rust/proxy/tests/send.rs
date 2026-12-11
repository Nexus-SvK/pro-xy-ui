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
