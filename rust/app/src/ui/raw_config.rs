//! The whole config as JSON: a diff to confirm before saving, a banner when the config changed
//! elsewhere while editing, and the plugins check (Tauri app: RawConfig.svelte).

use eframe::egui;
use serde_json::Value;

use super::App;

pub const RECOMMENDED_PLUGINS: [&str; 6] = [
    "pro-xy-header-replace",
    "pro-xy-cookie-replace",
    "pro-xy-url-replace",
    "pro-xy-ws-api",
    "pro-xy-delay",
    "pro-xy-auto-responder",
];

#[derive(Default)]
pub struct RawState {
    /// Rule problems of the text on screen, kept while it doesn't change.
    problems: Option<(String, Vec<String>)>,
    text: String,
    base: String,
    confirming: Option<Confirm>,
    restart_after: bool,
    plugins_open: bool,
}

struct Confirm {
    next: Value,
    plugins_changed: bool,
    port_changed: bool,
    lines: Vec<(char, String)>,
}

fn format(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

fn parse(text: &str) -> Result<Value, String> {
    match serde_json::from_str::<Value>(text) {
        Ok(v @ Value::Object(_)) => Ok(v),
        Ok(_) => Err("The config must be a JSON object ({ … }).".into()),
        Err(e) => Err(format!("Invalid JSON: {e}")),
    }
}

/// Line diff with unchanged stretches far from a change folded away. Gives up on finding
/// the smallest diff after a second (large bodies), which still gives a correct diff.
pub(super) fn diff_lines(before: &str, after: &str) -> Vec<(char, String)> {
    let diff = similar::TextDiff::configure()
        .timeout(std::time::Duration::from_secs(1))
        .diff_lines(before, after);
    let all: Vec<(char, String)> = diff
        .iter_all_changes()
        .map(|c| {
            let tag = match c.tag() {
                similar::ChangeTag::Delete => '-',
                similar::ChangeTag::Insert => '+',
                similar::ChangeTag::Equal => ' ',
            };
            (tag, c.value().trim_end_matches('\n').to_owned())
        })
        .collect();
    let keep: Vec<bool> = (0..all.len())
        .map(|i| {
            all[i.saturating_sub(3)..(i + 4).min(all.len())]
                .iter()
                .any(|(t, _)| *t != ' ')
        })
        .collect();
    let mut out = Vec::new();
    let mut folded = 0;
    for (i, line) in all.into_iter().enumerate() {
        if keep[i] {
            if folded > 0 {
                out.push((
                    '…',
                    format!(
                        "{folded} unchanged {}",
                        if folded == 1 { "line" } else { "lines" }
                    ),
                ));
                folded = 0;
            }
            out.push(line);
        } else {
            folded += 1;
        }
    }
    if folded > 0 {
        out.push((
            '…',
            format!(
                "{folded} unchanged {}",
                if folded == 1 { "line" } else { "lines" }
            ),
        ));
    }
    out
}

/// One line per rule problem: "pro-xy-delay rule 2: …".
fn rule_problem_lines(v: &Value) -> Vec<String> {
    pro_xy::plugins::check::problems(v)
        .into_iter()
        .map(|p| match p.rule {
            Some(i) => format!("{} rule {}: {}.", p.plugin, i + 1, p.message),
            None => format!("{}: {}.", p.plugin, p.message),
        })
        .collect()
}

fn plugins_of(v: &Value) -> Vec<String> {
    v.get("plugins")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| p.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let config = match app.config() {
        Ok(Some(c)) => c,
        Ok(None) => {
            ui.weak(
                "There is no ~/.pro-xyrc.json yet. Start the proxy to create the default config.",
            );
            return;
        }
        Err(e) => {
            ui.colored_label(egui::Color32::from_rgb(214, 69, 69), &e);
            return;
        }
    };
    let latest = format(config.value());
    let dirty = app.raw.text != app.raw.base;
    if !dirty && latest != app.raw.base {
        app.raw.text = latest.clone();
        app.raw.base = latest.clone();
    }
    let outside = dirty && latest != app.raw.base;
    let parsed = parse(&app.raw.text);
    let plugins = plugins_of(config.value());
    let plugins_json = serde_json::to_string(&plugins).unwrap_or_default();
    let plugins_off = plugins != RECOMMENDED_PLUGINS && app.settings.kept_plugins != plugins_json;
    let warn = egui::Color32::from_rgb(214, 158, 46);

    if plugins_off {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(warn, "The plugins in this config differ from the recommended list, so some features may not work.");
            if ui.link("Compare…").clicked() {
                app.raw.plugins_open = true;
            }
        });
    }
    if outside {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(warn, "The config changed outside this editor.");
            if ui.link("Load it").clicked() {
                app.raw.text = latest.clone();
                app.raw.base = latest.clone();
            }
            ui.label("(drops your edits), or save to overwrite it.");
        });
    }
    let save_key = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
    // The plugins' rules, checked as you type (pro_xy::plugins::check).
    if let Ok(v) = &parsed
        && app
            .raw
            .problems
            .as_ref()
            .is_none_or(|(t, _)| *t != app.raw.text)
    {
        app.raw.problems = Some((app.raw.text.clone(), rule_problem_lines(v)));
    }
    let problems = match &parsed {
        Ok(_) => app
            .raw
            .problems
            .as_ref()
            .map(|(_, p)| p.clone())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    // One row per problem (cut to the width, whole on hover), at most 3, so the buttons
    // below always keep their place.
    let shown = problems.len().min(3);
    let row = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
    let bar_height = 34.0 + row * (shown + usize::from(problems.len() > shown)) as f32;
    egui::ScrollArea::vertical()
        .id_salt("raw-config")
        .max_height(ui.available_height() - bar_height)
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut app.raw.text)
                    .code_editor()
                    .desired_width(f32::INFINITY)
                    .desired_rows(30),
            )
            .accessible_name("Config (JSON)");
        });
    for line in &problems[..shown] {
        ui.add(egui::Label::new(egui::RichText::new(format!("⚠ {line}")).color(warn)).truncate())
            .on_hover_text(line);
    }
    if problems.len() > shown {
        let rest: Vec<&str> = problems[shown..].iter().map(String::as_str).collect();
        ui.colored_label(
            warn,
            format!("…and {} more (hover to see them)", problems.len() - shown),
        )
        .on_hover_text(rest.join("\n"));
    }
    ui.horizontal(|ui| {
        let can_save = dirty && parsed.is_ok();
        if ui
            .add_enabled(can_save, egui::Button::new("Save…"))
            .on_hover_text("Ctrl+S")
            .clicked()
            || (save_key && can_save)
        {
            let next = parsed.clone().expect("INFALLIBLE: can_save checked it");
            if format(&next) == latest {
                app.flash("No changes to save.");
                app.raw.text = latest.clone();
                app.raw.base = latest.clone();
            } else {
                app.raw.restart_after = true;
                app.raw.confirming = Some(Confirm {
                    plugins_changed: plugins_of(&next) != plugins,
                    port_changed: next.get("port") != config.value().get("port"),
                    lines: diff_lines(&latest, &format(&next)),
                    next,
                });
            }
        }
        if ui.add_enabled(dirty, egui::Button::new("Reset")).clicked() {
            app.raw.text = latest.clone();
            app.raw.base = latest.clone();
        }
        if ui
            .add_enabled(parsed.is_ok(), egui::Button::new("Format"))
            .clicked()
            && let Ok(v) = &parsed
        {
            app.raw.text = format(v);
        }
        if ui
            .button("Load default")
            .on_hover_text("Replace the text with the default config (not saved until you save)")
            .clicked()
        {
            app.raw.text = format(&pro_xy::config::default_config());
        }
        match &parsed {
            Err(e) => {
                ui.colored_label(egui::Color32::from_rgb(214, 69, 69), e);
            }
            Ok(_) if dirty => {
                ui.weak("Unsaved changes");
            }
            Ok(_) => {}
        }
    });
}

