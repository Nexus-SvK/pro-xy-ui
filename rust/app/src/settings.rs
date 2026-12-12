//! Window settings remembered between runs: ~/.config/pro-xy-native/settings.json.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::store::{DEFAULT_BODY_LIMIT, DEFAULT_MAX_ROWS};

pub const COLUMNS: [&str; 8] = [
    "Method",
    "Status",
    "Host",
    "Path",
    "Content type",
    "Size",
    "Time",
    "Flags",
];

/// The request list's status filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum StatusFilter {
    #[default]
    Any,
    Success,
    Redirect,
    ClientError,
    ServerError,
    Errors,
    Pending,
}

impl StatusFilter {
    pub const ALL: [StatusFilter; 7] = [
        StatusFilter::Any,
        StatusFilter::Success,
        StatusFilter::Redirect,
        StatusFilter::ClientError,
        StatusFilter::ServerError,
        StatusFilter::Errors,
        StatusFilter::Pending,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StatusFilter::Any => "Any status",
            StatusFilter::Success => "2xx success",
            StatusFilter::Redirect => "3xx redirect",
            StatusFilter::ClientError => "4xx client error",
            StatusFilter::ServerError => "5xx server error",
            StatusFilter::Errors => "4xx and 5xx",
            StatusFilter::Pending => "No response yet",
        }
    }

    /// Whether a request with this status (None: no response yet) passes.
    pub fn matches(self, status: Option<u16>) -> bool {
        match (self, status) {
            (StatusFilter::Any, _) => true,
            (StatusFilter::Pending, s) => s.is_none(),
            (_, None) => false,
            (StatusFilter::Success, Some(s)) => (200..300).contains(&s),
            (StatusFilter::Redirect, Some(s)) => (300..400).contains(&s),
            (StatusFilter::ClientError, Some(s)) => (400..500).contains(&s),
            (StatusFilter::ServerError, Some(s)) => (500..600).contains(&s),
            (StatusFilter::Errors, Some(s)) => (400..600).contains(&s),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum View {
    #[default]
    Inspector,
    Composer,
    UrlReplace,
    AutoResponder,
    Delay,
    Config,
    Logs,
}

impl View {
    pub const ALL: [View; 7] = [
        View::Inspector,
        View::Composer,
        View::UrlReplace,
        View::AutoResponder,
        View::Delay,
        View::Config,
        View::Logs,
    ];

    pub fn label(self) -> &'static str {
        match self {
            View::Inspector => "Inspector",
            View::Composer => "Composer",
            View::UrlReplace => "URL replace",
            View::AutoResponder => "Auto responder",
            View::Delay => "Delay",
            View::Config => "Config",
            View::Logs => "Logs",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub max_rows: usize,
    pub body_limit_kb: usize,
    pub url_pattern: String,
    pub replaced_only: bool,
    pub status_filter: StatusFilter,
    /// Show only this method; empty shows all.
    pub method_filter: String,
    /// Visible columns, by position in COLUMNS.
    pub columns: [bool; 8],
    pub column_widths: [f32; 8],
    /// Share of the window width taken by the request list.
    pub split: f32,
    pub view: View,
    pub start_on_open: bool,
    pub log_lines: usize,
    pub composer_text: String,
    /// The plugins list (JSON) the user chose to keep despite the recommendation.
    pub kept_plugins: String,
    pub dark: Option<bool>,
    /// The last remote proxy address used (the token is never saved).
    pub remote_url: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_rows: DEFAULT_MAX_ROWS,
            body_limit_kb: DEFAULT_BODY_LIMIT / 1024,
            url_pattern: String::new(),
            replaced_only: false,
            status_filter: StatusFilter::Any,
            method_filter: String::new(),
            columns: [true, true, true, true, true, false, false, true],
            column_widths: [64.0, 52.0, 150.0, 300.0, 130.0, 70.0, 64.0, 56.0],
            split: 0.5,
            view: View::Inspector,
            start_on_open: true,
            log_lines: 200,
            composer_text: String::new(),
            kept_plugins: String::new(),
            dark: None,
            remote_url: String::new(),
        }
    }
}

pub fn settings_path(home: &Path) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"))
        .join("pro-xy-native")
        .join("settings.json")
}

impl Settings {
    pub fn load(home: &Path) -> Self {
        let mut s: Settings = std::fs::read_to_string(settings_path(home))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        s.max_rows = s.max_rows.clamp(10, 100_000);
        s.body_limit_kb = s.body_limit_kb.clamp(16, 100 * 1024);
        s.split = s.split.clamp(0.15, 0.85);
        if !s.columns.iter().any(|&c| c) {
            s.columns = Settings::default().columns;
        }
        s
    }

    pub fn save(&self, home: &Path) {
        let path = settings_path(home);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_broken_settings_fall_back_to_defaults() {
        let home = tempfile::tempdir().unwrap();
        // SAFETY: tests in this crate don't read XDG_CONFIG_HOME concurrently.
        unsafe { std::env::remove_var("XDG_CONFIG_HOME") };
        assert_eq!(Settings::load(home.path()).max_rows, DEFAULT_MAX_ROWS);
        std::fs::create_dir_all(home.path().join(".config/pro-xy-native")).unwrap();
        std::fs::write(settings_path(home.path()), r#"{"max_rows": 5, "split": 3, "columns": [false,false,false,false,false,false,false,false]}"#).unwrap();
        let s = Settings::load(home.path());
        assert_eq!((s.max_rows, s.split), (10, 0.85));
        // A settings file from before the status and method filters: both show everything.
        assert_eq!(
            (s.status_filter, s.method_filter.as_str()),
            (StatusFilter::Any, "")
        );
        assert!(s.columns[0]);
        let s = Settings {
            url_pattern: "api".into(),
            ..Default::default()
        };
        s.save(home.path());
        assert_eq!(Settings::load(home.path()).url_pattern, "api");
    }
}
