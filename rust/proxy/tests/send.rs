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

#[tokio::test]
async fn header_replace_finds_a_request_header_whatever_the_case() {
    // KNOWN-BUGS #1, fixed: "X-Env" in the config matches the request's x-env header.
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = target.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = target.accept().await.unwrap();
        let mut buf = vec![0; 4096];
        let n = s.read(&mut buf).await.unwrap();
        let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
        let envs: Vec<&str> = req.lines().filter(|l| l.starts_with("x-env:")).collect();
        let body = envs.join(" | ");
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        s.write_all(reply.as_bytes()).await.unwrap();
    });
    let home = tempfile::tempdir().unwrap();
    let config = Config::from_value(serde_json::json!({
        "port": 1,
        "plugins": ["pro-xy-header-replace"],
        "pro-xy-header-replace": {"replaces": [{"urlPattern": ".*", "request": true, "header": "X-Env", "pattern": "prod", "replacement": "test"}]}
    }))
    .unwrap();
    let proxy = Proxy::new(home.path(), config, false, None);
    let sent = proxy
        .send(
            "GET",
            &format!("http://127.0.0.1:{port}/"),
            &[("X-Env".into(), "prod-1".into())],
            Bytes::new(),
            1024,
        )
        .await
        .unwrap();
    // One header, replaced (not the old value plus a second "X-Env").
    assert_eq!(std::str::from_utf8(&sent.body).unwrap(), "x-env: test-1");
}