pub fn dialogs(app: &mut App, ctx: &egui::Context) {
    if app.raw.confirming.is_some() {
        let mut action = None;
        let modal = egui::Modal::new(egui::Id::unique("save-config")).show(ctx, |ui| {
            let c = app
                .raw
                .confirming
                .as_ref()
                .expect("INFALLIBLE: checked above");
            ui.set_width(720.0);
            ui.heading("Save these changes?");
            if c.plugins_changed {
                ui.colored_label(
                    egui::Color32::from_rgb(214, 158, 46),
                    "Plugins changed. pro-xy loads plugins only when it starts.",
                );
                ui.checkbox(&mut app.raw.restart_after, "Restart the proxy after saving");
            }
            if c.port_changed {
                ui.label("The port changed: the proxy moves to the new port.");
            }
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .show(ui, |ui| {
                    for (tag, text) in &c.lines {
                        let (color, prefix) = match tag {
                            '+' => (egui::Color32::from_rgb(31, 157, 85), "+ "),
                            '-' => (egui::Color32::from_rgb(214, 69, 69), "− "),
                            '…' => (ui.visuals().weak_text_color(), "⋯ "),
                            _ => (ui.visuals().text_color(), "  "),
                        };
                        ui.label(
                            egui::RichText::new(format!("{prefix}{text}"))
                                .monospace()
                                .color(color),
                        );
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    action = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    action = Some(false);
                }
            });
        });
        if modal.should_close() && action.is_none() {
            action = Some(false);
        }
        match action {
            Some(true) => {
                let c = app
                    .raw
                    .confirming
                    .take()
                    .expect("INFALLIBLE: checked above");
                match app.set_config(c.next.clone()) {
                    Ok(()) => {
                        app.raw.text = format(&c.next);
                        app.raw.base = app.raw.text.clone();
                        app.flash("Config saved.");
                        if c.plugins_changed && app.raw.restart_after {
                            app.restart_for_plugins();
                        }
                    }
                    Err(e) => app.flash(format!("Not saved: {e}")),
                }
            }
            Some(false) => app.raw.confirming = None,
            None => {}
        }
    }

    if app.raw.plugins_open {
        let current = app
            .control
            .config()
            .ok()
            .flatten()
            .map(|c| plugins_of(c.value()))
            .unwrap_or_default();
        let mut action = None;
        let modal = egui::Modal::new(egui::Id::unique("plugins")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading("Plugins");
            ui.label("pro-xy-ui expects these plugins, in this order. A different list may come from an older version.");
            ui.columns(2, |cols| {
                cols[0].strong("Recommended");
                for p in RECOMMENDED_PLUGINS {
                    let missing = !current.iter().any(|c| c == p);
                    cols[0].label(egui::RichText::new(p).monospace().color(if missing { egui::Color32::from_rgb(214, 69, 69) } else { cols[0].visuals().text_color() }));
                }
                cols[1].strong("In your config");
                for p in &current {
                    cols[1].label(egui::RichText::new(p).monospace());
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Use recommended and restart").clicked() {
                    action = Some(true);
                }
                if ui.button("Keep mine").clicked() {
                    action = Some(false);
                }
            });
        });
        if modal.should_close() && action.is_none() {
            app.raw.plugins_open = false;
        }
        match action {
            Some(true) => {
                app.raw.plugins_open = false;
                if let Ok(Some(c)) = app.config() {
                    let mut v = c.value().clone();
                    v["plugins"] = serde_json::json!(RECOMMENDED_PLUGINS);
                    match app.set_config(v) {
                        Ok(()) => app.restart_for_plugins(),
                        Err(e) => app.flash(format!("Not saved: {e}")),
                    }
                }
            }
            Some(false) => {
                app.raw.plugins_open = false;
                app.settings.kept_plugins = serde_json::to_string(&current).unwrap_or_default();
                app.save_settings();
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_rule_problems_by_plugin_and_rule() {
        let v = serde_json::json!({
            "pro-xy-delay": {"rules": [{"urlPattern": ".*", "delay": 5}, {"urlPattern": "(", "delay": 5}]},
            "pro-xy-cookie-replace": "off"
        });
        assert_eq!(
            rule_problem_lines(&v),
            [
                "pro-xy-cookie-replace: is not an object ({ … }), so the plugin does nothing.",
                "pro-xy-delay rule 2: \"urlPattern\" is not a valid regular expression (Unbalanced parenthesis), so the rule is skipped."
            ]
        );
    }

    #[test]
    fn diffs_fold_far_from_changes() {
        let before: String = (0..30).map(|i| format!("line {i}\n")).collect();
        let after = before.replace("line 15\n", "line fifteen\n");
        let lines = diff_lines(&before, &after);
        assert_eq!(lines.iter().filter(|(t, _)| *t == '…').count(), 2);
        assert_eq!(
            lines.iter().filter(|(t, _)| *t == '+' || *t == '-').count(),
            2
        );
        assert!(parse("[1]").is_err() && parse("{\"a\":1}").is_ok());
    }
}
