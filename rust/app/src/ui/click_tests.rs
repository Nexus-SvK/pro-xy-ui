//! Click-through tests: the real window, driven through its accessibility tree
//! (egui_kittest), in a temporary HOME. They click, type and open menus as a person would.

use std::path::{Path, PathBuf};

use eframe::egui;
use eframe::egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::App;

/// A temporary HOME with a config (on a free port) and window settings.
fn home(config: serde_json::Value, settings: serde_json::Value) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut config = config;
    if config.get("port").is_none() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        config["port"] = port.into();
    }
    std::fs::write(
        dir.path().join(".pro-xyrc.json"),
        serde_json::to_string_pretty(&config).unwrap(),
    )
    .unwrap();
    let settings_dir = dir.path().join(".config/pro-xy-native");
    std::fs::create_dir_all(&settings_dir).unwrap();
    std::fs::write(settings_dir.join("settings.json"), settings.to_string()).unwrap();
    dir
}

fn open(home: &Path, har_files: Vec<PathBuf>) -> Harness<'static, App> {
    let home = home.to_owned();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_eframe(move |cc| App::new(cc, &home, None, &har_files).unwrap());
    h.run_steps(3);
    h
}

#[test]
fn pause_and_resume() {
    let dir = home(
        serde_json::json!({"plugins": []}),
        serde_json::json!({"start_on_open": false}),
    );
    let mut h = open(dir.path(), vec![]);
    h.get_by_label("Pause").click();
    h.run_steps(2);
    assert!(h.state().store.paused());
    h.get_by_label("Resume").click();
    h.run_steps(2);
    assert!(!h.state().store.paused());
}

