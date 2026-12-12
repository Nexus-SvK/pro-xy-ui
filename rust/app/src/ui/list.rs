//! The request list: filters and limits on top, then a table that lays out only the rows
//! in view (10,000 rows scroll as fast as 10).

use eframe::egui;
use egui_extras::{Column, TableBuilder};

use super::App;
use crate::settings::{COLUMNS, StatusFilter};
use crate::store::{BodyState, Exchange, header};

#[derive(Default)]
pub struct ListState {
    filter: Option<Filter>,
    filtered: Vec<usize>,
    filtered_key: (u64, String, bool, StatusFilter, String, String),
    pub held_version: u64,
    scroll_to: Option<usize>,
    /// Text to find in URLs, headers and bodies (not saved: a search is for now).
    pub search: String,
    /// The search the cache below is for, and whether each finished request (by seq)
    /// matches it: finished requests don't change, so they are searched once.
    search_cache: SearchCache,
}

/// The list's filters: the URL (a JavaScript regular expression, as in the Tauri app),
/// "replaced only", the status and the method.
pub struct Filter {
    pattern: Option<regress::Regex>,
    pub error: Option<String>,
    replaced_only: bool,
    status: StatusFilter,
    method: String,
}

impl ListState {
    /// The positions of the rows on view, after the filters and search.
    #[cfg(test)]
    pub fn visible(&self) -> &[usize] {
        &self.filtered
    }

    /// The newest request the list shows (after the filters and search).
    pub fn last_visible_seq(&self, store: &crate::store::Store) -> Option<u64> {
        self.filtered
            .last()
            .and_then(|&i| store.rows().get(i))
            .map(|ex| ex.seq)
    }
}

impl Filter {
    pub fn new(pattern: &str, replaced_only: bool, status: StatusFilter, method: &str) -> Self {
        let (pattern, error) = if pattern.trim().is_empty() {
            (None, None)
        } else {
            match regress::Regex::new(pattern) {
                Ok(re) => (Some(re), None),
                Err(e) => (None, Some(e.to_string())),
            }
        };
        Self {
            pattern,
            error,
            replaced_only,
            status,
            method: method.to_owned(),
        }
    }

    /// Matches the URL, or the original URL of a replaced request.
    pub fn matches(&self, ex: &Exchange) -> bool {
        if self.replaced_only && ex.orig_url.is_none() {
            return false;
        }
        if !self.status.matches(ex.status) {
            return false;
        }
        if !self.method.is_empty() && ex.method != self.method {
            return false;
        }
        match &self.pattern {
            None => true,
            Some(re) => {
                re.find(&ex.url).is_some()
                    || ex.orig_url.as_deref().is_some_and(|u| re.find(u).is_some())
            }
        }
    }
}

type SearchCache = (String, std::collections::HashMap<u64, bool>);

/// The positions of the rows that pass `filter` and contain `search`. A finished request's
/// search result is kept in `cache`, so new traffic doesn't search every body again.
fn visible_rows(
    rows: &std::collections::VecDeque<Exchange>,
    filter: &Filter,
    search: &str,
    cache: &mut SearchCache,
) -> Vec<usize> {
    let term = crate::search::Term::new(search);
    if cache.0 != search {
        *cache = (search.to_owned(), Default::default());
    }
    if cache.1.len() > 2 * rows.len() + 100 {
        let kept: std::collections::HashSet<u64> = rows.iter().map(|ex| ex.seq).collect();
        cache.1.retain(|seq, _| kept.contains(seq));
    }
    let mut found = |ex: &Exchange| match &term {
        None => true,
        Some(t) if ex.req.state == BodyState::Done && ex.res.state == BodyState::Done => {
            *cache.1.entry(ex.seq).or_insert_with(|| t.in_exchange(ex))
        }
        Some(t) => t.in_exchange(ex),
    };
    rows.iter()
        .enumerate()
        .filter(|(_, ex)| filter.matches(ex) && found(ex))
        .map(|(i, _)| i)
        .collect()
}

