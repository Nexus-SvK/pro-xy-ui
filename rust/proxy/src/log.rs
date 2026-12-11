//! pro-xy's log file: `[2026-12-07T19:34:00.688] [INFO] pro-xy - message`, the log4js format
//! the Node proxy wrote, so the Logs view and people reading the file see the same lines.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn parse(s: &str) -> Level {
        match s.to_ascii_uppercase().as_str() {
            "TRACE" | "ALL" => Level::Trace,
            "DEBUG" => Level::Debug,
            "WARN" => Level::Warn,
            "ERROR" | "FATAL" | "OFF" => Level::Error,
            _ => Level::Info,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Level::Trace => "TRACE",
            Level::Debug => "DEBUG",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        }
    }
}

pub struct Logger {
    path: PathBuf,
    level: Mutex<Level>,
    file: Mutex<Option<std::fs::File>>,
    echo: bool,
}

impl Logger {
    /// Appends to `path` (its folder is created). `echo` also prints lines (headless mode).
    pub fn new(path: &Path, level: Level, echo: bool) -> Self {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok();
        Self {
            path: path.to_owned(),
            level: Mutex::new(level),
            file: Mutex::new(file),
            echo,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn set_level(&self, level: Level) {
        *self.level.lock().unwrap_or_else(|e| e.into_inner()) = level;
    }

    pub fn enabled(&self, level: Level) -> bool {
        level >= *self.level.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn log(&self, level: Level, category: &str, message: &str) {
        if !self.enabled(level) {
            return;
        }
        let line = format!(
            "[{}] [{}] {category} - {message}\n",
            timestamp(),
            level.name()
        );
        if let Some(f) = self.file.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
        if self.echo {
            print!("{line}");
        }
    }
}

/// Local time as log4js writes it: 2026-12-07T19:34:00.688.
fn timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let offset = local_offset_seconds();
    let secs = now.as_secs() as i64 + offset;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        now.subsec_millis()
    )
}

/// The local UTC offset, from `date +%z` once (avoids a timezone dependency).
fn local_offset_seconds() -> i64 {
    static OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFFSET.get_or_init(|| {
        let out = std::process::Command::new("date").arg("+%z").output();
        let text = out
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default();
        if text.len() == 5 {
            let sign = if text.starts_with('-') { -1 } else { 1 };
            let h: i64 = text[1..3].parse().unwrap_or(0);
            let m: i64 = text[3..5].parse().unwrap_or(0);
            sign * (h * 3600 + m * 60)
        } else {
            0
        }
    })
}

/// Days since 1970-01-01 to (year, month, day). Howard Hinnant's algorithm.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_levels() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_794), (2026, 12, 7));
        let dir = tempfile::tempdir().unwrap();
        let log = Logger::new(&dir.path().join("logs/pro-xy.log"), Level::Info, false);
        log.log(Level::Debug, "pro-xy", "hidden");
        log.log(Level::Info, "pro-xy", "Proxy server started on port 8000");
        let text = std::fs::read_to_string(log.path()).unwrap();
        assert!(
            text.ends_with("] [INFO] pro-xy - Proxy server started on port 8000\n"),
            "{text}"
        );
        assert!(!text.contains("hidden"));
    }
}
