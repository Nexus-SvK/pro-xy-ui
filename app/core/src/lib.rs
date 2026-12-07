//! Everything pro-xy-ui does outside the window: reading and creating the pro-xy config,
//! finding and starting the pro-xy process, and reading its log. Kept free of Tauri so it
//! builds and tests without WebKit.

pub mod auto_respond;
pub mod compose;
pub mod config;
pub mod logs;
pub mod proxy;

use std::path::PathBuf;

/// The home folder pro-xy itself uses (`process.env.HOME`, or `USERPROFILE` on Windows).
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}