/// What a click or a menu asked for; applied after the table is drawn.
pub enum Action {
    Select(u64),
    Copy(&'static str, String),
    SaveAutoResponse(u64),
    Compose(u64),
    Replay(u64),
    /// Keep this request to compare another with.
    MarkCompare(u64),
    /// Compare the marked request with this one.
    CompareWith(u64),
}

pub fn format_bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1024.0;
    for unit in ["KB", "MB", "GB"] {
        if v < 1024.0 || unit == "GB" {
            return if v < 10.0 {
                format!("{v:.1} {unit}")
            } else {
                format!("{v:.0} {unit}")
            };
        }
        v /= 1024.0;
    }
    unreachable!("INFALLIBLE: the loop returns at GB")
}

/// Icons for what the plugins did, with their explanations.
pub fn flags(ex: &Exchange) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Some(orig) = &ex.orig_url {
        out.push(("🔀", format!("Replaced: {orig}")));
    }
    if let Some(d) = header(&ex.res_headers, "x-pro-xy-delay")
        .or_else(|| header(&ex.req_headers, "x-pro-xy-delay"))
    {
        out.push(("🕑", format!("Delayed: {d} ms")));
    }
    if let Some(a) = header(&ex.res_headers, "x-pro-xy-auto-response") {
        out.push(("↩", format!("Auto responded: {a}")));
    }
    if let Some(file) = &ex.imported {
        out.push(("📥", format!("Imported from {file}")));
    }
    if ex.res.cut || ex.req.cut {
        out.push(("✂", "Body cut: only its start is shown".to_owned()));
    }
    out
}

fn cell(ex: &Exchange, column: usize) -> String {
    match column {
        0 => ex.method.clone(),
        1 => match (ex.status, &ex.imported) {
            (Some(s), _) => s.to_string(),
            (None, Some(_)) => "none".to_owned(),
            (None, None) => "…".to_owned(),
        },
        2 => ex.host.clone(),
        3 => ex.path.clone(),
        4 => ex.content_type.clone(),
        5 => {
            if ex.res.state == BodyState::Done {
                format_bytes(ex.res.bytes)
            } else {
                String::new()
            }
        }
        6 => ex
            .finished
            .map(|f| format!("{} ms", f.duration_since(ex.started).as_millis()))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// The text versions for the copy menu, in the legacy app's format.
pub fn request_head(ex: &Exchange) -> String {
    let mut s = format!("{} {}", ex.method, ex.url);
    for (k, v) in &ex.req_headers {
        s.push_str(&format!("\n{k}: {v}"));
    }
    s
}

pub fn response_head(ex: &Exchange) -> String {
    let Some(status) = ex.status else {
        return String::new();
    };
    let mut s = status_line(status);
    for (k, v) in &ex.res_headers {
        s.push_str(&format!("\n{k}: {v}"));
    }
    s
}

pub fn status_line(status: u16) -> String {
    match reason(status) {
        Some(text) => format!("{status} {text}"),
        None => status.to_string(),
    }
}

/// Status texts as Node writes them.
pub fn reason(status: u16) -> Option<&'static str> {
    Some(match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a Teapot",
        422 => "Unprocessable Entity",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        _ => return None,
    })
}

pub fn body_text(body: &crate::store::Body) -> String {
    if body.state != BodyState::Done {
        return String::new();
    }
    match &body.text {
        Some(t) => t.to_string(),
        None => format!("(binary, {} bytes)", body.bytes),
    }
}

/// Request and response, as the legacy "Copy request & response".
pub fn exchange_text(ex: &Exchange) -> String {
    format!(
        "{}\n\n{}\n\n{}\n\n{}",
        request_head(ex),
        body_text(&ex.req),
        response_head(ex),
        body_text(&ex.res)
    )
}