/// A HAR file with requests of several methods and statuses.
fn sample_har(dir: &Path, name: &str) -> PathBuf {
    let entry = |method: &str, path: &str, status: u16, body: &str| {
        serde_json::json!({
            "startedDateTime": "2026-12-12T08:00:00.000Z", "time": 10,
            "request": {"method": method, "url": format!("http://api.test{path}"), "headers": [{"name": "accept", "value": "*/*"}], "bodySize": 0},
            "response": {"status": status, "headers": [{"name": "content-type", "value": "application/json"}],
                         "content": {"size": body.len(), "mimeType": "application/json", "text": body}, "bodySize": body.len()}
        })
    };
    let har = serde_json::json!({"log": {"version": "1.2", "entries": [
        entry("GET", "/users/1", 200, r#"{"name":"Ada","order":"ORD-1042"}"#),
        entry("POST", "/users", 201, r#"{"id":2}"#),
        entry("GET", "/missing", 404, r#"{"error":"not found"}"#),
        entry("DELETE", "/users/1", 500, r#"{"error":"boom"}"#),
    ]}});
    let path = dir.join(name);
    std::fs::write(&path, har.to_string()).unwrap();
    path
}

fn quiet() -> serde_json::Value {
    serde_json::json!({"start_on_open": false})
}

/// The paths of the rows on view, in order.
fn visible_paths(h: &Harness<'_, App>) -> Vec<String> {
    let app = h.state();
    let rows = app.store.rows();
    app.list
        .visible()
        .iter()
        .map(|&i| rows[i].path.clone())
        .collect()
}

#[test]
fn opens_har_files_named_on_the_command_line() {
    let dir = home(serde_json::json!({"plugins": []}), quiet());
    let har = sample_har(dir.path(), "a.har");
    let mut h = open(dir.path(), vec![har]);
    h.run_steps(5);
    assert_eq!(h.state().store.rows().len(), 4);
    assert!(
        h.state()
            .store
            .rows()
            .iter()
            .all(|ex| ex.imported.is_some())
    );
    // The table shows them.
    h.get_by_label("/missing");
}

#[test]
fn filters_by_status_and_method_from_the_dropdowns() {
    let dir = home(serde_json::json!({"plugins": []}), quiet());
    let har = sample_har(dir.path(), "a.har");
    let mut h = open(dir.path(), vec![har]);
    h.get_by_label("Status filter").click();
    h.run_steps(2);
    h.get_by_label("4xx and 5xx").click();
    h.run_steps(3);
    assert_eq!(visible_paths(&h), ["/missing", "/users/1"]);
    h.get_by_label("Method filter").click();
    h.run_steps(2);
    // The dropdown's option, not the GET cells in the table.
    h.get_by(|n| n.label().as_deref() == Some("GET") && n.role() != Role::Label)
        .click();
    h.run_steps(3);
    assert_eq!(visible_paths(&h), ["/missing"]);
    // Remembered for the next start.
    let saved =
        std::fs::read_to_string(dir.path().join(".config/pro-xy-native/settings.json")).unwrap();
    assert!(
        saved.contains("\"Errors\"") && saved.contains("\"GET\""),
        "{saved}"
    );
}

#[test]
fn typing_a_search_narrows_the_list_and_highlights_it() {
    let dir = home(serde_json::json!({"plugins": []}), quiet());
    let har = sample_har(dir.path(), "a.har");
    let mut h = open(dir.path(), vec![har]);
    h.get_by_label("Search").focus();
    h.run_steps(1);
    h.get_by_label("Search").type_text("ord-1042");
    h.run_steps(3);
    assert_eq!(visible_paths(&h), ["/users/1"]);
    // The inspector's find bar follows the search.
    assert_eq!(h.state().inspector.find_term(), Some("ord-1042"));
    h.get_by_label("Clear the search").click();
    h.run_steps(3);
    assert_eq!(visible_paths(&h).len(), 4);
}

#[test]
fn imports_a_har_file_from_the_dialog() {
    let dir = home(serde_json::json!({"plugins": []}), quiet());
    // No Downloads folder in this HOME: the dialog lists HOME itself.
    sample_har(dir.path(), "from-devtools.har");
    let mut h = open(dir.path(), vec![]);
    h.get_by_label("Import HAR…").click();
    h.run_steps(3);
    h.get_by_label("from-devtools.har");
    h.get_all_by_label("Import").next().unwrap().click();
    h.run_steps(5);
    assert_eq!(h.state().store.rows().len(), 4);
    assert!(!h.state().import.open, "the dialog closes after an import");

    // A path typed in the dialog, with ~/ for HOME.
    h.get_by_label("Import HAR…").click();
    h.run_steps(3);
    h.get_by_label("Path of a HAR file").focus();
    h.run_steps(1);
    h.get_by_label("Path of a HAR file")
        .type_text("~/from-devtools.har");
    h.run_steps(1);
    h.get_all_by_label("Import").last().unwrap().click();
    h.run_steps(5);
    assert_eq!(h.state().store.rows().len(), 8);
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[test]
fn imports_a_har_file_dropped_onto_the_window() {
    let dir = home(serde_json::json!({"plugins": []}), quiet());
    let har = sample_har(dir.path(), "dropped.har");
    let mut h = open(dir.path(), vec![]);
    h.input_mut()
        .dropped_files
        .push(std::sync::Arc::new(Dropped(har)));
    h.run_steps(5);
    assert_eq!(h.state().store.rows().len(), 4);
    // Other files are refused with a message.
    h.input_mut()
        .dropped_files
        .push(std::sync::Arc::new(Dropped(dir.path().join("notes.txt"))));
    h.run_steps(3);
    assert_eq!(h.state().store.rows().len(), 4);
    assert!(
        h.state()
            .notice_text()
            .unwrap()
            .starts_with("Only .har files")
    );
}

#[test]
fn toggles_decrypt_https_and_generates_ca() {
    let dir = home(serde_json::json!({"plugins": []}), quiet());
    let mut h = open(dir.path(), vec![]);
    h.get_by_label("Open…").click();
    h.run_steps(2);
    h.get_by_label("Decrypt HTTPS traffic").click();
    h.run_steps(2);
    let saved = std::fs::read_to_string(dir.path().join(".pro-xyrc.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(v.get("decryptHttps"), Some(&serde_json::Value::Bool(true)));
    assert!(pro_xy::tls::ca_cert_path(dir.path()).is_file());

    h.get_by_label("Setup…").click();
    h.run_steps(2);
    h.get_by_label("Close").click();
    h.run_steps(2);
}

#[test]
fn exports_the_list_as_har() {
    let dir = home(serde_json::json!({"plugins": []}), quiet());
    let har = sample_har(dir.path(), "in.har");
    let mut h = open(dir.path(), vec![har]);
    let out = dir.path().join("chosen.har");
    h.state_mut().test_export_path = Some(out.clone());
    h.get_by_label("Export HAR…").click();
    h.run_steps(3);
    assert!(out.is_file(), "written to the chosen path");
    let (entries, _) = crate::export::parse_har(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(entries.len(), 4);
}

/// The text box in the open form labelled `label` (the form is drawn last, above the rest).
fn form_field<'a>(h: &'a Harness<'_, App>, label: &'a str) -> egui_kittest::Node<'a> {
    h.get_all_by(move |n| n.role() == Role::TextInput && n.label().as_deref() == Some(label))
        .last()
        .unwrap_or_else(|| panic!("no text box labelled {label}"))
}

/// Right-clicks the row whose path is `path` and chooses `item` from its menu.
fn row_menu(h: &mut Harness<'_, App>, path: &str, item: &str) {
    h.get_by_label(path).click_secondary();
    h.run_steps(2);
    h.get_by_label(item).click();
    h.run_steps(3);
}

#[test]
fn copies_a_request_as_curl_from_its_menu() {
    let dir = home(serde_json::json!({"plugins": []}), quiet());
    let har = sample_har(dir.path(), "a.har");
    let mut h = open(dir.path(), vec![har]);
    h.run_steps(3);
    row_menu(&mut h, "/users", "Copy as curl");
    assert_eq!(h.state().notice_text(), Some("Copied curl command"));
}

#[test]
fn compares_two_marked_responses() {
    let dir = home(serde_json::json!({"plugins": []}), quiet());
    let har = sample_har(dir.path(), "a.har");
    let mut h = open(dir.path(), vec![har]);
    h.run_steps(3);
    row_menu(&mut h, "/missing", "Mark for comparison");
    row_menu(&mut h, "/users", "Compare with marked request");
    h.get_by_label("Compare responses");
    h.get_by_label_contains("changed lines");
    h.get_by_label("Close").click();
    h.run_steps(2);
    assert!(h.query_by_label("Compare responses").is_none());
}

#[test]
fn the_setup_dialog_copies_the_address() {
    let dir = home(serde_json::json!({"plugins": [], "port": 18799}), quiet());
    let mut h = open(dir.path(), vec![]);
    h.get_by_label("Setup…").click();
    h.run_steps(3);
    h.get_by_label("http://localhost:18799");
    h.get_all_by_label("Copy").next().unwrap().click();
    h.run_steps(2);
    assert_eq!(h.state().notice_text(), Some("Copied proxy address"));
}

#[test]
fn the_rule_form_checks_as_you_type_and_saves() {
    let dir = home(
        serde_json::json!({"plugins": ["pro-xy-auto-responder"], "pro-xy-auto-responder": {"disabled": false, "responses": []}}),
        serde_json::json!({"start_on_open": false, "view": "AutoResponder"}),
    );
    std::fs::create_dir_all(dir.path().join(".auto-respond")).unwrap();
    std::fs::write(dir.path().join(".auto-respond/users.json"), "{}").unwrap();
    let mut h = open(dir.path(), vec![]);
    h.get_by_label("Add rule…").click();
    h.run_steps(3);
    form_field(&h, "URL pattern").focus();
    h.run_steps(1);
    form_field(&h, "URL pattern").type_text("/users(");
    h.run_steps(2);
    // The error shows while typing, before Save.
    h.get_by_label_contains("Not a valid regular expression");
    form_field(&h, "URL pattern").type_text(")");
    h.run_steps(2);
    assert!(
        h.query_by_label_contains("Not a valid regular expression")
            .is_none()
    );
    form_field(&h, "Response file").focus();
    h.run_steps(1);
    form_field(&h, "Response file").type_text("users.json");
    h.run_steps(2);
    h.get_by_label("Add").click();
    h.run_steps(3);
    let config: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path().join(".pro-xyrc.json")).unwrap())
            .unwrap();
    let rule = &config["pro-xy-auto-responder"]["responses"][0];
    assert_eq!(rule["urlPattern"], "/users()");
    assert_eq!(rule["target"], "users.json");
}

#[test]
fn lets_other_machines_in_from_the_open_menu() {
    let dir = home(serde_json::json!({"plugins": []}), quiet());
    let mut h = open(dir.path(), vec![]);
    h.get_by_label("Open…").click();
    h.run_steps(2);
    h.get_by_label("Let other machines use the proxy").click();
    h.run_steps(3);
    let config = std::fs::read_to_string(dir.path().join(".pro-xyrc.json")).unwrap();
    assert!(config.contains("\"listenAll\": true"), "{config}");
}

#[test]
fn the_config_tab_lists_rule_problems() {
    let dir = home(
        serde_json::json!({"plugins": ["pro-xy-delay"], "pro-xy-delay": {"rules": [{"urlPattern": "(", "delay": 5}]}}),
        serde_json::json!({"start_on_open": false, "view": "Config"}),
    );
    let h = open(dir.path(), vec![]);
    h.get_by_label_contains(
        "pro-xy-delay rule 1: \"urlPattern\" is not a valid regular expression",
    );
}

/// Waits (running frames) until `done` holds, for work on other threads.
fn wait_for(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
    for _ in 0..200 {
        h.run_steps(1);
        if done(h.state()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

#[test]
fn live_traffic_shows_up_and_config_edits_apply() {
    use std::io::{Read, Write};
    // A target that answers one JSON body.
    let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let tport = target.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut s, _) = target.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = s.read(&mut buf);
        let body = r#"{"greeting":"hello from the target"}"#;
        let _ = write!(
            s,
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
    });
    let dir = home(
        serde_json::json!({"plugins": []}),
        serde_json::json!({"start_on_open": true}),
    );
    let mut h = open(dir.path(), vec![]);
    let port = match h.state().control.status {
        crate::control::Status::Running { port, .. } => port,
        ref other => panic!("the proxy didn't start: {other:?}"),
    };
    // A client sends a request through the proxy.
    let mut client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        client,
        "GET http://127.0.0.1:{tport}/hello HTTP/1.1\r\nhost: 127.0.0.1:{tport}\r\n\r\n"
    )
    .unwrap();
    wait_for(&mut h, "the response", |app| {
        app.store
            .rows()
            .front()
            .is_some_and(|ex| ex.res.state == crate::store::BodyState::Done)
    });
    // The window's proxy also answers `pro-xy-native status` and `tail` (ADR-022).
    let status = crate::cli::ask_status(dir.path()).expect("the control socket answers");
    assert_eq!(status["port"], port);
    h.get_by_label("/hello").click();
    h.run_steps(3);
    assert!(h.state().selected.is_some());
    h.get_by_label_contains("hello from the target");

    // An editor changes the config file: the window says it was reloaded.
    let config_path = dir.path().join(".pro-xyrc.json");
    let text = std::fs::read_to_string(&config_path).unwrap();
    std::fs::write(
        &config_path,
        text.replace("\"plugins\": []", "\"plugins\": [\"pro-xy-delay\"]"),
    )
    .unwrap();
    wait_for(&mut h, "the reload", |app| {
        app.notice_text() == Some("Config reloaded from ~/.pro-xyrc.json")
    });
    h.state_mut().control.stop();
}

#[test]
fn switches_on_forwarded_headers_for_url_replace() {
    let dir = home(
        serde_json::json!({"plugins": ["pro-xy-url-replace"], "pro-xy-url-replace": {"disabled": false, "replaces": []}}),
        serde_json::json!({"start_on_open": false, "view": "UrlReplace"}),
    );
    let mut h = open(dir.path(), vec![]);
    h.get_by_label("Send X-Forwarded headers").click();
    h.run_steps(2);
    let saved = std::fs::read_to_string(dir.path().join(".pro-xyrc.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        v["pro-xy-url-replace"]["forwardedHeaders"],
        serde_json::Value::Bool(true)
    );
}
