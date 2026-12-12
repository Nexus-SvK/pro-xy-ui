//! "Import HAR…": add the requests of a HAR file to the list, from the Downloads folder, a
//! path, a file dropped onto the window, or `pro-xy-native file.har`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use eframe::egui;

use super::App;
use super::list::format_bytes;

/// Larger files would take a long time and a lot of memory to read whole.
const MAX_FILE: u64 = 200 * 1024 * 1024;

#[derive(Default)]
pub struct ImportState {
    pub open: bool,
    path: String,
    /// The Downloads folder's HAR files, read when the dialog opens.
    files: Option<Vec<(PathBuf, SystemTime, u64)>>,
}

impl ImportState {
    pub fn opened(open: bool) -> Self {
        Self {
            open,
            ..Self::default()
        }
    }
}

fn age(t: SystemTime) -> String {
    let s = SystemTime::now()
        .duration_since(t)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => format!("{} h ago", s / 3600),
        _ => format!("{} days ago", s / 86_400),
    }
}

/// Reads `path` and adds its requests to the list; returns what to tell the user.
pub fn import_file(app: &mut App, path: &Path) -> Result<String, String> {
    let shown = path.display().to_string();
    let len = std::fs::metadata(path)
        .map_err(|e| format!("{shown}: {e}"))?
        .len();
    if len > MAX_FILE {
        return Err(format!(
            "{shown} is {}; files over {} are not imported",
            format_bytes(len),
            format_bytes(MAX_FILE)
        ));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{shown}: {e}"))?;
    let (entries, skipped) = crate::export::parse_har(&text)?;
    let name: Arc<str> = Arc::from(
        path.file_name()
            .map_or(shown.clone(), |n| n.to_string_lossy().into_owned()),
    );
    let count = entries.len();
    for e in entries {
        app.store.import(e, &name);
    }
    let mut message = format!(
        "Imported {count} {} from {name}",
        if count == 1 { "request" } else { "requests" }
    );
    if skipped > 0 {
        message.push_str(&format!(" ({skipped} entries could not be read)"));
    }
    if count > app.settings.max_rows {
        message.push_str(&format!(
            "; only the last {} are kept (Max rows)",
            app.settings.max_rows
        ));
    }
    Ok(message)
}

/// Imports `path` and says how it went in the status bar.
pub fn import_and_tell(app: &mut App, path: &Path) {
    let message = match import_file(app, path) {
        Ok(m) => m,
        Err(e) => format!("Could not import: {e}"),
    };
    app.flash(message);
}

/// HAR files dropped onto the window.
pub fn dropped(app: &mut App, ctx: &egui::Context) {
    let paths: Vec<PathBuf> = ctx.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .filter(|p| !p.as_os_str().is_empty())
            .collect()
    });
    for path in paths {
        if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("har"))
        {
            import_and_tell(app, &path);
        } else {
            app.flash(format!(
                "Only .har files can be imported: {}",
                path.display()
            ));
        }
    }
}

pub fn dialog(app: &mut App, ctx: &egui::Context) {
    if !app.import.open {
        return;
    }
    let dir = crate::export::downloads_dir(&app.home);
    let files = app
        .import
        .files
        .get_or_insert_with(|| crate::export::har_files(&dir))
        .clone();
    let mut chosen: Option<PathBuf> = None;
    let mut close = false;
    let modal = egui::Modal::new(egui::Id::unique("import-har")).show(ctx, |ui| {
        ui.set_width(560.0);
        ui.heading("Import HAR");
        ui.label(
            "The file's requests are added to the list, as if captured. HAR files come from \
             Export HAR, or a browser's DevTools (Network > Save all as HAR).",
        );
        ui.add_space(6.0);
        ui.label(egui::RichText::new(format!("In {}", dir.display())).strong());
        if files.is_empty() {
            ui.weak("No .har files here.");
        } else {
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(ui, |ui| {
                    egui::Grid::new("har-files").striped(true).show(ui, |ui| {
                        for (path, modified, size) in files.iter().take(50) {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            ui.label(egui::RichText::new(name).monospace());
                            ui.weak(format_bytes(*size));
                            ui.weak(age(*modified));
                            if ui.button("Import").clicked() {
                                chosen = Some(path.clone());
                            }
                            ui.end_row();
                        }
                    });
                });
        }
        ui.add_space(6.0);
        ui.label(egui::RichText::new("Or a file anywhere").strong());
        ui.horizontal(|ui| {
            let r = ui
                .add(
                    egui::TextEdit::singleline(&mut app.import.path)
                        .hint_text("/path/to/file.har")
                        .font(egui::TextStyle::Monospace)
                        .desired_width(440.0),
                )
                .accessible_name("Path of a HAR file");
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui
                .add_enabled(
                    !app.import.path.trim().is_empty(),
                    egui::Button::new("Import"),
                )
                .clicked()
                || enter)
                && !app.import.path.trim().is_empty()
            {
                let typed = app.import.path.trim();
                let path = match typed.strip_prefix("~/") {
                    Some(rest) => app.home.join(rest),
                    None => PathBuf::from(typed),
                };
                chosen = Some(path);
            }
        });
        ui.weak("You can also drop a .har file onto the window.");
        ui.separator();
        if ui.button("Close").clicked() {
            close = true;
        }
    });
    if let Some(path) = chosen {
        match import_file(app, &path) {
            Ok(message) => {
                app.flash(message);
                close = true;
            }
            Err(e) => app.flash(format!("Could not import: {e}")),
        }
    }
    if close || modal.should_close() {
        app.import.open = false;
        app.import.files = None; // read again next time
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_read_naturally() {
        let ago = |s| SystemTime::now() - std::time::Duration::from_secs(s);
        assert_eq!(age(ago(5)), "just now");
        assert_eq!(age(ago(600)), "10 min ago");
        assert_eq!(age(ago(7300)), "2 h ago");
        assert_eq!(age(ago(3 * 86_400 + 5)), "3 days ago");
    }
}