/// The row menu (also the inspector's): copy, and the actions on a captured request.
pub fn row_menu(
    ui: &mut egui::Ui,
    ex: &Exchange,
    desktop_ok: bool,
    local: bool,
    marked: Option<u64>,
    actions: &mut Vec<Action>,
) {
    let done = ex.res.state == BodyState::Done;
    let mut item = |ui: &mut egui::Ui,
                    label: &str,
                    enabled: bool,
                    action: &dyn Fn() -> Action,
                    why: Option<&str>| {
        let r = ui.add_enabled(enabled, egui::Button::new(label));
        let r = match why {
            Some(w) if !enabled => r.on_disabled_hover_text(w),
            _ => r,
        };
        if r.clicked() {
            actions.push(action());
            ui.close();
        }
    };
    item(
        ui,
        "Copy URL",
        true,
        &|| Action::Copy("URL", ex.url.clone()),
        None,
    );
    if let Some(orig) = &ex.orig_url {
        item(
            ui,
            "Copy original URL",
            true,
            &|| Action::Copy("original URL", orig.clone()),
            None,
        );
    }
    let curl_why = crate::export::cannot_curl(ex);
    item(
        ui,
        "Copy as curl",
        curl_why.is_none(),
        &|| Action::Copy("curl command", crate::export::curl(ex)),
        curl_why,
    );
    item(
        ui,
        "Copy request & response",
        done,
        &|| Action::Copy("request & response", exchange_text(ex)),
        Some("The response hasn't finished yet."),
    );
    item(
        ui,
        "Copy request body",
        ex.req.state == BodyState::Done,
        &|| Action::Copy("request body", body_text(&ex.req)),
        None,
    );
    item(
        ui,
        "Copy response body",
        done,
        &|| Action::Copy("response body", body_text(&ex.res)),
        Some("The response hasn't finished yet."),
    );
    ui.separator();
    let save_why = crate::compose::cannot_save_auto(ex).or_else(|| {
        (!local).then(|| {
            "Only for this machine's proxy: the file goes into its ~/.auto-respond.".to_owned()
        })
    });
    item(
        ui,
        "Save as auto response",
        save_why.is_none(),
        &|| Action::SaveAutoResponse(ex.seq),
        save_why.as_deref(),
    );
    item(
        ui,
        "Compose",
        ex.req.state == BodyState::Done,
        &|| Action::Compose(ex.seq),
        None,
    );
    let replay_why = crate::compose::cannot_replay(ex)
        .or_else(|| (!desktop_ok).then(|| "The proxy isn't running.".to_owned()));
    item(
        ui,
        "Replay",
        replay_why.is_none(),
        &|| Action::Replay(ex.seq),
        replay_why.as_deref(),
    );
    ui.separator();
    let unfinished = (!done).then_some("The response hasn't finished yet.");
    match marked {
        Some(seq) if seq == ex.seq => {
            ui.weak("Marked for comparison");
        }
        Some(_) => {
            item(
                ui,
                "Compare with marked request",
                done,
                &|| Action::CompareWith(ex.seq),
                unfinished,
            );
        }
        None => {}
    }
    if marked != Some(ex.seq) {
        item(
            ui,
            if marked.is_some() {
                "Mark this one instead"
            } else {
                "Mark for comparison"
            },
            done,
            &|| Action::MarkCompare(ex.seq),
            unfinished,
        );
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    toolbar(app, ui);
    ui.separator();

    // The filtered rows, recomputed only when the rows or the filter change.
    let key = (
        app.store.version,
        app.settings.url_pattern.clone(),
        app.settings.replaced_only,
        app.settings.status_filter,
        app.settings.method_filter.clone(),
        app.list.search.clone(),
    );
    if app.list.filtered_key != key || app.list.filter.is_none() {
        let filter = Filter::new(
            &app.settings.url_pattern,
            app.settings.replaced_only,
            app.settings.status_filter,
            &app.settings.method_filter,
        );
        app.list.filtered = visible_rows(
            app.store.rows(),
            &filter,
            &app.list.search,
            &mut app.list.search_cache,
        );
        app.list.filter = Some(filter);
        app.list.filtered_key = key;
    }

    let mut actions = Vec::new();
    keyboard(app, ui, &mut actions);
    let columns: Vec<usize> = (0..COLUMNS.len())
        .filter(|&c| app.settings.columns[c])
        .collect();
    let rows = app.store.rows();
    let filtered = &app.list.filtered;
    let running = app.can_send();
    let local = app.is_local();
    let selected = app.selected;
    let marked = app.compare.marked_seq();
    let text_color = ui.visuals().text_color();
    let error_color = egui::Color32::from_rgb(214, 69, 69);

    let mut table = TableBuilder::new(ui)
        .striped(true)
        .resizable(true)
        .sense(egui::Sense::click())
        .stick_to_bottom(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
    if let Some(row) = app.list.scroll_to.take() {
        table = table.scroll_to_row(row, None);
    }
    for (n, &c) in columns.iter().enumerate() {
        let col = if n + 1 == columns.len() {
            Column::remainder().at_least(40.0)
        } else {
            Column::initial(app.settings.column_widths[c]).at_least(30.0)
        };
        table = table.column(col.clip(true));
    }
    table
        .header(22.0, |mut header| {
            for &c in &columns {
                header.col(|ui| {
                    ui.strong(COLUMNS[c]);
                });
            }
        })
        .body(|body| {
            body.rows(22.0, filtered.len(), |mut row| {
                let ex = &rows[filtered[row.index()]];
                row.set_selected(selected == Some(ex.seq));
                let color = if ex.status.is_some_and(|s| s >= 400) {
                    error_color
                } else {
                    text_color
                };
                for &c in &columns {
                    row.col(|ui| {
                        if c == 7 {
                            for (icon, why) in flags(ex) {
                                ui.label(icon).on_hover_text(why);
                            }
                        } else {
                            let text = egui::RichText::new(cell(ex, c)).color(color);
                            ui.add(egui::Label::new(text).truncate().selectable(false))
                                .on_hover_text(&ex.url);
                        }
                    });
                }
                let response = row.response();
                if response.clicked() || response.secondary_clicked() {
                    actions.push(Action::Select(ex.seq));
                }
                response.context_menu(|ui| row_menu(ui, ex, running, local, marked, &mut actions));
            });
        });
    let empty = if rows.is_empty() && app.store.paused() {
        Some("Capture is paused. Press Resume to see new requests.")
    } else if rows.is_empty() {
        Some("No requests yet. Point a browser or app at the proxy to see its traffic here.")
    } else if filtered.is_empty() {
        Some("No request matches the filters above.")
    } else {
        None
    };
    let mut open_setup = false;
    if let Some(text) = empty {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.weak(text);
            if rows.is_empty() && !app.store.paused() && app.is_local() {
                open_setup = ui
                    .link("How to point a browser or app at the proxy")
                    .clicked();
            }
        });
    }
    if open_setup {
        app.setup.open = true;
    }
    super::apply_actions(app, ui.ctx(), actions);
}

