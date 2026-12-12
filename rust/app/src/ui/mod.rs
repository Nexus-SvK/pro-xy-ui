//! The window: connection bar on top, the request list on the left, views on the right
//! (Inspector, Composer, URL replace, Auto responder, Delay, Config, Logs), like the Tauri app.

mod compare;
mod composer;
mod config_lists;
mod import;
mod inspector;
pub mod list;
mod logs;
mod raw_config;
mod setup;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::control::{Control, StartError, Status};
use crate::remote::{self, Remote, RemoteEvent};
use crate::settings::{Settings, View};
use crate::store::{Exchange, Store};

pub struct App {
    home: PathBuf,
    control: Control,
    store: Store,
    settings: Settings,
    /// Selected row (by seq), and its last state when the row limit dropped it.
    selected: Option<u64>,
    held: Option<Exchange>,
    list: list::ListState,
    inspector: inspector::InspectorState,
    lists: config_lists::ListsState,
    raw: raw_config::RawState,
    composer: composer::ComposerState,
    logs: logs::LogsState,
    notice: Option<(String, Instant)>,
    /// Asking whether to create ~/.pro-xyrc.json, and whether to start after.
    ask_create: Option<PathBuf>,
    title: String,
    screenshot: Option<(PathBuf, Instant, bool)>,
    /// For waking the window from other threads.
    ctx_for_wake: egui::Context,
    /// Watching a pro-xy on another machine instead of this one's.
    remote: Option<RemoteView>,
    remote_form: Option<RemoteForm>,
    setup: setup::SetupState,
    compare: compare::CompareState,
    import: import::ImportState,
    export_rx: Option<std::sync::mpsc::Receiver<Option<String>>>,
    #[cfg(test)]
    pub(crate) test_export_path: Option<PathBuf>,
}

pub struct RemoteView {
    conn: Remote,
    status: remote::Status,
    /// plugin, version, protocol from the proxy's `hello`.
    hello: Option<(String, String, u64)>,
    config: Option<serde_json::Value>,
}

struct RemoteForm {
    url: String,
    /// Not saved: a secret.
    token: String,
}

