//! Starts a real pro-xy. Skipped unless PRO_XY_BIN points to a pro-xy executable whose
//! plugins are installed next to it, for example:
//!   PRO_XY_BIN=/tmp/pro-xy-env/node_modules/.bin/pro-xy cargo test -p proxyui-core --test real_proxy

use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use proxyui_core::{config, proxy};

#[test]
fn starts_a_real_pro_xy_with_the_socket_plugin() {
    let Some(bin) = std::env::var_os("PRO_XY_BIN").map(PathBuf::from) else {
        eprintln!("PRO_XY_BIN not set; skipping");
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    // Older plugins (pro-xy-url-replace before 1.0) print deprecation warnings on stderr:
    // startup must still count as a success.
    std::fs::write(
        config::config_path(home.path()),
        format!(r#"{{"port": {port}, "plugins": ["pro-xy-url-replace", "pro-xy-ws-api"]}}"#),
    )
    .unwrap();

    let found = proxy::find(Some(&bin), None, None).unwrap();
    let node = proxy::find_node(std::env::var_os("PATH"), None).ok();
    // start() runs pro-xy with HOME set to the temporary folder.
    let started = proxy::start(
        &found,
        node.as_deref(),
        home.path(),
        port,
        Duration::from_secs(15),
    )
    .unwrap();

    assert!(proxy::is_listening(port));
    assert!(matches!(
        proxy::start(
            &found,
            node.as_deref(),
            home.path(),
            port,
            Duration::from_secs(1)
        ),
        Err(proxy::ProxyError::AlreadyRunning { .. })
    ));
    // log4js writes the file in the background: give the line a moment to land.
    let log = config::log_path(home.path());
    let mut lines = Vec::new();
    for _ in 0..50 {
        lines = proxyui_core::logs::tail(&log, 50)
            .unwrap()
            .unwrap_or_default();
        if lines
            .iter()
            .any(|l| l.contains("Proxy server started on port"))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Proxy server started on port")),
        "{lines:?}"
    );

    let _ = Command::new("kill").arg(started.pid.to_string()).status();
}

#[test]
fn sends_a_composed_request_through_a_real_pro_xy() {
    use std::io::{BufRead, BufReader, Read, Write};
    let Some(bin) = std::env::var_os("PRO_XY_BIN").map(PathBuf::from) else {
        eprintln!("PRO_XY_BIN not set; skipping");
        return;
    };
    // The target server: echoes the method, path and body it received.
    let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let target_port = target.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in target.incoming().flatten().take(1) {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let reply = format!("{} | {}", first.trim(), String::from_utf8_lossy(&body));
            let mut stream = stream;
            write!(
                stream,
                "HTTP/1.1 202 Accepted\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
    });

    let home = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    std::fs::write(
        config::config_path(home.path()),
        format!(r#"{{"port": {port}, "plugins": ["pro-xy-url-replace", "pro-xy-ws-api"]}}"#),
    )
    .unwrap();
    let found = proxy::find(Some(&bin), None, None).unwrap();
    let node = proxy::find_node(std::env::var_os("PATH"), None).ok();
    let started = proxy::start(
        &found,
        node.as_deref(),
        home.path(),
        port,
        Duration::from_secs(15),
    )
    .unwrap();

    let request = proxyui_core::compose::Outgoing {
        method: "POST".into(),
        url: format!("http://127.0.0.1:{target_port}/items?x=1"),
        headers: vec![("content-type".into(), "application/json".into())],
        body: r#"{"a":1}"#.into(),
    };
    let answer = proxyui_core::compose::send(
        &request,
        &format!("http://127.0.0.1:{port}"),
        1024,
        Duration::from_secs(10),
    );
    let _ = Command::new("kill").arg(started.pid.to_string()).status();
    let answer = answer.unwrap();
    assert_eq!(answer.status, 202);
    assert_eq!(
        String::from_utf8(answer.body).unwrap(),
        r#"POST /items?x=1 HTTP/1.1 | {"a":1}"#
    );
}
