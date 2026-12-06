//! Tauri commands: thin wrappers around `proxyui_core`, returning errors as text for the window.

use std::path::{Path, PathBuf};
use std::time::Duration;

use proxyui_core::{config, logs, proxy};
use serde::Serialize;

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

/// Starts pro-xy after checking the config, like the legacy app did.
/// `proxy_path` overrides the PATH lookup (set in the connection settings).
#[tauri::command]
async fn start_proxy(proxy_path: Option<String>) -> Result<proxy::Started, String> {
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
    let configured = proxy_path
        .filter(|p| !p.trim().is_empty())
        .map(PathBuf::from);
    let bin =
        proxy::find(configured.as_deref(), std::env::var_os("PATH")).map_err(|e| e.to_string())?;
    let port = summary.port;
    tauri::async_runtime::spawn_blocking(move || proxy::start(&bin, &home, port, START_WAIT))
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            config_summary,
            create_default_config,
            start_proxy,
            port_listening,
            read_log
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
