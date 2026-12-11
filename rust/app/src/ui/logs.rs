//! The proxy's log file (~/pro-xy-logs/pro-xy.log), its last lines, refreshed every 2 seconds.

use std::io::{Read, Seek, SeekFrom};
use std::time::{Duration, Instant};

use eframe::egui;

use super::App;

#[derive(Default)]
pub struct LogsState {
    lines: Vec<String>,
    read_at: Option<Instant>,
    error: Option<String>,
}

/// The last `n` lines of a file, reading only its end.
pub fn tail(path: &std::path::Path, n: usize) -> std::io::Result<Vec<String>> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let want = (n as u64 * 400).clamp(64 * 1024, 8 * 1024 * 1024).min(len);
    f.seek(SeekFrom::Start(len - want))?;
    let mut buf = Vec::with_capacity(want as usize);
    f.read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    if want < len && !lines.is_empty() {
        lines.remove(0); // probably cut in the middle
    }
    let skip = lines.len().saturating_sub(n);
    Ok(lines.split_off(skip))
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let path = pro_xy::config::log_path(&app.home);
    if !app.is_local() {
        ui.weak("This machine's log. The remote proxy writes its log on its own machine.");
    }
    ui.horizontal(|ui| {
        ui.label("Lines");
        if ui
            .add(
                egui::DragValue::new(&mut app.settings.log_lines)
                    .range(10..=10_000)
                    .speed(10),
            )
            .changed()
        {
            app.save_settings();
            app.logs.read_at = None;
        }
        if ui.button("Refresh").clicked() {
            app.logs.read_at = None;
        }
        ui.weak(path.display().to_string());
    });
    if app
        .logs
        .read_at
        .is_none_or(|t| t.elapsed() > Duration::from_secs(2))
    {
        match tail(&path, app.settings.log_lines) {
            Ok(lines) => {
                app.logs.lines = lines;
                app.logs.error = None;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                app.logs.lines.clear();
                app.logs.error = Some("No log yet: the proxy writes one when it starts.".into());
            }
            Err(e) => app.logs.error = Some(format!("{}: {e}", path.display())),
        }
        app.logs.read_at = Some(Instant::now());
    }
    ui.ctx().request_repaint_after(Duration::from_secs(2));
    if let Some(e) = &app.logs.error {
        ui.weak(e);
    }
    ui.separator();
    let row = ui.text_style_height(&egui::TextStyle::Monospace) + 2.0;
    egui::ScrollArea::both()
        .id_salt("logs")
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show_rows(ui, row, app.logs.lines.len(), |ui, range| {
            for line in &app.logs.lines[range] {
                let color = if line.contains("] [ERROR]") {
                    egui::Color32::from_rgb(214, 69, 69)
                } else if line.contains("] [WARN]") {
                    egui::Color32::from_rgb(214, 158, 46)
                } else {
                    ui.visuals().text_color()
                };
                ui.add(
                    egui::Label::new(egui::RichText::new(line).monospace().color(color))
                        .wrap_mode(egui::TextWrapMode::Extend),
                );
            }
        });
}

#[cfg(test)]
mod tests {
    #[test]
    fn tails_the_last_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.log");
        std::fs::write(
            &path,
            (1..=500).map(|i| format!("line {i}\n")).collect::<String>(),
        )
        .unwrap();
        assert_eq!(
            super::tail(&path, 3).unwrap(),
            ["line 498", "line 499", "line 500"]
        );
    }
}
