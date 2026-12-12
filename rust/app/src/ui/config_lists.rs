//! URL replace, Auto responder and Delay: switch the section and its rules on and off, add,
//! edit, duplicate, reorder and delete rules (with Undo). Ported from the Tauri app's
//! ConfigList and forms (app/src/lib/config/). Every edit rewrites the whole config through
//! the proxy (pro-xy's setConfig) or, when it isn't running, the file.

use eframe::egui;
use serde_json::{Map, Value};

use super::App;

pub struct Field {
    key: &'static str,
    label: &'static str,
    kind: Kind,
    required: bool,
    hint: &'static str,
    help: &'static str,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Regex,
    Number,
    Method,
    Headers,
}

type ColumnFn = fn(&Map<String, Value>) -> String;

pub struct Spec {
    pub plugin: &'static str,
    items: &'static str,
    title: &'static str,
    label: fn(&Map<String, Value>) -> String,
    columns: &'static [(&'static str, ColumnFn)],
    fields: &'static [Field],
    blank: fn() -> Map<String, Value>,
    order_note: Option<&'static str>,
    file_key: Option<&'static str>,
    /// Section switches beside "enabled": (key, label, hover text).
    options: &'static [(&'static str, &'static str, &'static str)],
}

fn s(item: &Map<String, Value>, k: &str) -> String {
    match item.get(k) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(v)) => v.clone(),
        Some(other) => other.to_string(),
    }
}

pub static URL_REPLACE: Spec = Spec {
    plugin: "pro-xy-url-replace",
    items: "replaces",
    title: "URL replace",
    label: |i| {
        if s(i, "name").is_empty() {
            s(i, "pattern")
        } else {
            s(i, "name")
        }
    },
    columns: &[
        ("Pattern", |i| s(i, "pattern")),
        ("Replacement", |i| s(i, "replacement")),
    ],
    fields: &[
        Field {
            key: "name",
            label: "Name",
            kind: Kind::Text,
            required: false,
            hint: "dev-server",
            help: "Shown in the window title while active.",
        },
        Field {
            key: "pattern",
            label: "Pattern",
            kind: Kind::Regex,
            required: true,
            hint: "//localhost:3000/",
            help: "Regular expression matched against the request URL.",
        },
        Field {
            key: "replacement",
            label: "Replacement",
            kind: Kind::Text,
            required: false,
            hint: "//dev.example.com/",
            help: "May use groups: $1, $2…",
        },
    ],
    blank: || {
        serde_json::json!({"name": "", "pattern": "", "replacement": "", "disabled": false})
            .as_object()
            .cloned()
            .unwrap_or_default()
    },
    order_note: Some("Replaces apply in order, each to the result of the one before."),
    file_key: None,
    options: &[(
        "forwardedHeaders",
        "Send X-Forwarded headers",
        "Replaced requests carry the address the browser asked for as X-Forwarded-Host, \
         -Proto and -Port, so the backend builds its redirects (an OAuth2 login's \
         redirect_uri, say) to that address. Spring Boot reads them with \
         server.forward-headers-strategy=framework.",
    )],
};

pub static DELAY: Spec = Spec {
    plugin: "pro-xy-delay",
    items: "rules",
    title: "Delay",
    label: |i| s(i, "urlPattern"),
    columns: &[("Delay", |i| format!("{} ms", s(i, "delay")))],
    fields: &[
        Field {
            key: "urlPattern",
            label: "URL pattern",
            kind: Kind::Regex,
            required: true,
            hint: ".*",
            help: "Regular expression matched against the request URL (after URL replace).",
        },
        Field {
            key: "delay",
            label: "Delay (ms)",
            kind: Kind::Number,
            required: true,
            hint: "2000",
            help: "When several rules match, their delays add up.",
        },
    ],
    blank: || {
        serde_json::json!({"urlPattern": "", "delay": 1000, "disabled": false})
            .as_object()
            .cloned()
            .unwrap_or_default()
    },
    order_note: None,
    file_key: None,
    options: &[],
};