fn keyboard(app: &mut App, ui: &egui::Ui, actions: &mut Vec<Action>) {
    if ui.ctx().egui_wants_keyboard_input() || app.list.filtered.is_empty() {
        return;
    }
    let filtered = &app.list.filtered;
    let rows = app.store.rows();
    let at = app
        .selected
        .and_then(|seq| filtered.iter().position(|&i| rows[i].seq == seq));
    let last = filtered.len() - 1;
    let next = ui.input(|i| {
        if i.key_pressed(egui::Key::ArrowDown) {
            Some(at.map_or(0, |a| (a + 1).min(last)))
        } else if i.key_pressed(egui::Key::ArrowUp) {
            Some(at.map_or(last, |a| a.saturating_sub(1)))
        } else if i.key_pressed(egui::Key::PageDown) {
            Some(at.map_or(0, |a| (a + 20).min(last)))
        } else if i.key_pressed(egui::Key::PageUp) {
            Some(at.map_or(0, |a| a.saturating_sub(20)))
        } else if i.key_pressed(egui::Key::Home) {
            Some(0)
        } else if i.key_pressed(egui::Key::End) {
            Some(last)
        } else {
            None
        }
    });
    if let Some(n) = next {
        actions.push(Action::Select(rows[filtered[n]].seq));
        app.list.scroll_to = Some(n);
    }
}

