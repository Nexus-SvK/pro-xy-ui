//! pro-xy-native: pro-xy and its window in one Rust binary (rust/DECISIONS.md).
//! `--headless` runs only the proxy, as the `pro-xy` command did (ADR-010).

mod cli;
mod compose;
mod control;
mod decode;
mod export;
mod mcp;
mod png;
mod remote;
mod search;
mod settings;
mod store;
mod ui;

use std::path::PathBuf;
use std::process::ExitCode;

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

fn usage() -> &'static str {
    "usage: pro-xy-native [--headless | --remote http://server:8000] [file.har…]\n\n  --headless       run only the proxy (no window), like the pro-xy command\n  --remote <url>   open the window watching a pro-xy on another machine\n                   (its token from the PRO_XY_TOKEN environment variable)\n  file.har         open the window with the requests of these HAR files\n\nConfig: ~/.pro-xyrc.json   Log: ~/pro-xy-logs/pro-xy.log"
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(home) = home() else {
        eprintln!("HOME is not set");
        return ExitCode::FAILURE;
    };
    // Terminal commands: `pro-xy-native tail`, `rules`, `status`, `service` (ADR-022).
    if let Some(command) = args.first().filter(|a| cli::COMMANDS.contains(&a.as_str())) {
        return cli::run(command, &args[1..], &home);
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{}\n\n{}", usage(), cli::usage());
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--headless") {
        return headless(&home);
    }
    let remote = match args.iter().position(|a| a == "--remote") {
        Some(i) => match args.get(i + 1) {
            Some(url) => Some(url.clone()),
            None => {
                eprintln!(
                    "--remote needs an address, like http://server:8000\n\n{}",
                    usage()
                );
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    // Other arguments are HAR files to import (the value after --remote is its address).
    let remote_at = args.iter().position(|a| a == "--remote");
    let har_files: Vec<PathBuf> = args
        .iter()
        .enumerate()
        .filter(|(i, a)| !a.starts_with("--") && remote_at.is_none_or(|r| *i != r + 1))
        .map(|(_, a)| PathBuf::from(a))
        .collect();
    window(&home, remote, har_files)
}

fn window(home: &std::path::Path, remote: Option<String>, har_files: Vec<PathBuf>) -> ExitCode {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("PRO-XY UI")
            .with_app_id("pro-xy-native")
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([640.0, 400.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let home = home.to_owned();
    let result = eframe::run_native(
        "pro-xy-native",
        options,
        Box::new(move |cc| {
            ui::App::new(cc, &home, remote, &har_files)
                .map(|app| Box::new(app) as Box<dyn eframe::App>)
                .map_err(Into::into)
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Cannot open the window: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Ctrl+C, or SIGTERM (how systemd and `kill` stop a service).
async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// The proxy alone, as pro-xy: a missing config becomes `{}`, the log also goes to stdout.
fn headless(home: &std::path::Path) -> ExitCode {
    let config = match pro_xy::config::load(home, true) {
        Ok(Some(c)) => c,
        Ok(None) => unreachable!("INFALLIBLE: load creates the file when asked to"),
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Cannot start: {e}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async {
        // Traffic goes to the control socket, for `pro-xy-native tail` (ADR-022).
        let (sink, mut events) = pro_xy::events::Sink::new(std::sync::Arc::new(|| {}));
        let hub = pro_xy::control_socket::Hub::default();
        let proxy = pro_xy::Proxy::new(home, config, true, Some(sink));
        proxy.log_start();
        let fanout = hub.clone();
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                fanout.publish(&event);
            }
        });
        tokio::spawn(control::serve_socket(proxy.clone(), hub));
        let result = tokio::select! {
            result = proxy.run() => match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    proxy.log().log(pro_xy::log::Level::Error, "pro-xy", &e.to_string());
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            },
            () = stop_signal() => ExitCode::SUCCESS,
        };
        let _ = std::fs::remove_file(pro_xy::control_socket::socket_path(home));
        result
    })
}