pub static AUTO_RESPONDER: Spec = Spec {
    plugin: "pro-xy-auto-responder",
    items: "responses",
    title: "Auto responder",
    label: |i| s(i, "urlPattern"),
    columns: &[
        ("Target", |i| s(i, "target")),
        ("Method", |i| {
            if s(i, "method").is_empty() {
                "any".into()
            } else {
                s(i, "method")
            }
        }),
        ("Status", |i| {
            if s(i, "status").is_empty() {
                "200".into()
            } else {
                s(i, "status")
            }
        }),
        ("Headers", |i| {
            i.get("headers")
                .and_then(Value::as_object)
                .map(|h| format!("{} headers", h.len()))
                .unwrap_or_default()
        }),
    ],
    fields: &[
        Field {
            key: "urlPattern",
            label: "URL pattern",
            kind: Kind::Regex,
            required: true,
            hint: "^https://api\\.example\\.com/users$",
            help: "Regular expression matched against the request URL.",
        },
        Field {
            key: "method",
            label: "Method",
            kind: Kind::Method,
            required: false,
            hint: "any",
            help: "Empty matches any method.",
        },
        Field {
            key: "status",
            label: "Status",
            kind: Kind::Number,
            required: false,
            hint: "200",
            help: "",
        },
        Field {
            key: "target",
            label: "Response file",
            kind: Kind::Text,
            required: true,
            hint: "users.json",
            help: "Absolute path, or relative to ~/.auto-respond.",
        },
        Field {
            key: "headers",
            label: "Headers (JSON)",
            kind: Kind::Headers,
            required: false,
            hint: "{\"content-type\": \"application/json\"}",
            help: "",
        },
    ],
    blank: || {
        serde_json::json!({"urlPattern": "", "method": "", "status": 200, "target": "", "disabled": false}).as_object().cloned().unwrap_or_default()
    },
    order_note: Some("The first matching response wins."),
    file_key: Some("target"),
    options: &[],
};

