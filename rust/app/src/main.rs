//! pro-xy-native: pro-xy and its window in one Rust binary (rust/DECISIONS.md).
//! `--headless` runs only the proxy, as the `pro-xy` command did (ADR-010).

use std::path::PathBuf;
use std::process::ExitCode;

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

fn usage() -> &'static str {
    "usage: pro-xy-native [--headless]\n\n  --headless   run only the proxy (no window), like the pro-xy command\n\nConfig: ~/.pro-xyrc.json   Log: ~/pro-xy-logs/pro-xy.log"
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{}", usage());
        return ExitCode::SUCCESS;
    }
    let Some(home) = home() else {
        eprintln!("HOME is not set");
        return ExitCode::FAILURE;
    };
    if args.iter().any(|a| a == "--headless") {
        return headless(&home);
    }
    eprintln!("The window isn't built yet; use --headless.\n\n{}", usage());
    ExitCode::FAILURE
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
    let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Cannot start: {e}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async {
        let proxy = pro_xy::Proxy::new(home, config, true, None);
        proxy.log_start();
        tokio::select! {
            result = proxy.run() => match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    proxy.log().log(pro_xy::log::Level::Error, "pro-xy", &e.to_string());
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            },
            _ = tokio::signal::ctrl_c() => ExitCode::SUCCESS,
        }
    })
}
