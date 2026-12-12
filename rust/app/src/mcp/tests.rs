//! The MCP tools against a real proxy in a temporary HOME, wired as `--headless` wires it.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use super::feed::Feed;
use super::tools::call;

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A backend that answers like an OAuth token endpoint: a token in JSON and a session cookie.
fn backend() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut buf = [0u8; 8192];
            let _ = s.read(&mut buf);
            let body = r#"{"access_token":"eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJhZGEifQ.c2lnbmF0dXJlLXNpZ25hdHVyZQ","expires_in":300}"#;
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nset-cookie: JSESSIONID=B0755AFCA9B5527F2B7FDCE687CB9137; Path=/svc; HttpOnly\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
        }
    });
    port
}

/// A proxy with its control socket, on its own runtime thread (as `--headless`).
fn proxy(home: &std::path::Path, port: u16, backend: u16) {
    let config = json!({
        "port": port,
        "plugins": ["pro-xy-url-replace"],
        "pro-xy-url-replace": {"replaces": [{"pattern": "^http://app\\.test/svc/", "replacement": format!("http://127.0.0.1:{backend}/svc/")}]}
    });
    std::fs::write(home.join(".pro-xyrc.json"), config.to_string()).unwrap();
    let home = home.to_owned();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let config = pro_xy::config::load(&home, false).unwrap().unwrap();
            let (sink, mut events) = pro_xy::events::Sink::new(Arc::new(|| {}));
            let hub = pro_xy::control_socket::Hub::default();
            let proxy = pro_xy::Proxy::new(&home, config, false, Some(sink));
            let fanout = hub.clone();
            tokio::spawn(async move {
                while let Some(e) = events.recv().await {
                    fanout.publish(&e);
                }
            });
            tokio::spawn(pro_xy::control_socket::serve(proxy.clone(), hub));
            let _ = proxy.run().await;
        });
    });
    std::thread::sleep(Duration::from_millis(400));
}

fn browse(port: u16, path: &str) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        s,
        "GET http://app.test{path} HTTP/1.1\r\nhost: app.test\r\ncookie: JSESSIONID=47C9C8376A322E8596386F8680D9EC0F\r\nconnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    let _ = s.read_to_string(&mut answer);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

fn ok(feed: &Feed, tool: &str, args: serde_json::Value) -> String {
    call(feed, tool, &args).unwrap_or_else(|e| panic!("{tool}: {e}"))
}

#[test]
fn looks_at_traffic_changes_rules_and_sends_requests() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let (port, backend) = (free_port(), backend());
    proxy(h, port, backend);
    // Traffic from before the MCP server started comes from the proxy's history.
    browse(port, "/svc/token");
    let feed = Feed::start(h);
    let mut listed = None;
    for _ in 0..50 {
        let text = ok(&feed, "list_requests", json!({}));
        if text.contains("GET 200") {
            listed = Some(text);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let listed = listed.expect("the earlier request within 5 s");
    assert!(
        listed.contains("#1  GET 200  http://127.0.0.1:"),
        "{listed}"
    );
    assert!(
        listed.contains("Replaced: http://app.test/svc/token"),
        "{listed}"
    );

    let shown = ok(&feed, "get_request", json!({"id": 1}));
    assert!(
        shown.contains("URL replace changed http://app.test/svc/token"),
        "{shown}"
    );
    assert!(
        shown.contains("cookie: JSESSIONID=‹hidden: 32 chars …EC0F›"),
        "{shown}"
    );
    assert!(
        shown.contains("set-cookie: JSESSIONID=‹hidden: 32 chars …9137›; Path=/svc; HttpOnly"),
        "{shown}"
    );
    assert!(!shown.contains("eyJhbGci"), "the token is masked: {shown}");
    assert!(shown.contains("\"expires_in\": 300"), "{shown}");
    let revealed = ok(&feed, "get_request", json!({"id": 1, "reveal": true}));
    assert!(revealed.contains("47C9C8376A322E8596386F8680D9EC0F") && revealed.contains("eyJhbGci"));

    // Waiting catches only what comes next, with the filters.
    let waiter = {
        let feed = feed.clone();
        std::thread::spawn(move || {
            call(
                &feed,
                "wait_for_request",
                &json!({"url": "/svc/second", "timeout_secs": 10}),
            )
        })
    };
    std::thread::sleep(Duration::from_millis(300));
    browse(port, "/svc/other");
    browse(port, "/svc/second");
    let caught = waiter.join().unwrap().unwrap();
    assert!(
        caught.contains("/svc/second") && caught.contains("RESPONSE 200"),
        "{caught}"
    );
    let none = ok(
        &feed,
        "wait_for_request",
        json!({"url": "nothing", "timeout_secs": 1}),
    );
    assert!(
        none.starts_with("No matching request finished within 1 s"),
        "{none}"
    );

    // Rules and options edit the config file; the proxy applies them.
    let added = ok(
        &feed,
        "rules_add",
        json!({"kind": "delay", "options": {"url-pattern": "/slow", "delay": 10}}),
    );
    assert!(added.contains("Added delay rule 1"), "{added}");
    let refused = call(
        &feed,
        "rules_add",
        &json!({"kind": "url-replace", "options": {"pattern": "(["}}),
    )
    .unwrap_err();
    assert!(refused.contains("not added"), "{refused}");
    ok(
        &feed,
        "set_option",
        json!({"name": "forwardedHeaders", "value": true}),
    );
    let rules = ok(&feed, "rules_list", json!({}));
    assert!(rules.contains("sends X-Forwarded-Host"), "{rules}");
    assert!(rules.contains("/slow"), "{rules}");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(h.join(".pro-xyrc.json")).unwrap()).unwrap();
    assert_eq!(saved["pro-xy-url-replace"]["forwardedHeaders"], true);
    assert!(
        call(
            &feed,
            "set_option",
            &json!({"name": "logLevel", "value": "loud"})
        )
        .is_err()
    );

    // Sending and replaying go through the proxy's rules.
    let sent = ok(
        &feed,
        "send_request",
        json!({"url": "http://app.test/svc/composed", "headers": {"accept": "application/json"}}),
    );
    assert!(sent.contains("-> 200"), "{sent}");
    assert!(
        !sent.contains("eyJhbGci") && sent.contains("access_token"),
        "{sent}"
    );
    let replayed = ok(
        &feed,
        "replay",
        json!({"id": 1, "set_headers": {"x-try": "1"}}),
    );
    assert!(
        replayed.contains("GET http://app.test/svc/token -> 200"),
        "{replayed}"
    );

    // A case file, masked.
    let case = h.join("cases/one.har");
    let saved = ok(
        &feed,
        "save_case",
        json!({"ids": [1], "path": case.display().to_string()}),
    );
    assert!(saved.starts_with("Saved 1 requests"), "{saved}");
    let har = std::fs::read_to_string(&case).unwrap();
    assert!(!har.contains("47C9C8376A322E8596386F8680D9EC0F") && !har.contains("eyJhbGci"));
    assert!(crate::export::parse_har(&har).is_ok());

    let status = ok(&feed, "status", json!({}));
    assert!(
        status.contains("is running") && status.contains(&format!("port {port}")),
        "{status}"
    );
    assert!(status.contains("CA: none yet"), "{status}");
    let check = ok(
        &feed,
        "https_check",
        json!({"host": "127.0.0.1", "port": free_port()}),
    );
    assert!(
        check.contains("HTTPS decryption: off") && check.contains("NOT verified"),
        "{check}"
    );
    let logs = ok(&feed, "logs", json!({"search": "started on port"}));
    assert!(logs.contains(&format!("started on port {port}")), "{logs}");
}