type Warnings = Vec<Vec<(Option<&'static str>, String)>>;

#[derive(Default)]
pub struct ListsState {
    editing: Option<Editing>,
    undo: Option<(&'static str, String, Value, usize)>,
    /// The rules' warnings, kept while the rules don't change (refreshed every 2 s, for
    /// response files created or deleted elsewhere).
    warnings: Option<(String, std::time::Instant, Warnings)>,
}

struct Editing {
    spec: &'static Spec,
    index: Option<usize>,
    original: Map<String, Value>,
    values: Vec<String>,
    tried: bool,
}

/// Form values for an item.
fn to_form(spec: &Spec, item: &Map<String, Value>) -> Vec<String> {
    spec.fields
        .iter()
        .map(|f| match (f.kind, item.get(f.key)) {
            (Kind::Headers, Some(v @ Value::Object(_))) => {
                serde_json::to_string_pretty(v).unwrap_or_default()
            }
            (_, _) => s(item, f.key),
        })
        .collect()
}

/// The item from form values, keeping keys the form doesn't edit; errors by field.
fn from_form(
    spec: &Spec,
    values: &[String],
    original: &Map<String, Value>,
) -> (Map<String, Value>, Vec<Option<String>>) {
    let mut item = original.clone();
    let mut errors = vec![None; spec.fields.len()];
    for (n, f) in spec.fields.iter().enumerate() {
        let raw = values[n].trim();
        if raw.is_empty() {
            if f.required {
                errors[n] = Some("Required".into());
            }
            item.remove(f.key);
            continue;
        }
        match f.kind {
            Kind::Regex => {
                // The proxy's own engine, so the form accepts exactly what the plugins run.
                if let Err(e) = pro_xy::jsregex::JsRegex::new(raw) {
                    errors[n] = Some(format!("Not a valid regular expression: {e}"));
                }
                item.insert(f.key.into(), raw.into());
            }
            Kind::Number => match raw.parse::<u64>() {
                Ok(v) => {
                    item.insert(f.key.into(), v.into());
                }
                Err(_) => errors[n] = Some("A whole number, 0 or more".into()),
            },
            Kind::Method => {
                item.insert(f.key.into(), raw.to_ascii_uppercase().into());
            }
            Kind::Headers => match serde_json::from_str::<Value>(raw) {
                Ok(v @ Value::Object(_)) => {
                    item.insert(f.key.into(), v);
                }
                Ok(_) => {
                    errors[n] =
                        Some("A JSON object, like {\"content-type\": \"text/plain\"}".into())
                }
                Err(e) => errors[n] = Some(format!("Invalid JSON: {e}")),
            },
            // Patterns and replacements are kept exactly as typed (spaces may matter).
            Kind::Text => {
                item.insert(f.key.into(), values[n].clone().into());
            }
        }
    }
    item.entry("disabled").or_insert(false.into());
    (item, errors)
}

const WARN: egui::Color32 = egui::Color32::from_rgb(214, 158, 46);
const ERROR: egui::Color32 = egui::Color32::from_rgb(214, 69, 69);

/// What the proxy will make of a rule: the plugin's own problems (pro_xy::plugins::check),
/// and for auto responses on this machine, a response file that doesn't exist yet.
fn rule_warnings(
    spec: &Spec,
    item: &Map<String, Value>,
    home: Option<&std::path::Path>,
) -> Vec<(Option<&'static str>, String)> {
    let mut out: Vec<(Option<&'static str>, String)> =
        pro_xy::plugins::check::rule_problems(spec.plugin, &Value::Object(item.clone()))
            .into_iter()
            .map(|p| (p.field, format!("This rule {}.", p.message)))
            .collect();
    if let (Some(home), Some(key)) = (home, spec.file_key)
        && let Some(target) = item
            .get(key)
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
        && !target_path_as_proxy(home, target).exists()
    {
        out.push((
            Some(key),
            format!(
                "No file at {} yet, so the rule is skipped until it exists.",
                target_path_as_proxy(home, target).display()
            ),
        ));
    }
    out
}

/// Where pro-xy-auto-responder reads `target` (file_location in the plugin): absolute, or
/// joined to ~/.auto-respond as written.
fn target_path_as_proxy(home: &std::path::Path, target: &str) -> std::path::PathBuf {
    let p = std::path::Path::new(target);
    if p.is_absolute() {
        p.to_owned()
    } else {
        pro_xy::config::auto_respond_dir(home).join(p)
    }
}

/// Applies `edit` to the section's items of the current config and saves it.
fn edit(
    app: &mut App,
    spec: &Spec,
    change: impl FnOnce(&mut Map<String, Value>, &mut Vec<Value>),
) -> bool {
    let mut config = match app.config() {
        Ok(Some(c)) => c.value().clone(),
        Ok(None) => serde_json::json!({}),
        Err(e) => {
            app.flash(e);
            return false;
        }
    };
    let Some(root) = config.as_object_mut() else {
        return false;
    };
    let section = root
        .entry(spec.plugin)
        .or_insert_with(|| serde_json::json!({"disabled": false}));
    if !section.is_object() {
        *section = serde_json::json!({"disabled": false});
    }
    let section = section
        .as_object_mut()
        .expect("INFALLIBLE: made an object just above");
    let mut items = section
        .get(spec.items)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    change(section, &mut items);
    section.insert(spec.items.into(), Value::Array(items));
    match app.set_config(config) {
        Ok(()) => true,
        Err(e) => {
            app.flash(format!("Not saved: {e}"));
            false
        }
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui, spec: &'static Spec) {
    let config = app.config();
    let config = match config {
        Ok(Some(c)) => c,
        Ok(None) => {
            ui.weak(
                "There is no ~/.pro-xyrc.json yet. Start the proxy to create the default config.",
            );
            return;
        }
        Err(e) => {
            ui.colored_label(egui::Color32::from_rgb(214, 69, 69), e);
            return;
        }
    };
    let section = config.section(spec.plugin).cloned();
    // Response files live on the proxy's machine: open and delete them only here.
    let file_key = spec.file_key.filter(|_| app.is_local());
    let loaded = config.plugins().iter().any(|p| p == spec.plugin);
    let items: Vec<Map<String, Value>> = section
        .as_ref()
        .and_then(|s| s.get(spec.items))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_object().cloned()).collect())
        .unwrap_or_default();
    let section_on = section
        .as_ref()
        .is_some_and(|s| !pro_xy::config::truthy(s.get("disabled")));

    ui.horizontal(|ui| {
        if section.is_some() {
            let mut on = section_on;
            if ui
                .checkbox(
                    &mut on,
                    egui::RichText::new(format!("{} enabled", spec.title)).strong(),
                )
                .changed()
            {
                edit(app, spec, |s, _| {
                    s.insert("disabled".into(), (!on).into());
                });
            }
            ui.weak(format!(
                "{} {}",
                items.len(),
                if items.len() == 1 { "rule" } else { "rules" }
            ));
        } else {
            ui.strong(spec.title);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if section.is_some() && ui.button("Add rule…").clicked() {
                let blank = (spec.blank)();
                app.lists.editing = Some(Editing {
                    spec,
                    index: None,
                    values: to_form(spec, &blank),
                    original: blank,
                    tried: false,
                });
            }
        });
    });
    if section.is_some() && !spec.options.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for &(key, label, help) in spec.options {
                let mut on = section
                    .as_ref()
                    .is_some_and(|s| pro_xy::config::truthy(s.get(key)));
                if ui.checkbox(&mut on, label).on_hover_text(help).changed() {
                    edit(app, spec, |s, _| {
                        s.insert(key.into(), on.into());
                    });
                }
            }
        });
    }
    if !loaded {
        ui.colored_label(WARN, format!("{} is not in the config's \"plugins\", so these rules have no effect. Add it in the Config tab and restart the proxy.", spec.plugin));
    }
    for p in pro_xy::plugins::check::problems(config.value())
        .into_iter()
        .filter(|p| p.plugin == spec.plugin && p.rule.is_none())
    {
        ui.colored_label(
            WARN,
            format!("The \"{}\" section {}.", spec.plugin, p.message),
        );
    }
    let local_home = app.is_local().then(|| app.home.clone());
    let key = format!(
        "{}{}{}",
        spec.plugin,
        local_home.is_some(),
        serde_json::to_string(&items).unwrap_or_default()
    );
    let fresh =
        app.lists.warnings.as_ref().is_some_and(|(k, at, _)| {
            *k == key && at.elapsed() < std::time::Duration::from_secs(2)
        });
    if !fresh {
        let computed = items
            .iter()
            .map(|i| rule_warnings(spec, i, local_home.as_deref()))
            .collect();
        app.lists.warnings = Some((key, std::time::Instant::now(), computed));
    }
    let warnings = app
        .lists
        .warnings
        .as_ref()
        .map(|(_, _, w)| w.clone())
        .unwrap_or_default();
    let flagged = warnings.iter().filter(|w| !w.is_empty()).count();
    if let Some((plugin, label, _, _)) = &app.lists.undo
        && *plugin == spec.plugin
    {
        let label = label.clone();
        ui.horizontal(|ui| {
            ui.label(format!("Deleted “{label}”."));
            if ui.link("Undo").clicked()
                && let Some((_, _, item, index)) = app.lists.undo.take()
            {
                edit(app, spec, |_, items| {
                    items.insert(index.min(items.len()), item)
                });
            }
        });
    }
    if section.is_none() {
        ui.label(format!(
            "The config has no \"{}\" section yet.",
            spec.plugin
        ));
        if ui.button("Add an empty section").clicked() {
            edit(app, spec, |_, _| {});
        }
        return;
    }
    if items.is_empty() {
        ui.weak(if spec.file_key.is_some() { "No rules yet. Use “Add rule…”, or right-click a request in the list and choose “Save as auto response”." } else { "No rules yet. Use “Add rule…”." });
        return;
    }
    if let Some(note) = spec.order_note {
        ui.weak(format!("{note} Right-click a rule to move it."));
    }
    if flagged > 0 {
        ui.colored_label(
            WARN,
            format!(
                "⚠ {flagged} {} may not work as meant: hover the mark for why.",
                if flagged == 1 { "rule" } else { "rules" }
            ),
        );
    }
    ui.separator();

    let mut action: Option<(usize, &str)> = None;
    egui::ScrollArea::both()
        .id_salt(spec.plugin)
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Grid::new(spec.plugin)
                .striped(true)
                .num_columns(spec.columns.len() + 2)
                .show(ui, |ui| {
                    ui.label("");
                    ui.strong("Rule");
                    for (name, _) in spec.columns {
                        ui.strong(*name);
                    }
                    ui.end_row();
                    for (index, item) in items.iter().enumerate() {
                        let menu = |ui: &mut egui::Ui, action: &mut Option<(usize, &str)>| {
                            let mut item_btn =
                                |ui: &mut egui::Ui,
                                 label: &str,
                                 enabled: bool,
                                 what: &'static str| {
                                    if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                                        *action = Some((index, what));
                                        ui.close();
                                    }
                                };
                            item_btn(ui, "Edit…", true, "edit");
                            item_btn(ui, "Duplicate", true, "duplicate");
                            if spec.order_note.is_some() {
                                item_btn(ui, "Move up", index > 0, "up");
                                item_btn(ui, "Move down", index + 1 < items.len(), "down");
                            }
                            if let Some(k) = file_key
                                && item
                                    .get(k)
                                    .and_then(Value::as_str)
                                    .is_some_and(|t| !t.is_empty())
                            {
                                ui.separator();
                                item_btn(ui, "Open response file", true, "open");
                            }
                            ui.separator();
                            item_btn(ui, "Delete", true, "delete");
                            if file_key.is_some() {
                                item_btn(ui, "Delete with response file", true, "delete-file");
                            }
                        };
                        // First in the row, so it stays in view when the columns are wide.
                        let button = ui
                            .horizontal(|ui| {
                                let button = ui.button("…").on_hover_text("Edit, move or delete");
                                if !warnings[index].is_empty() {
                                    let why: Vec<&str> =
                                        warnings[index].iter().map(|(_, m)| m.as_str()).collect();
                                    ui.colored_label(WARN, "⚠").on_hover_text(why.join("\n"));
                                }
                                button
                            })
                            .inner;
                        egui::Popup::menu(&button).show(|ui| menu(ui, &mut action));
                        let mut on = !pro_xy::config::truthy(item.get("disabled"));
                        let label = (spec.label)(item);
                        let label = if label.is_empty() {
                            "(unnamed)".to_owned()
                        } else {
                            label
                        };
                        let text = egui::RichText::new(&label).monospace();
                        let text = if section_on && on { text } else { text.weak() };
                        let r = ui.add_enabled(section_on, egui::Checkbox::new(&mut on, text));
                        if r.changed() {
                            action = Some((index, if on { "on" } else { "off" }));
                        }
                        for (name, value) in spec.columns {
                            let v = value(item);
                            if file_key.is_some() && *name == "Target" && !v.is_empty() {
                                if ui
                                    .link(egui::RichText::new(&v).monospace())
                                    .on_hover_text("Open in the system editor")
                                    .clicked()
                                {
                                    action = Some((index, "open"));
                                }
                            } else {
                                let hover = if *name == "Headers" {
                                    item.get("headers")
                                        .map(|h| {
                                            serde_json::to_string_pretty(h).unwrap_or_default()
                                        })
                                        .unwrap_or_default()
                                } else {
                                    v.clone()
                                };
                                ui.add(
                                    egui::Label::new(egui::RichText::new(&v).monospace())
                                        .truncate(),
                                )
                                .on_hover_text(hover);
                            }
                        }
                        r.context_menu(|ui| menu(ui, &mut action));
                        ui.end_row();
                    }
                });
        });

    let Some((index, what)) = action else { return };
    let item = items[index].clone();
    let home = app.home.clone();
    match what {
        "on" | "off" => {
            let off = what == "off";
            edit(app, spec, |_, items| {
                if let Some(Value::Object(o)) = items.get_mut(index) {
                    o.insert("disabled".into(), off.into());
                }
            });
        }
        "edit" => {
            app.lists.editing = Some(Editing {
                spec,
                index: Some(index),
                values: to_form(spec, &item),
                original: item,
                tried: false,
            })
        }
        "duplicate" => {
            edit(app, spec, |_, items| {
                items.insert(index + 1, Value::Object(item.clone()))
            });
        }
        "up" | "down" => {
            let to = if what == "up" { index - 1 } else { index + 1 };
            edit(app, spec, |_, items| items.swap(index, to));
        }
        "open" => {
            let target = s(&item, "target");
            let path = target_path(&home, &target);
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if !path.exists() {
                let _ = std::fs::write(&path, "");
            }
            if let Err(e) = super::open_in_system(&path) {
                app.flash(e);
            }
        }
        "delete" | "delete-file"
            if edit(app, spec, |_, items| {
                items.remove(index);
            }) =>
        {
            app.lists.undo = Some((
                spec.plugin,
                (spec.label)(&item),
                Value::Object(item.clone()),
                index,
            ));
            if what == "delete-file" {
                let target = s(&item, "target");
                let dir = pro_xy::config::auto_respond_dir(&home);
                let path = target_path(&home, &target);
                let note = if !path.starts_with(&dir) {
                    format!(
                        "{} is outside ~/.auto-respond; delete it yourself if you want it gone.",
                        path.display()
                    )
                } else {
                    match std::fs::remove_file(&path) {
                        Ok(()) => format!("Deleted the file {target}."),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            format!("There was no file {target}.")
                        }
                        Err(e) => format!("{}: {e}", path.display()),
                    }
                };
                app.flash(note);
            }
        }
        _ => {}
    }
}