pub fn wake_for(ctx: &egui::Context) -> Arc<dyn Fn() + Send + Sync> {
    let ctx = ctx.clone();
    Arc::new(move || ctx.request_repaint())
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        home: &Path,
        remote: Option<String>,
        har_files: &[PathBuf],
    ) -> Result<Self, String> {
        let settings = Settings::load(home);
        let wake = wake_for(&cc.egui_ctx);
        let control = Control::new(home, wake.clone()).map_err(|e| e.to_string())?;
        let store = Store::new(settings.max_rows, settings.body_limit_kb * 1024, wake);
        if let Some(dark) = settings.dark {
            cc.egui_ctx.set_theme(if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            });
        }
        let screenshot = std::env::var_os("PRO_XY_SCREENSHOT")
            .map(|p| (PathBuf::from(p), Instant::now(), false));
        let mut app = Self {
            home: home.to_owned(),
            control,
            store,
            composer: composer::ComposerState::new(&settings),
            settings,
            selected: None,
            held: None,
            list: list::ListState::default(),
            inspector: inspector::InspectorState::default(),
            lists: config_lists::ListsState::default(),
            raw: raw_config::RawState::default(),
            logs: logs::LogsState::default(),
            notice: None,
            ask_create: None,
            title: String::new(),
            screenshot,
            ctx_for_wake: cc.egui_ctx.clone(),
            remote: None,
            remote_form: None,
            // Development hook (see `screenshot`): PRO_XY_SCREENSHOT_OPEN=setup.
            compare: compare::CompareState::default(),
            import: import::ImportState::opened(
                std::env::var("PRO_XY_SCREENSHOT_OPEN").as_deref() == Ok("import"),
            ),
            setup: setup::SetupState {
                open: std::env::var("PRO_XY_SCREENSHOT_OPEN").as_deref() == Ok("setup"),
            },
            export_rx: None,
            #[cfg(test)]
            test_export_path: None,
        };
        if app.settings.start_on_open {
            app.start();
        }
        if let Some(url) = remote {
            let token = std::env::var("PRO_XY_TOKEN").unwrap_or_default();
            app.connect_remote(&url, &token);
        }
        // HAR files named on the command line (`pro-xy-native file.har`).
        for path in har_files {
            import::import_and_tell(&mut app, path);
        }
        Ok(app)
    }

    fn flash(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now()));
    }

    fn start(&mut self) {
        match self.control.start() {
            Ok(()) => {}
            Err(StartError::NoConfig(path)) => self.ask_create = Some(path),
            Err(StartError::Other(e)) => self.control.status = Status::Failed(e),
        }
    }

    fn restart(&mut self) {
        match self.control.restart() {
            Ok(()) => {}
            Err(StartError::NoConfig(path)) => self.ask_create = Some(path),
            Err(StartError::Other(e)) => self.control.status = Status::Failed(e),
        }
    }

    /// The config of the proxy on view: the remote one's, or this machine's.
    pub fn config(&self) -> Result<Option<pro_xy::config::Config>, String> {
        match &self.remote {
            Some(r) => Ok(r
                .config
                .clone()
                .and_then(|v| pro_xy::config::Config::from_value(v).ok())),
            None => self.control.config(),
        }
    }

    /// Saves a config edit: pro-xy's setConfig on the remote machine (`configreplace`), or here.
    pub fn set_config(&mut self, value: serde_json::Value) -> Result<(), String> {
        match &self.remote {
            Some(r) if r.status == remote::Status::Connected => {
                if r.conn.replace_config(&value) {
                    Ok(())
                } else {
                    Err("the connection is closed".into())
                }
            }
            Some(_) => Err("not connected to the remote proxy".into()),
            None => self.control.set_config(value),
        }
    }

    fn config_bool_checkbox(
        &mut self,
        ui: &mut egui::Ui,
        key: &str,
        mut checked: bool,
        label: &str,
        hover: &str,
    ) -> Option<bool> {
        let config = match self.control.config() {
            Ok(Some(c)) => c,
            _ => return None,
        };
        if !ui
            .checkbox(&mut checked, label)
            .on_hover_text(hover)
            .changed()
        {
            return None;
        }
        let mut value = config.value().clone();
        if let Some(obj) = value.as_object_mut() {
            if checked {
                obj.insert(key.into(), serde_json::Value::Bool(true));
            } else {
                obj.remove(key);
            }
        }
        if let Err(e) = self.control.set_config(value) {
            self.flash(format!("Couldn't save the config: {e}"));
            return None;
        }
        Some(checked)
    }

    /// `listenAll` in this machine's config: off, only this machine can use the proxy.
    fn listen_all_checkbox(&mut self, ui: &mut egui::Ui) {
        let Some(open) = self.control.config().ok().flatten().map(|c| c.listen_all()) else {
            return;
        };
        self.config_bool_checkbox(
            ui,
            "listenAll",
            open,
            "Let other machines use the proxy",
            "Off: only this machine can connect (localhost). On: anyone on your network \
             can send traffic through it. Saved as \"listenAll\" in the config.",
        );
    }

    /// `decryptHttps` in this machine's config: off, CONNECT tunnels pass through untouched.
    fn decrypt_https_checkbox(&mut self, ui: &mut egui::Ui) {
        let Some(decrypt) = self
            .control
            .config()
            .ok()
            .flatten()
            .map(|c| c.decrypt_https())
        else {
            return;
        };
        if self.config_bool_checkbox(
            ui,
            "decryptHttps",
            decrypt,
            "Decrypt HTTPS traffic",
            "Off: HTTPS sites pass through encrypted as CONNECT tunnels. On: decrypts \
                 HTTPS with a local Root CA so plugins and inspection work on https:// URLs. \
                 Saved as \"decryptHttps\" in the config.",
        ) == Some(true)
            && let Err(e) = pro_xy::tls::CertAuthority::load_or_create(&self.home)
        {
            self.flash(format!("Couldn't create CA certificate: {e}"));
        }
    }

    /// Whether requests can be sent through the proxy on view (composer, replay).
    pub fn can_send(&self) -> bool {
        match &self.remote {
            Some(r) => r.status == remote::Status::Connected,
            None => self.control.proxy().is_some(),
        }
    }

    /// True while showing this machine's proxy (files on this machine apply).
    pub fn is_local(&self) -> bool {
        self.remote.is_none()
    }

    /// host:port of the remote proxy on view.
    pub fn remote_addr(&self) -> Option<String> {
        self.remote
            .as_ref()
            .and_then(|r| remote::proxy_addr(&r.conn.url))
    }

    /// After a plugins change: restart here, or say where to restart.
    pub fn restart_for_plugins(&mut self) {
        match self.remote_addr() {
            Some(addr) => self.flash(format!("Restart pro-xy on {addr} to load the plugins.")),
            None => self.restart(),
        }
    }

    fn connect_remote(&mut self, url: &str, token: &str) {
        let token = Some(token.trim().to_owned()).filter(|t| !t.is_empty());
        match Remote::connect(
            self.control.runtime(),
            url,
            token,
            wake_for(&self.ctx_for_wake),
        ) {
            Ok(conn) => {
                self.settings.remote_url = url.trim().to_owned();
                self.save_settings();
                self.remote = Some(RemoteView {
                    conn,
                    status: remote::Status::Connecting,
                    hello: None,
                    config: None,
                });
                self.store.clear();
                self.selected = None;
                self.held = None;
                self.remote_form = None;
            }
            Err(e) => self.flash(e),
        }
    }

    fn disconnect_remote(&mut self) {
        if let Some(r) = self.remote.take() {
            r.conn.close();
        }
        self.store.clear();
        self.selected = None;
        self.held = None;
    }

    fn poll_remote(&mut self) {
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        while let Some(event) = r.conn.try_recv() {
            match event {
                RemoteEvent::Status(s) => r.status = s,
                RemoteEvent::Hello {
                    plugin,
                    version,
                    protocol,
                } => r.hello = Some((plugin, version, protocol)),
                RemoteEvent::Config(c) => r.config = Some(c),
                RemoteEvent::Traffic(e) => self.store.apply(e),
            }
        }
    }

    fn save_settings(&self) {
        self.settings.save(&self.home);
    }

    /// The selected exchange: live, or its last state after the row limit dropped it.
    fn current(&self) -> (Option<&Exchange>, bool) {
        match self.selected {
            Some(seq) => match self.store.get(seq) {
                Some(ex) => (Some(ex), false),
                None => (self.held.as_ref().filter(|h| h.seq == seq), true),
            },
            None => (None, false),
        }
    }

    /// The message in the status bar, if one is showing.
    #[cfg(test)]
    pub fn notice_text(&self) -> Option<&str> {
        self.notice.as_ref().map(|(text, _)| text.as_str())
    }

    fn copy(&mut self, ctx: &egui::Context, what: &str, text: String) {
        ctx.copy_text(text);
        self.flash(format!("Copied {what}"));
    }

    fn remote_bar(&mut self, ui: &mut egui::Ui) {
        let Some(r) = &self.remote else { return };
        let addr = remote::proxy_addr(&r.conn.url).unwrap_or_else(|| r.conn.url.clone());
        let (color, text) = match &r.status {
            remote::Status::Connecting => (
                egui::Color32::from_rgb(214, 158, 46),
                format!("Connecting to {addr}…"),
            ),
            remote::Status::Connected => {
                let who = r
                    .hello
                    .as_ref()
                    .map(|(p, v, _)| format!(" · {p} {v}"))
                    .unwrap_or_default();
                (
                    egui::Color32::from_rgb(31, 157, 85),
                    format!("Watching the proxy at {addr}{who}"),
                )
            }
            remote::Status::Retrying(why) => (egui::Color32::from_rgb(214, 158, 46), why.clone()),
            remote::Status::Refused(why) => (egui::Color32::from_rgb(214, 69, 69), why.clone()),
        };
        let connected = r.status == remote::Status::Connected;
        let protocol_warning = r.hello.as_ref().filter(|h| h.2 != remote::PROTOCOL).map(|h| {
            format!("It speaks protocol {}; this app expects {}: some things may not work. Upgrade it: {}", h.2, remote::PROTOCOL, remote::UPGRADE_HINT)
        });
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
            ui.painter().circle_filled(rect.center(), 5.0, color);
            ui.add(egui::Label::new(text).truncate());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("Disconnect")
                    .on_hover_text("Back to this machine's proxy")
                    .clicked()
                {
                    self.disconnect_remote();
                    return;
                }
                if ui
                    .add_enabled(connected, egui::Button::new("Stop remote proxy"))
                    .on_hover_text("Asks pro-xy on that machine to exit")
                    .clicked()
                    && let Some(r) = &self.remote
                {
                    r.conn.kill();
                }
                if let Some((text, _)) = &self.notice {
                    ui.label(egui::RichText::new(text).weak());
                }
            });
        });
        if let Some(w) = protocol_warning {
            ui.colored_label(egui::Color32::from_rgb(214, 158, 46), w);
        }
        if matches!(self.control.status, Status::Running { .. }) {
            ui.weak("This machine's proxy keeps running; its traffic isn't shown while you watch the remote one.");
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        if self.remote.is_some() {
            self.remote_bar(ui);
            return;
        }
        ui.horizontal(|ui| {
            let (color, text) = match &self.control.status {
                Status::Running { port, open } => (
                    egui::Color32::from_rgb(31, 157, 85),
                    if *open {
                        format!("Proxy running on port {port}, open to other machines")
                    } else {
                        format!("Proxy running on localhost:{port}")
                    },
                ),
                Status::Stopped => (egui::Color32::GRAY, "Proxy stopped".to_owned()),
                Status::Failed(e) => (
                    egui::Color32::from_rgb(214, 69, 69),
                    format!("Proxy stopped: {e}"),
                ),
            };
            let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
            ui.painter().circle_filled(rect.center(), 5.0, color);
            ui.label(text);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("Open…", |ui| {
                    for (label, path) in [
                        ("Config file", pro_xy::config::config_path(&self.home)),
                        ("Log file", pro_xy::config::log_path(&self.home)),
                        (
                            "Auto-response files folder",
                            pro_xy::config::auto_respond_dir(&self.home),
                        ),
                    ] {
                        if ui.button(label).clicked() {
                            ui.close();
                            if let Err(e) = open_in_system(&path) {
                                self.flash(e);
                            }
                        }
                    }
                    ui.separator();
                    let mut dark = ui.ctx().theme() == egui::Theme::Dark;
                    if ui.checkbox(&mut dark, "Dark theme").changed() {
                        ui.ctx().set_theme(if dark {
                            egui::Theme::Dark
                        } else {
                            egui::Theme::Light
                        });
                        self.settings.dark = Some(dark);
                        self.save_settings();
                    }
                    if self.is_local() {
                        self.listen_all_checkbox(ui);
                        self.decrypt_https_checkbox(ui);
                    }
                    if ui
                        .checkbox(
                            &mut self.settings.start_on_open,
                            "Start the proxy when the app opens",
                        )
                        .changed()
                    {
                        self.save_settings();
                    }
                });
                if ui
                    .button("Setup…")
                    .on_hover_text("The proxy's address, and how to point a browser or app at it")
                    .clicked()
                {
                    self.setup.open = true;
                }
                if ui
                    .button("Remote…")
                    .on_hover_text("Watch a pro-xy on another machine")
                    .clicked()
                {
                    self.remote_form = Some(RemoteForm {
                        url: self.settings.remote_url.clone(),
                        token: String::new(),
                    });
                }
                let running = matches!(self.control.status, Status::Running { .. });
                if ui
                    .add_enabled(running, egui::Button::new("Restart"))
                    .clicked()
                {
                    self.restart();
                }
                if ui.add_enabled(running, egui::Button::new("Stop")).clicked() {
                    self.control.stop();
                }
                if ui
                    .add_enabled(!running, egui::Button::new("Start"))
                    .clicked()
                {
                    self.start();
                }
                if let Some((text, _)) = &self.notice {
                    ui.label(egui::RichText::new(text).weak());
                }
            });
        });
        // Stays up while the file has an error: edits there are not in use (ADR-019).
        if let Some(problem) = self.control.file_problem() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("⚠ {problem}"))
                        .color(egui::Color32::from_rgb(214, 158, 46)),
                )
                .truncate(),
            )
            .on_hover_text(problem);
        }
    }

    fn tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for view in View::ALL {
                if ui
                    .selectable_label(self.settings.view == view, view.label())
                    .clicked()
                {
                    self.settings.view = view;
                    self.save_settings();
                }
            }
        });
        ui.separator();
    }

    fn remote_dialog(&mut self, ctx: &egui::Context) {
        let Some(form) = self.remote_form.as_mut() else {
            return;
        };
        let mut connect = false;
        let mut cancel = false;
        let valid = remote::websocket_url(&form.url);
        let modal = egui::Modal::new(egui::Id::unique("remote")).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.heading("Watch a pro-xy on another machine");
            ui.label("It must run pro-xy-ws-api 1.x with \"allowRemoteConnect\": true and a \"token\" in its \"pro-xy-ws-api\" config section.");
            ui.add_space(6.0);
            ui.label(egui::RichText::new("Address").strong());
            let r = ui.add(egui::TextEdit::singleline(&mut form.url).hint_text("http://server:8000").desired_width(f32::INFINITY));
            if form.url.is_empty() && !r.has_focus() {
                r.request_focus();
            }
            if let (Err(e), false) = (&valid, form.url.trim().is_empty()) {
                ui.colored_label(egui::Color32::from_rgb(214, 69, 69), e);
            }
            ui.label(egui::RichText::new("Token").strong());
            ui.add(egui::TextEdit::singleline(&mut form.token).password(true).hint_text("the proxy's \"token\"").desired_width(f32::INFINITY));
            ui.weak("The token is used for this connection only; it isn't saved.");
            ui.separator();
            ui.horizontal(|ui| {
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.add_enabled(valid.is_ok(), egui::Button::new("Connect")).clicked() || (enter && valid.is_ok()) {
                    connect = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if connect {
            let (url, token) = (form.url.clone(), form.token.clone());
            self.connect_remote(&url, &token);
        } else if cancel || modal.should_close() {
            self.remote_form = None;
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        self.remote_dialog(ctx);
        if let Some(path) = self.ask_create.clone() {
            let modal = egui::Modal::new(egui::Id::unique("create-config")).show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.heading("No pro-xy config yet");
                ui.label(format!(
                    "{} doesn't exist. Create the default config and start the proxy?",
                    path.display()
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Create and start").clicked() {
                        self.ask_create = None;
                        match self.control.create_default_config() {
                            Ok(()) => self.start(),
                            Err(e) => self.control.status = Status::Failed(e),
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        self.ask_create = None;
                    }
                });
            });
            if modal.should_close() {
                self.ask_create = None;
            }
        }
    }

    fn window_title(&mut self, ctx: &egui::Context) {
        let names = self
            .config()
            .ok()
            .flatten()
            .map(|c| active_replaces(c.value()))
            .unwrap_or_default();
        let title = if names.is_empty() {
            "PRO-XY UI".to_owned()
        } else {
            format!("PRO-XY UI ({})", names.join(", "))
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    /// Development hook: PRO_XY_SCREENSHOT=file.png saves one frame after PRO_XY_SCREENSHOT_MS
    /// (default 2500) and quits; PRO_XY_SCREENSHOT_SELECT=last selects the newest row first;
    /// PRO_XY_SCREENSHOT_OPEN=setup opens the Setup dialog at start; =compare compares the
    /// first and last requests just before the screenshot; =import opens Import HAR;
    /// PRO_XY_SCREENSHOT_SEARCH=text searches the list for it.
    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some((path, started, taken)) = &mut self.screenshot else {
            return;
        };
        let wait: u64 = std::env::var("PRO_XY_SCREENSHOT_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2500);
        let elapsed = started.elapsed();
        if !*taken
            && elapsed > Duration::from_millis(wait.saturating_sub(400))
            && std::env::var("PRO_XY_SCREENSHOT_SELECT").as_deref() == Ok("last")
        {
            self.selected = self.list.last_visible_seq(&self.store);
        }
        if !*taken
            && elapsed > Duration::from_millis(wait.saturating_sub(400))
            && let Ok(term) = std::env::var("PRO_XY_SCREENSHOT_SEARCH")
            && self.list.search != term
        {
            self.inspector.follow_search(&self.list.search, &term);
            self.list.search = term;
        }
        if !*taken
            && self.compare.marked_seq().is_none()
            && elapsed > Duration::from_millis(wait.saturating_sub(400))
            && std::env::var("PRO_XY_SCREENSHOT_OPEN").as_deref() == Ok("compare")
            && let (Some(a), Some(b)) = (self.store.rows().front(), self.store.rows().back())
        {
            let (a, b) = (a.clone(), b.clone());
            self.compare.mark(a);
            self.compare.open_with(b);
        }
        if !*taken && elapsed > Duration::from_millis(wait) {
            *taken = true;
            let path = path.clone();
            let ctx2 = ctx.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |image| {
                    let rgba: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
                    let _ = std::fs::write(
                        &path,
                        crate::png::encode(
                            image.resolution()[0] as u32,
                            image.resolution()[1] as u32,
                            &rgba,
                        ),
                    );
                    ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
                }),
            ));
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }
}

/// Applies what clicks and menus in the list and inspector asked for.
pub fn apply_actions(app: &mut App, ctx: &egui::Context, actions: Vec<list::Action>) {
    for action in actions {
        let ex_of = |app: &App, seq: u64| {
            app.store
                .get(seq)
                .cloned()
                .or_else(|| app.held.clone().filter(|h| h.seq == seq))
        };
        match action {
            list::Action::Select(seq) => app.selected = Some(seq),
            list::Action::Copy(what, text) => app.copy(ctx, what, text),
            list::Action::Compose(seq) => {
                if let Some(ex) = ex_of(app, seq) {
                    app.settings.composer_text = crate::compose::composer_text(&ex);
                    app.settings.view = View::Composer;
                    app.save_settings();
                }
            }
            list::Action::Replay(seq) => {
                if let Some(ex) = ex_of(app, seq) {
                    match crate::compose::replay_request(&ex) {
                        Ok(req) => composer::replay(app, req),
                        Err(e) => app.flash(format!("Replay failed: {e}")),
                    }
                }
            }
            list::Action::MarkCompare(seq) => {
                if let Some(ex) = ex_of(app, seq) {
                    app.flash("Marked: right-click another request and choose Compare");
                    app.compare.mark(ex);
                }
            }
            list::Action::CompareWith(seq) => {
                if let Some(ex) = ex_of(app, seq) {
                    app.compare.open_with(ex);
                }
            }
            list::Action::SaveAutoResponse(seq) => {
                if let Some(ex) = ex_of(app, seq) {
                    save_auto_response(app, &ex);
                }
            }
        }
    }
}

/// Writes the body to ~/.auto-respond and adds a rule for exactly this URL and method, first
/// in the list so it wins over broader rules (as the Tauri app does).
fn save_auto_response(app: &mut App, ex: &Exchange) {
    let name =
        crate::compose::file_name_for(&ex.url, &ex.content_type, &crate::compose::timestamp());
    let body = ex.res.text.as_deref().unwrap_or("");
    let target = match crate::compose::write_auto_response(&app.home, &name, body) {
        Ok(t) => t,
        Err(e) => {
            app.flash(format!("Could not save: {e}"));
            return;
        }
    };
    let mut config = match app.config() {
        Ok(Some(c)) => c.value().clone(),
        _ => serde_json::json!({}),
    };
    let rule = crate::compose::auto_rule(ex, &target);
    let root = config
        .as_object_mut()
        .expect("INFALLIBLE: a config is an object");
    let fresh = !root.contains_key("pro-xy-auto-responder");
    let section = root
        .entry("pro-xy-auto-responder")
        .or_insert_with(|| serde_json::json!({"disabled": false, "responses": []}));
    if !section.is_object() {
        *section = serde_json::json!({"disabled": false, "responses": []});
    }
    let off = section
        .get("disabled")
        .and_then(|d| d.as_bool())
        .unwrap_or(false);
    match section.get_mut("responses").and_then(|r| r.as_array_mut()) {
        Some(list) => list.insert(0, rule),
        None => section["responses"] = serde_json::json!([rule]),
    }
    match app.set_config(config) {
        Ok(()) => {
            app.settings.view = View::AutoResponder;
            app.save_settings();
            app.flash(if off && !fresh {
                format!("Saved {target}; the auto responder is switched off")
            } else {
                format!("Saved {target}")
            });
        }
        Err(e) => app.flash(format!("Not saved: {e}")),
    }
}

/// Names of the URL replace rules that are switched on, for the window title.
pub fn active_replaces(config: &serde_json::Value) -> Vec<String> {
    let Some(section) = config.get("pro-xy-url-replace").and_then(|s| s.as_object()) else {
        return vec![];
    };
    if section
        .get("disabled")
        .and_then(|d| d.as_bool())
        .unwrap_or(false)
    {
        return vec![];
    }
    section
        .get("replaces")
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
        .filter(|r| !r.get("disabled").and_then(|d| d.as_bool()).unwrap_or(false))
        .map(|r| {
            r.get("name")
                .and_then(|n| n.as_str())
                .filter(|n| !n.is_empty())
                .or_else(|| r.get("pattern").and_then(|p| p.as_str()))
                .unwrap_or("unnamed")
                .to_owned()
        })
        .collect()
}

pub fn open_in_system(path: &Path) -> Result<(), String> {
    if !path.exists() {
        if path.extension().is_none() {
            std::fs::create_dir_all(path).map_err(|e| format!("{}: {e}", path.display()))?;
        } else {
            return Err(format!("{} doesn't exist yet", path.display()));
        }
    }
    std::process::Command::new("xdg-open")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Cannot open {}: {e}", path.display()))
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // This machine's proxy keeps running while a remote one is on view: drop its events.
        let showing_local = self.remote.is_none();
        let store = &mut self.store;
        self.control.poll(|event| {
            if showing_local {
                store.apply(event);
            }
        });
        self.poll_remote();
        if self.control.sync_reloads() {
            self.flash("Config reloaded from ~/.pro-xyrc.json");
        }
        self.store.poll();
        composer::poll(self);
        if let Some(rx) = &self.export_rx
            && let Ok(msg) = rx.try_recv()
        {
            self.export_rx = None;
            if let Some(m) = msg {
                self.flash(m);
            }
        }
        if let Some(ex) = self.selected.and_then(|seq| self.store.get(seq))
            && (self.held.as_ref().is_none_or(|h| h.seq != ex.seq)
                || self.store.version != self.list.held_version)
        {
            self.held = Some(ex.clone());
            self.list.held_version = self.store.version;
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(3))
        {
            self.notice = None;
        }

        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(4.0);
            self.top_bar(ui);
            ui.add_space(2.0);
        });
        let width = ui.available_width();
        let list_width = (self.settings.split * width).clamp(240.0, (width - 260.0).max(240.0));
        let panel = egui::Panel::left("list")
            .resizable(true)
            .default_size(list_width)
            .size_range(200.0..=(width - 200.0).max(200.0))
            .show(ui, |ui| list::show(self, ui));
        let new_split = (panel.response.rect.width() / width).clamp(0.15, 0.85);
        if (new_split - self.settings.split).abs() > 0.01 && !ui.ctx().egui_is_using_pointer() {
            self.settings.split = new_split;
            self.save_settings();
        }
        egui::CentralPanel::default().show(ui, |ui| {
            self.tabs(ui);
            match self.settings.view {
                View::Inspector => inspector::show(self, ui),
                View::Composer => composer::show(self, ui),
                View::UrlReplace => config_lists::show(self, ui, &config_lists::URL_REPLACE),
                View::AutoResponder => config_lists::show(self, ui, &config_lists::AUTO_RESPONDER),
                View::Delay => config_lists::show(self, ui, &config_lists::DELAY),
                View::Config => raw_config::show(self, ui),
                View::Logs => logs::show(self, ui),
            }
        });
        self.dialogs(&ctx);
        config_lists::dialogs(self, &ctx);
        raw_config::dialogs(self, &ctx);
        setup::dialog(self, &ctx);
        compare::dialog(self, &ctx);
        import::dialog(self, &ctx);
        import::dropped(self, &ctx);
        self.window_title(&ctx);
        self.screenshot(&ctx);
        // Keep pulling events while the proxy runs and decodes finish.
        if matches!(self.control.status, Status::Running { .. }) || self.remote.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_settings();
        self.control.stop();
    }
}

#[cfg(test)]
mod click_tests;