fn toolbar(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("Max rows");
        if ui
            .add(
                egui::DragValue::new(&mut app.settings.max_rows)
                    .range(10..=100_000)
                    .speed(10),
            )
            .labelled_by(label.id)
            .changed()
        {
            app.store.set_max_rows(app.settings.max_rows);
            app.save_settings();
        }
        let label = ui.label("Body limit");
        if ui
            .add(
                egui::DragValue::new(&mut app.settings.body_limit_kb)
                    .range(16..=102_400)
                    .suffix(" KB")
                    .speed(16),
            )
            .labelled_by(label.id)
            .changed()
        {
            app.store.body_limit = app.settings.body_limit_kb * 1024;
            app.save_settings();
        }
        if ui
            .checkbox(&mut app.settings.replaced_only, "Replaced only")
            .changed()
        {
            app.save_settings();
        }
        ui.menu_button("Columns…", |ui| {
            for (c, name) in COLUMNS.iter().enumerate() {
                let only_one = app.settings.columns.iter().filter(|&&v| v).count() == 1
                    && app.settings.columns[c];
                if ui
                    .add_enabled(
                        !only_one,
                        egui::Checkbox::new(&mut app.settings.columns[c], *name),
                    )
                    .changed()
                {
                    app.save_settings();
                }
            }
        });
        let paused = app.store.paused();
        if ui
            .add(egui::Button::new(if paused { "Resume" } else { "Pause" }).selected(paused))
            .on_hover_text(if paused {
                "Capture new requests again"
            } else {
                "Stop adding new requests to the list (the proxy keeps working; requests \
                 already listed still finish)"
            })
            .clicked()
        {
            app.store.set_paused(!paused);
        }
        if ui.button("Clear").clicked() {
            app.store.clear();
        }
        let shown = app.list.filtered.len();
        let exporting = app.export_rx.is_some();
        if ui
            .add_enabled(shown > 0 && !exporting, egui::Button::new("Export HAR…"))
            .on_hover_text(
                "Saves the requests on view (after the URL pattern) as a HAR file, for browser \
                 DevTools and other HTTP tools.",
            )
            .clicked()
        {
            export_har(app);
        }
        if ui
            .button("Import HAR…")
            .on_hover_text("Add the requests of a HAR file to the list")
            .clicked()
        {
            app.import.open = true;
        }
    });
    ui.horizontal(|ui| {
        let pattern_label = ui.label("URL pattern");
        let error = app.list.filter.as_ref().and_then(|f| f.error.clone());
        let mut edit = egui::TextEdit::singleline(&mut app.settings.url_pattern)
            .hint_text("regular expression")
            .font(egui::TextStyle::Monospace)
            .desired_width((ui.available_width() - 400.0).max(120.0));
        if error.is_some() {
            edit = edit.text_color(egui::Color32::from_rgb(214, 69, 69));
        }
        let r = ui.add(edit).labelled_by(pattern_label.id);
        let r = match &error {
            Some(e) => r.on_hover_text(e),
            None => r.on_hover_text("Shows requests whose URL (or original URL) matches."),
        };
        if r.changed() {
            app.list.filter = None;
            app.save_settings();
        }
        let before = (
            app.settings.status_filter,
            app.settings.method_filter.clone(),
        );
        egui::ComboBox::from_id_salt("status-filter")
            .selected_text(app.settings.status_filter.label())
            .width(130.0)
            .show_ui(ui, |ui| {
                for f in StatusFilter::ALL {
                    ui.selectable_value(&mut app.settings.status_filter, f, f.label());
                }
            })
            .response
            .accessible_name("Status filter");
        let method_text = if app.settings.method_filter.is_empty() {
            "Any method".to_owned()
        } else {
            app.settings.method_filter.clone()
        };
        egui::ComboBox::from_id_salt("method-filter")
            .selected_text(method_text)
            .width(100.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut app.settings.method_filter, String::new(), "Any method");
                // The methods on the list, and the chosen one even when none is listed now.
                let mut methods: Vec<String> = app
                    .store
                    .rows()
                    .iter()
                    .map(|ex| ex.method.clone())
                    .collect();
                methods.push(app.settings.method_filter.clone());
                methods.retain(|m| !m.is_empty());
                methods.sort();
                methods.dedup();
                for m in methods {
                    ui.selectable_value(&mut app.settings.method_filter, m.clone(), m);
                }
            })
            .response
            .accessible_name("Method filter");
        if (
            app.settings.status_filter,
            app.settings.method_filter.clone(),
        ) != before
        {
            app.save_settings();
        }
        let shown = app.list.filtered.len();
        let kept = app.store.rows().len();
        let mut count = if shown == kept {
            group(shown)
        } else {
            format!("{} of {}", group(shown), group(kept))
        };
        if app.store.received as usize > kept {
            count.push_str(&format!(
                " ({} received)",
                group(app.store.received as usize)
            ));
        }
        ui.label(count);
        if app.store.paused() {
            ui.colored_label(
                egui::Color32::from_rgb(214, 158, 46),
                format!("Paused: {} not captured", group(app.store.skipped as usize)),
            );
        }
    });
    ui.horizontal(|ui| {
        let label = ui.label("Search");
        let before = app.list.search.clone();
        let r = ui
            .add(
                egui::TextEdit::singleline(&mut app.list.search)
                    .hint_text("text in URLs, headers or bodies")
                    .desired_width((ui.available_width() - 40.0).max(120.0)),
            )
            .labelled_by(label.id);
        if !app.list.search.is_empty()
            && ui
                .small_button("×")
                .accessible_name("Clear the search")
                .on_hover_text("Clear the search")
                .clicked()
        {
            app.list.search.clear();
        }
        if r.changed() || app.list.search != before {
            // The inspector highlights the same text in the request on view.
            app.inspector.follow_search(&before, &app.list.search);
        }
    });
}

