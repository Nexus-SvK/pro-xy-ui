//! The running proxy follows ~/.pro-xyrc.json when it changes (ADR-019).

use std::sync::Arc;
use std::time::Duration;

use pro_xy::Proxy;
use pro_xy::config::{self, Config};
use pro_xy::events::Sink;
use tokio::net::TcpStream;

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

/// Waits a bit longer than the file is checked (every second).
async fn after_a_check() {
    tokio::time::sleep(Duration::from_millis(1500)).await;
}

async fn running(home: &std::path::Path, value: serde_json::Value) -> Proxy {
    let config = Config::from_value(value).unwrap();
    config::save(home, &config).unwrap();
    let (sink, _events) = Sink::new(Arc::new(|| {}));
    let proxy = Proxy::new(home, config, false, Some(sink));
    let runner = proxy.clone();
    tokio::spawn(async move { runner.run().await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    proxy
}

fn write(home: &std::path::Path, text: &str) {
    std::fs::write(config::config_path(home), text).unwrap();
}

#[tokio::test]
async fn applies_a_valid_edit_and_keeps_the_config_while_the_file_is_broken() {
    let home = tempfile::tempdir().unwrap();
    let port = free_port();
    let proxy = running(
        home.path(),
        serde_json::json!({"port": port, "plugins": []}),
    )
    .await;

    // An edit from outside (an editor): applied.
    write(
        home.path(),
        &format!(r#"{{"port": {port}, "plugins": ["pro-xy-delay"]}}"#),
    );
    after_a_check().await;
    assert_eq!(proxy.config().plugins(), ["pro-xy-delay"]);
    assert_eq!((proxy.reloads(), proxy.file_problem()), (1, None));

    // A broken file: the config in use stays, and the window can say why.
    write(home.path(), r#"{"port": 1, "plugins": ["#);
    after_a_check().await;
    assert_eq!(proxy.config().plugins(), ["pro-xy-delay"]);
    assert_eq!(proxy.config().port(), port);
    let problem = proxy.file_problem().unwrap();
    assert!(
        problem.contains("is not valid JSON") && problem.contains("keeps its current config"),
        "{problem}"
    );

    // Fixed: applied, and the problem is gone.
    write(
        home.path(),
        &format!(r#"{{"port": {port}, "plugins": []}}"#),
    );
    after_a_check().await;
    assert!(proxy.config().plugins().is_empty());
    assert_eq!((proxy.reloads(), proxy.file_problem()), (2, None));

    // Deleted: the config in use stays.
    std::fs::remove_file(config::config_path(home.path())).unwrap();
    after_a_check().await;
    assert!(proxy.file_problem().unwrap().contains("was deleted"));
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_ok());

    let log = std::fs::read_to_string(config::log_path(home.path())).unwrap();
    assert_eq!(log.matches("Config reloaded from").count(), 2, "{log}");
    assert_eq!(log.matches("is not valid JSON").count(), 1, "{log}");
}

#[tokio::test]
async fn its_own_writes_are_not_reloads() {
    let home = tempfile::tempdir().unwrap();
    let port = free_port();
    let proxy = running(
        home.path(),
        serde_json::json!({"port": port, "plugins": []}),
    )
    .await;
    proxy
        .set_config(serde_json::json!({"port": port, "plugins": ["pro-xy-delay"]}))
        .unwrap();
    after_a_check().await;
    assert_eq!(proxy.reloads(), 0);
    assert_eq!(proxy.config().plugins(), ["pro-xy-delay"]);
    // Rewriting the same config in another layout changes nothing either.
    write(
        home.path(),
        &format!(r#"{{ "plugins": ["pro-xy-delay"], "port": {port} }}"#),
    );
    after_a_check().await;
    assert_eq!((proxy.reloads(), proxy.file_problem()), (0, None));
}

#[tokio::test]
async fn a_new_port_in_the_file_moves_the_listener() {
    let home = tempfile::tempdir().unwrap();
    let (old, new) = (free_port(), free_port());
    let proxy = running(home.path(), serde_json::json!({"port": old, "plugins": []})).await;
    assert!(TcpStream::connect(("127.0.0.1", old)).await.is_ok());
    write(home.path(), &format!(r#"{{"port": {new}, "plugins": []}}"#));
    after_a_check().await;
    assert_eq!(proxy.config().port(), new);
    assert!(TcpStream::connect(("127.0.0.1", new)).await.is_ok());
    assert!(TcpStream::connect(("127.0.0.1", old)).await.is_err());
}