#[tokio::test]
async fn header_replace_leaves_a_missing_request_header_alone() {
    // KNOWN-BUGS #2 (header-replace), fixed: `^$` no longer adds a header the request lacks,
    // while a header present with an empty value is still replaced.
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = target.local_addr().unwrap().port();
    tokio::spawn(async move {
        for _ in 0..2 {
            let (mut s, _) = target.accept().await.unwrap();
            let mut buf = vec![0; 4096];
            let n = s.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            let body: String = req
                .lines()
                .filter(|l| l.starts_with("x-none:"))
                .collect::<Vec<_>>()
                .join(" | ");
            let reply = format!(
                "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            s.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    let home = tempfile::tempdir().unwrap();
    let config = Config::from_value(serde_json::json!({
        "port": 1,
        "plugins": ["pro-xy-header-replace"],
        "pro-xy-header-replace": {"replaces": [{"urlPattern": ".*", "request": true, "header": "x-none", "pattern": "^$", "replacement": "added"}]}
    }))
    .unwrap();
    let proxy = Proxy::new(home.path(), config, false, None);
    let url = format!("http://127.0.0.1:{port}/");
    let missing = proxy
        .send("GET", &url, &[], Bytes::new(), 1024)
        .await
        .unwrap();
    assert_eq!(std::str::from_utf8(&missing.body).unwrap(), "");
    let empty = proxy
        .send(
            "GET",
            &url,
            &[("x-none".into(), String::new())],
            Bytes::new(),
            1024,
        )
        .await
        .unwrap();
    assert_eq!(std::str::from_utf8(&empty.body).unwrap(), "x-none: added");
}

#[tokio::test]
async fn cookie_replace_leaves_a_request_without_cookies_alone() {
    // KNOWN-BUGS #2 (cookie-replace), fixed: `^$` no longer adds a cookie header the request
    // lacks, while a cookie header present with an empty value is still replaced.
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = target.local_addr().unwrap().port();
    tokio::spawn(async move {
        for _ in 0..2 {
            let (mut s, _) = target.accept().await.unwrap();
            let mut buf = vec![0; 4096];
            let n = s.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            let body: String = req
                .lines()
                .filter(|l| l.starts_with("cookie:"))
                .collect::<Vec<_>>()
                .join(" | ");
            let reply = format!(
                "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            s.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    let home = tempfile::tempdir().unwrap();
    let config = Config::from_value(serde_json::json!({
        "port": 1,
        "plugins": ["pro-xy-cookie-replace"],
        "pro-xy-cookie-replace": {"replaces": [{"urlPattern": ".*", "pattern": "^$", "replacement": "added=1"}]}
    }))
    .unwrap();
    let proxy = Proxy::new(home.path(), config, false, None);
    let url = format!("http://127.0.0.1:{port}/");
    let missing = proxy
        .send("GET", &url, &[], Bytes::new(), 1024)
        .await
        .unwrap();
    assert_eq!(std::str::from_utf8(&missing.body).unwrap(), "");
    let empty = proxy
        .send(
            "GET",
            &url,
            &[("cookie".into(), String::new())],
            Bytes::new(),
            1024,
        )
        .await
        .unwrap();
    assert_eq!(std::str::from_utf8(&empty.body).unwrap(), "cookie: added=1");
}

#[tokio::test]
async fn a_rule_with_an_invalid_pattern_is_skipped_and_logged_once() {
    // KNOWN-BUGS #3, fixed: the bad rule no longer turns requests into 502s; the rules after
    // it still apply, and the warning is written once, not per request.
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = target.local_addr().unwrap().port();
    tokio::spawn(async move {
        for _ in 0..2 {
            let (mut s, _) = target.accept().await.unwrap();
            let mut buf = vec![0; 4096];
            let n = s.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            let body: String = req
                .lines()
                .filter(|l| l.starts_with("x-env:") || l.starts_with("cookie:"))
                .collect::<Vec<_>>()
                .join(" | ");
            let reply = format!(
                "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            s.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    let home = tempfile::tempdir().unwrap();
    let config = Config::from_value(serde_json::json!({
        "port": 1,
        "plugins": ["pro-xy-header-replace", "pro-xy-cookie-replace", "pro-xy-auto-responder"],
        "pro-xy-header-replace": {"replaces": [
            {"urlPattern": "([", "request": true, "header": "x-env", "pattern": "prod", "replacement": "bad"},
            {"urlPattern": ".*", "request": true, "header": "x-env", "pattern": "(", "replacement": "bad"},
            {"urlPattern": ".*", "request": true, "header": "x-env", "pattern": "prod", "replacement": "test"}
        ]},
        "pro-xy-cookie-replace": {"replaces": [
            {"urlPattern": "([", "pattern": "s=1", "replacement": "s=bad"},
            {"urlPattern": ".*", "pattern": "s=1", "replacement": "s=2"}
        ]},
        "pro-xy-auto-responder": {"responses": [{"urlPattern": "([", "target": "x.json"}]}
    }))
    .unwrap();
    let proxy = Proxy::new(home.path(), config, false, None);
    let url = format!("http://127.0.0.1:{port}/");
    let headers = [
        ("x-env".to_owned(), "prod".to_owned()),
        ("cookie".to_owned(), "s=1".to_owned()),
    ];
    for _ in 0..2 {
        let sent = proxy
            .send("GET", &url, &headers, Bytes::new(), 1024)
            .await
            .unwrap();
        assert_eq!(sent.status, 200);
        assert_eq!(
            std::str::from_utf8(&sent.body).unwrap(),
            "x-env: test | cookie: s=2"
        );
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let log = std::fs::read_to_string(home.path().join("pro-xy-logs").join("pro-xy.log")).unwrap();
    let warnings: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("Ignoring rule with invalid pattern"))
        .collect();
    assert_eq!(warnings.len(), 4, "{log}"); // "([" in each plugin, "(" in header-replace
}

#[tokio::test]
async fn an_auto_response_without_a_target_is_skipped_and_logged_once() {
    // KNOWN-BUGS #4, fixed: no 502; the next rule answers, and the warning is written once.
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".auto-respond");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ok.json"), "{\"ok\":true}").unwrap();
    let config = Config::from_value(serde_json::json!({
        "port": 1,
        "plugins": ["pro-xy-auto-responder"],
        "pro-xy-auto-responder": {"responses": [
            {"urlPattern": "/json"},
            {"urlPattern": "/json", "target": 5},
            {"urlPattern": "/json", "target": "ok.json"}
        ]}
    }))
    .unwrap();
    let proxy = Proxy::new(home.path(), config, false, None);
    for _ in 0..2 {
        let sent = proxy
            .send("GET", "http://api.test/json", &[], Bytes::new(), 1024)
            .await
            .unwrap();
        assert_eq!(sent.status, 200);
        assert_eq!(std::str::from_utf8(&sent.body).unwrap(), "{\"ok\":true}");
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let log = std::fs::read_to_string(home.path().join("pro-xy-logs").join("pro-xy.log")).unwrap();
    let warnings = log
        .lines()
        .filter(|l| l.contains("Ignoring auto response without a \"target\""))
        .count();
    assert_eq!(warnings, 1, "{log}"); // both bad rules share the urlPattern
}

#[tokio::test]
async fn the_rule_checker_describes_what_the_proxy_does() {
    // pro_xy::plugins::check says what happens to odd rules; this holds it to the proxy.
    use pro_xy::plugins::check::problems;
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".auto-respond");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.json"), "a").unwrap();
    for (status, expected, message) in [
        (serde_json::json!("teapot"), 200, Some("200 is sent")),
        (serde_json::json!(42), 502, Some("502 is sent")),
        (serde_json::json!(70000), 200, Some("200 is sent")),
        (serde_json::json!("404"), 404, None),
    ] {
        let value = serde_json::json!({
            "port": 1,
            "plugins": ["pro-xy-auto-responder"],
            "pro-xy-auto-responder": {"responses": [{"urlPattern": "/x", "target": "a.json", "status": status}]}
        });
        let found = problems(&value);
        match message {
            Some(m) => assert!(
                found.len() == 1 && found[0].message.ends_with(m),
                "{found:?}"
            ),
            None => assert_eq!(found, []),
        }
        let proxy = Proxy::new(home.path(), Config::from_value(value).unwrap(), false, None);
        let sent = proxy
            .send("GET", "http://a.test/x", &[], Bytes::new(), 1024)
            .await
            .unwrap();
        assert_eq!(sent.status, expected, "status {status}");
    }
}

/// A target that answers every request with its x-forwarded-* header lines.
async fn forwarded_echo() -> u16 {
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = target.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = target.accept().await.unwrap();
            let mut buf = vec![0; 4096];
            let n = s.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            let lines: Vec<&str> = req
                .lines()
                .filter(|l| l.starts_with("x-forwarded-"))
                .collect();
            let body = lines.join(" | ");
            let reply = format!(
                "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            s.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    port
}

async fn forwarded_seen(forwarded_headers: bool, sent: &[(String, String)]) -> String {
    let port = forwarded_echo().await;
    let home = tempfile::tempdir().unwrap();
    let config = Config::from_value(serde_json::json!({
        "port": 1,
        "plugins": ["pro-xy-url-replace"],
        "pro-xy-url-replace": {
            "forwardedHeaders": forwarded_headers,
            "replaces": [{"pattern": "^http://pro-xy\\.test:8080/", "replacement": format!("http://127.0.0.1:{port}/")}]
        }
    }))
    .unwrap();
    let proxy = Proxy::new(home.path(), config, false, None);
    let got = proxy
        .send(
            "GET",
            "http://pro-xy.test:8080/uroanps/svc/oauth2/authorization/uniqa",
            sent,
            Bytes::new(),
            1024,
        )
        .await
        .unwrap();
    String::from_utf8(got.body.to_vec()).unwrap()
}

#[tokio::test]
async fn forwarded_headers_carry_the_address_before_the_replace() {
    // ADR-023: the backend builds its OAuth2 redirect_uri from the browser's address.
    assert_eq!(
        forwarded_seen(true, &[]).await,
        "x-forwarded-host: pro-xy.test:8080 | x-forwarded-proto: http | x-forwarded-port: 8080"
    );
    // One value each, ours, even when the request came with its own.
    let stale = [("X-Forwarded-Host".to_owned(), "elsewhere".to_owned())];
    assert_eq!(
        forwarded_seen(true, &stale).await,
        "x-forwarded-host: pro-xy.test:8080 | x-forwarded-proto: http | x-forwarded-port: 8080"
    );
    // Off (as in Node): nothing added, what came is passed on.
    assert_eq!(forwarded_seen(false, &[]).await, "");
    assert_eq!(
        forwarded_seen(false, &stale).await,
        "x-forwarded-host: elsewhere"
    );
}