/// Where pro-xy-auto-responder looks for `target`; relative paths may not climb out.
fn target_path(home: &std::path::Path, target: &str) -> std::path::PathBuf {
    let p = std::path::Path::new(target);
    if p.is_absolute() {
        return p.to_owned();
    }
    let clean: std::path::PathBuf = p
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .collect();
    pro_xy::config::auto_respond_dir(home).join(clean)
}

/// The add/edit form, as a modal.
pub fn dialogs(app: &mut App, ctx: &egui::Context) {
    let local_home = app.is_local().then(|| app.home.clone());
    let Some(editing) = app.lists.editing.as_mut() else {
        return;
    };
    let spec = editing.spec;
    let (item, errors) = from_form(spec, &editing.values, &editing.original);
    let warnings = rule_warnings(spec, &item, local_home.as_deref());
    let mut close = false;
    let mut save = false;
    let modal = egui::Modal::new(egui::Id::unique("rule-form")).show(ctx, |ui| {
        ui.set_width(480.0);
        ui.heading(format!(
            "{} rule: {}",
            if editing.index.is_none() {
                "Add"
            } else {
                "Edit"
            },
            spec.title
        ));
        ui.add_space(6.0);
        for (n, f) in spec.fields.iter().enumerate() {
            let label = ui.label(
                egui::RichText::new(if f.required {
                    f.label.to_owned()
                } else {
                    format!("{} (optional)", f.label)
                })
                .strong(),
            );
            let edit = if f.kind == Kind::Headers {
                egui::TextEdit::multiline(&mut editing.values[n])
                    .code_editor()
                    .desired_rows(4)
            } else {
                egui::TextEdit::singleline(&mut editing.values[n]).font(egui::TextStyle::Monospace)
            };
            let r = ui
                .add(edit.hint_text(f.hint).desired_width(f32::INFINITY))
                .labelled_by(label.id);
            if n == 0
                && editing.index.is_none()
                && !editing.tried
                && ui.memory(|m| m.focused().is_none())
            {
                r.request_focus();
            }
            // Errors show as you type; "Required" waits for Save, so a new form starts calm.
            let typed = !editing.values[n].trim().is_empty();
            let warning = warnings
                .iter()
                .find(|(field, _)| *field == Some(f.key))
                .map(|(_, m)| m);
            match (&errors[n], editing.tried || typed, warning) {
                (Some(e), true, _) => {
                    ui.colored_label(ERROR, e);
                }
                (None, _, Some(w)) => {
                    ui.colored_label(WARN, format!("⚠ {w}"));
                }
                _ if !f.help.is_empty() => {
                    ui.weak(f.help);
                }
                _ => {}
            }
            ui.add_space(4.0);
        }
        // Problems of the rule as a whole (not of one field), like a header rule that is
        // set for neither the request nor the response.
        for (_, w) in warnings.iter().filter(|(field, _)| field.is_none()) {
            ui.colored_label(WARN, format!("⚠ {w}"));
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui
                .button(if editing.index.is_none() {
                    "Add"
                } else {
                    "Save"
                })
                .clicked()
                || ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift)
            {
                editing.tried = true;
                save = errors.iter().all(Option::is_none);
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    });
    if modal.should_close() {
        close = true;
    }
    if save {
        let index = editing.index;
        app.lists.editing = None;
        edit(app, spec, |_, items| match index {
            Some(i) if i < items.len() => items[i] = Value::Object(item),
            _ => items.push(Value::Object(item)),
        });
    } else if close {
        app.lists.editing = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms_round_trip_and_validate() {
        let item = serde_json::json!({"urlPattern": "^x$", "method": "get", "status": 201, "target": "f.json", "headers": {"a": "b"}, "contentType": "text/plain", "disabled": true});
        let item = item.as_object().unwrap().clone();
        let values = to_form(&AUTO_RESPONDER, &item);
        let (back, errors) = from_form(&AUTO_RESPONDER, &values, &item);
        assert!(errors.iter().all(Option::is_none));
        assert_eq!(back.get("method"), Some(&Value::from("GET")));
        assert_eq!(back.get("contentType"), item.get("contentType"));
        let bad = vec!["(".into(), "".into(), "abc".into(), "".into(), "[1]".into()];
        let (_, errors) = from_form(&AUTO_RESPONDER, &bad, &Map::new());
        assert_eq!(errors.iter().filter(|e| e.is_some()).count(), 4);
    }

    #[test]
    fn warns_like_the_proxy_and_about_missing_response_files() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".auto-respond")).unwrap();
        std::fs::write(home.path().join(".auto-respond/here.json"), "{}").unwrap();
        let item = |v: Value| v.as_object().unwrap().clone();
        let ok = item(serde_json::json!({"urlPattern": "/x", "target": "here.json"}));
        assert_eq!(rule_warnings(&AUTO_RESPONDER, &ok, Some(home.path())), []);
        let missing = item(serde_json::json!({"urlPattern": "/x", "target": "gone.json"}));
        let w = rule_warnings(&AUTO_RESPONDER, &missing, Some(home.path()));
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].0, Some("target"));
        assert!(w[0].1.contains("gone.json"), "{w:?}");
        // On a remote proxy the files are on its machine: not checked here.
        assert_eq!(rule_warnings(&AUTO_RESPONDER, &missing, None), []);
        let slow = item(serde_json::json!({"urlPattern": ".*", "delay": 0}));
        assert_eq!(
            rule_warnings(&DELAY, &slow, None)[0].1,
            "This rule \"delay\" is not a number of milliseconds above 0, so it adds no delay."
        );
    }

    #[test]
    fn the_form_checks_patterns_with_the_proxys_engine() {
        // regress accepts lookbehind and named groups; so does the proxy's JsRegex. A
        // pattern the proxy rejects is an error in the form too.
        let values = |p: &str| vec![p.to_owned(), "1000".to_owned()];
        let (_, ok) = from_form(&DELAY, &values("(?<=/api)/v(?<n>\\d)"), &Map::new());
        assert_eq!(ok, [None, None]);
        let (_, bad) = from_form(&DELAY, &values("(["), &Map::new());
        assert!(
            bad[0]
                .as_deref()
                .unwrap()
                .starts_with("Not a valid regular expression")
        );
    }

    #[test]
    fn targets_stay_in_the_folder() {
        let home = std::path::Path::new("/home/u");
        assert_eq!(
            target_path(home, "a/b.json"),
            std::path::Path::new("/home/u/.auto-respond/a/b.json")
        );
        assert_eq!(
            target_path(home, "../../etc/passwd"),
            std::path::Path::new("/home/u/.auto-respond/etc/passwd")
        );
        assert_eq!(target_path(home, "/tmp/x"), std::path::Path::new("/tmp/x"));
    }
}
