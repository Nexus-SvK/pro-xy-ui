//! Tauri commands: thin wrappers around `proxyui_core`, returning errors as text for the window.

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use proxyui_core::{auto_respond, compose, config, logs, proxy};
use serde::Serialize;
use tauri_plugin_opener::OpenerExt;

const START_WAIT: Duration = Duration::from_secs(8);

fn home() -> Result<PathBuf, String> {
    proxyui_core::home_dir()
        .ok_or_else(|| "Cannot find the home folder (HOME is not set)".to_owned())
}

#[tauri::command]
fn config_summary() -> Result<config::ConfigSummary, String> {
    Ok(config::summarize(&home()?))
}

#[tauri::command]
fn create_default_config() -> Result<config::ConfigSummary, String> {
    let home = home()?;
    config::create_default(&config::config_path(&home)).map_err(|e| e.to_string())?;
    Ok(config::summarize(&home))
}

/// pro-xy shipped inside the app packages (proxy-bundle/), if this build has it.
fn bundled_proxy(app: &tauri::AppHandle) -> Option<PathBuf> {
    use tauri::Manager;
    let path = app
        .path()
        .resource_dir()
        .ok()?
        .join("proxy/node_modules/pro-xy/bin/pro-xy");
    path.is_file().then_some(path)
}

fn configured_path(proxy_path: Option<String>) -> Option<PathBuf> {
    proxy_path
        .filter(|p| !p.trim().is_empty())
        .map(|p| PathBuf::from(p.trim()))
}

/// Which pro-xy Start would run, for the connection settings.
#[tauri::command]
fn which_proxy(app: tauri::AppHandle, proxy_path: Option<String>) -> Result<String, String> {
    let bundled = bundled_proxy(&app);
    let configured = configured_path(proxy_path);
    let bin = proxy::find(
        configured.as_deref(),
        bundled.as_deref(),
        std::env::var_os("PATH"),
    )
    .map_err(|e| e.to_string())?;
    Ok(if Some(&bin) == bundled.as_ref() {
        "the copy bundled with the app".to_owned()
    } else {
        bin.display().to_string()
    })
}

/// Starts pro-xy after checking the config, like the legacy app did.
/// `proxy_path` (connection settings) wins over the bundled pro-xy, which wins over PATH.
#[tauri::command]
async fn start_proxy(
    app: tauri::AppHandle,
    proxy_path: Option<String>,
) -> Result<proxy::Started, String> {
    let home = home()?;
    let summary = config::summarize(&home);
    if let Some(error) = summary.error {
        return Err(error);
    }
    if !summary.exists {
        return Err(format!("Config file not found: {}", summary.path));
    }
    if !summary.has_ws_api {
        return Err(format!(
            "The config doesn't list the \"{}\" plugin, which pro-xy-ui needs to see traffic. Add it to \"plugins\" in {}.",
            config::WS_API_PLUGIN,
            summary.path
        ));
    }
    let configured = configured_path(proxy_path);
    let bundled = bundled_proxy(&app);
    let bin = proxy::find(
        configured.as_deref(),
        bundled.as_deref(),
        std::env::var_os("PATH"),
    )
    .map_err(|e| e.to_string())?;
    let port = summary.port;
    tauri::async_runtime::spawn_blocking(move || {
        // Only a Node script needs Node; its absence or age is reported before starting.
        let node = if proxy::is_node_script(&bin) {
            Some(proxy::find_node(std::env::var_os("PATH"), Some(&home))?)
        } else {
            None
        };
        proxy::start(&bin, node.as_deref(), &home, port, START_WAIT)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Whether something accepts connections on the port: tells "pro-xy isn't running"
/// apart from "pro-xy runs but its socket refuses us".
#[tauri::command]
async fn port_listening(port: u16) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || proxy::is_listening(port))
        .await
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LogTail {
    path: String,
    /// `None` when the log file doesn't exist yet.
    lines: Option<Vec<String>>,
}

#[tauri::command]
async fn read_log(lines: usize) -> Result<LogTail, String> {
    let path = config::log_path(&home()?);
    let lines = lines.min(10_000);
    let tail = tauri::async_runtime::spawn_blocking({
        let path = path.clone();
        move || logs::tail(Path::new(&path), lines)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    Ok(LogTail {
        path: path.display().to_string(),
        lines: tail,
    })
}

/// The default config, for the raw editor's "Load default".
#[tauri::command]
fn default_config() -> serde_json::Value {
    config::default_config()
}

/// Writes a captured response to a new file in ~/.auto-respond; returns the file name to
/// use as the rule's target (a suffix is added if the name is taken).
#[tauri::command]
fn save_auto_response(name: String, contents: String) -> Result<String, String> {
    auto_respond::write_new(&home()?, &name, &contents).map_err(|e| e.to_string())
}

/// Opens a rule's response file in the system's editor, creating it empty if missing.
#[tauri::command]
fn open_auto_response(app: tauri::AppHandle, target: String) -> Result<(), String> {
    let path = auto_respond::ensure_exists(&home()?, &target).map_err(|e| e.to_string())?;
    app.opener()
        .open_path(path.display().to_string(), None::<&str>)
        .map_err(|e| format!("Cannot open {}: {e}", path.display()))
}

/// Deletes a rule's response file (only inside ~/.auto-respond). False if there was none.
#[tauri::command]
fn delete_auto_response(target: String) -> Result<bool, String> {
    auto_respond::delete(&home()?, &target).map_err(|e| e.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ComposedAnswer {
    status: u16,
    headers: Vec<(String, String)>,
    /// Base64: the body may be compressed or binary.
    body_base64: String,
    truncated: bool,
    millis: u64,
}

/// Sends a request through pro-xy (composer and replay). `proxy_url` is pro-xy's address.
#[tauri::command]
async fn send_request(
    request: compose::Outgoing,
    proxy_url: String,
    body_limit: usize,
) -> Result<ComposedAnswer, String> {
    let answer = tauri::async_runtime::spawn_blocking(move || {
        compose::send(
            &request,
            &proxy_url,
            body_limit.clamp(1024, 100 << 20),
            Duration::from_secs(30),
        )
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(ComposedAnswer {
        status: answer.status,
        headers: answer.headers,
        body_base64: base64::engine::general_purpose::STANDARD.encode(&answer.body),
        truncated: answer.truncated,
        millis: answer.millis,
    })
}

/// Opens the config file, the log file or the response files folder in the system's app.
#[tauri::command]
fn open_in_system(app: tauri::AppHandle, what: String) -> Result<(), String> {
    let home = home()?;
    let path = match what.as_str() {
        "config" => config::config_path(&home),
        "log" => config::log_path(&home),
        "autoRespond" => {
            let dir = auto_respond::dir(&home);
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            dir
        }
        other => return Err(format!("unknown target {other}")),
    };
    if !path.exists() {
        return Err(format!("{} doesn't exist yet.", path.display()));
    }
    app.opener()
        .open_path(path.display().to_string(), None::<&str>)
        .map_err(|e| format!("Cannot open {}: {e}", path.display()))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            config_summary,
            create_default_config,
            start_proxy,
            port_listening,
            read_log,
            default_config,
            save_auto_response,
            open_auto_response,
            delete_auto_response,
            send_request,
            open_in_system,
            which_proxy
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
