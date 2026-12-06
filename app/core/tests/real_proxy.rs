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
    // pro-xy-url-replace pulls in log4js 0.6, which prints deprecation warnings on stderr:
    // startup must still count as a success.
    std::fs::write(
        config::config_path(home.path()),
        format!(r#"{{"port": {port}, "plugins": ["pro-xy-url-replace", "pro-xy-ws-api"]}}"#),
    )
    .unwrap();

    let found = proxy::find(Some(&bin), None).unwrap();
    // pro-xy reads its config from HOME, so run it with the temporary one.
    let original_home = std::env::var_os("HOME");
    unsafe { std::env::set_var("HOME", home.path()) };
    let started = proxy::start(&found, home.path(), port, Duration::from_secs(15));
    if let Some(h) = original_home {
        unsafe { std::env::set_var("HOME", h) };
    }
    let started = started.unwrap();

    assert!(proxy::is_listening(port));
    assert!(matches!(
        proxy::start(&found, home.path(), port, Duration::from_secs(1)),
        Err(proxy::ProxyError::AlreadyRunning { .. })
    ));
    let log = config::log_path(home.path());
    let lines = proxyui_core::logs::tail(&log, 50)
        .unwrap()
        .unwrap_or_default();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Proxy server started on port")),
        "{lines:?}"
    );

    let _ = Command::new("kill").arg(started.pid.to_string()).status();
}