/// Opens a file-save dialog for the rows on view as HAR and writes to the chosen file.
fn export_har(app: &mut App) {
    let rows = app.store.rows();
    let on_view = app.list.filtered.iter().filter_map(|&i| rows.get(i));
    let prepared = match crate::export::prepare_har(on_view) {
        Ok(p) => p,
        Err(e) => {
            app.flash(format!("Could not export: {e}"));
            return;
        }
    };
    #[cfg(test)]
    if let Some(path) = app.test_export_path.take() {
        let message = match std::fs::write(&path, &prepared.text) {
            Ok(()) => crate::export::format_saved_message(&path, prepared.count, prepared.skipped),
            Err(e) => format!("Could not export: {}: {e}", path.display()),
        };
        app.flash(message);
        return;
    }

    let dir = crate::export::downloads_dir(&app.home);
    let (tx, rx) = std::sync::mpsc::channel();
    let wake = app.ctx_for_wake.clone();
    app.export_rx = Some(rx);
    std::thread::spawn(move || {
        let picked = rfd::FileDialog::new()
            .set_directory(&dir)
            .set_file_name(&prepared.default_name)
            .add_filter("HAR files", &["har"])
            .save_file();
        let msg = picked.map(|path| match std::fs::write(&path, &prepared.text) {
            Ok(()) => crate::export::format_saved_message(&path, prepared.count, prepared.skipped),
            Err(e) => format!("Could not export: {}: {e}", path.display()),
        });
        let _ = tx.send(msg);
        wake.request_repaint();
    });
}

fn group(n: usize) -> String {
    crate::decode::group_thousands(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use bytes::Bytes;
    use pro_xy::events::Event;
    use std::sync::Arc;

    fn rows() -> Store {
        let mut s = Store::new(10, 1024, Arc::new(|| {}));
        for (id, method, status) in [
            (1, "GET", Some(200)),
            (2, "POST", Some(201)),
            (3, "GET", Some(304)),
            (4, "DELETE", Some(404)),
            (5, "GET", Some(502)),
            (6, "PUT", None),
        ] {
            s.apply(Event::Request {
                id,
                method: method.into(),
                url: format!("http://a.test/{id}"),
                orig_url: None,
                headers: vec![],
                body: Bytes::new(),
            });
            if let Some(status) = status {
                s.apply(Event::Response {
                    id,
                    status,
                    headers: vec![],
                });
            }
        }
        s
    }

    fn ids(store: &Store, filter: &Filter) -> Vec<String> {
        store
            .rows()
            .iter()
            .filter(|ex| filter.matches(ex))
            .map(|ex| ex.path.trim_start_matches('/').to_owned())
            .collect()
    }

    #[test]
    fn filters_by_status_and_method() {
        let s = rows();
        let f = |status, method: &str| Filter::new("", false, status, method);
        assert_eq!(ids(&s, &f(StatusFilter::Any, "")).len(), 6);
        assert_eq!(ids(&s, &f(StatusFilter::Success, "")), ["1", "2"]);
        assert_eq!(ids(&s, &f(StatusFilter::Redirect, "")), ["3"]);
        assert_eq!(ids(&s, &f(StatusFilter::ClientError, "")), ["4"]);
        assert_eq!(ids(&s, &f(StatusFilter::ServerError, "")), ["5"]);
        assert_eq!(ids(&s, &f(StatusFilter::Errors, "")), ["4", "5"]);
        assert_eq!(ids(&s, &f(StatusFilter::Pending, "")), ["6"]);
        assert_eq!(ids(&s, &f(StatusFilter::Any, "GET")), ["1", "3", "5"]);
        assert_eq!(ids(&s, &f(StatusFilter::Errors, "GET")), ["5"]);
        // With the URL pattern too.
        let both = Filter::new("/[35]$", false, StatusFilter::Any, "GET");
        assert_eq!(ids(&s, &both), ["3", "5"]);
    }

    #[test]
    fn searches_bodies_and_headers_and_rechecks_unfinished_requests() {
        let mut s = Store::new(10, 1 << 20, Arc::new(|| {}));
        let mut add = |id: u64, header: &str, body: &str| {
            s.apply(Event::Request {
                id,
                method: "GET".into(),
                url: format!("http://a.test/{id}"),
                orig_url: None,
                headers: vec![("x-trace".into(), header.into())],
                body: Bytes::new(),
            });
            s.apply(Event::Response {
                id,
                status: 200,
                headers: vec![("content-type".into(), "application/json".into())],
            });
            s.apply(Event::Chunk {
                id,
                data: Bytes::from(body.to_owned()),
            });
        };
        add(1, "t-1", r#"{"order":"ORD-42"}"#);
        add(2, "t-2", r#"{"order":"ORD-7"}"#);
        add(3, "abc-ord-42-x", "{}");
        let settle = |s: &mut Store| {
            for _ in 0..200 {
                s.poll();
                if s.rows().iter().all(|r| r.res.state != BodyState::Decoding) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        for id in [1, 2] {
            s.apply(Event::End {
                id,
                bytes: 20,
                aborted: false,
            });
        }
        settle(&mut s);
        let any = Filter::new("", false, StatusFilter::Any, "");
        let mut cache = SearchCache::default();
        // Request 3 matches by header; its body hasn't finished yet.
        assert_eq!(visible_rows(s.rows(), &any, "ord-42", &mut cache), [0, 2]);
        assert_eq!(cache.1.len(), 2, "only finished requests are cached");
        // Request 2's body changes nothing; request 3 finishes and is checked again.
        s.apply(Event::End {
            id: 3,
            bytes: 2,
            aborted: false,
        });
        settle(&mut s);
        assert_eq!(visible_rows(s.rows(), &any, "ord-42", &mut cache), [0, 2]);
        assert_eq!(cache.1.len(), 3);
        // A new term starts a new cache; with the status filter, both apply.
        assert_eq!(visible_rows(s.rows(), &any, "\"ORD-7\"", &mut cache), [1]);
        let none = Filter::new("", false, StatusFilter::Errors, "");
        assert_eq!(
            visible_rows(s.rows(), &none, "ord", &mut cache),
            Vec::<usize>::new()
        );
        assert_eq!(visible_rows(s.rows(), &any, "", &mut cache), [0, 1, 2]);
    }
}
