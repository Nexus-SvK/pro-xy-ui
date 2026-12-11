//! The composer: edit a request and send it through the proxy (in-process: same plugins,
//! and it shows in the request list). Replay uses the same path.

use std::sync::mpsc;

use bytes::Bytes;
use eframe::egui;

use super::App;
use super::list::status_line;
use crate::compose::{Outgoing, SAMPLE_REQUEST, parse_request};
use crate::decode::{DecodeInput, decode_body};
use crate::settings::Settings;
use crate::store::{header, media_type};

pub struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    text: Option<String>,
    flags: Vec<String>,
    millis: u64,
}

enum Purpose {
    Composer,
    Replay,
}

pub struct ComposerState {
    pending: Option<(Purpose, mpsc::Receiver<Result<Answer, String>>)>,
    answer: Option<Result<Answer, String>>,
}

impl ComposerState {
    pub fn new(settings: &Settings) -> Self {
        let _ = settings;
        Self {
            pending: None,
            answer: None,
        }
    }
}

/// Starts sending `request` through the running proxy.
fn send(app: &mut App, request: Outgoing, purpose: Purpose) {
    // Through the proxy on view: in-process here, or over HTTP to the remote machine's proxy.
    let local = app.control.proxy().cloned();
    let remote = app.remote_addr();
    if !app.can_send() || (local.is_none() && remote.is_none()) {
        app.flash("The proxy isn't running.");
        return;
    }
    let limit = app.settings.body_limit_kb * 1024;
    let (tx, rx) = mpsc::channel();
    let ctx_wake = super::wake_for(&app.ctx_for_wake);
    app.control.runtime().spawn(async move {
        let sent = match remote {
            Some(addr) => {
                crate::remote::send_through(
                    addr,
                    request.method,
                    request.url,
                    request.headers,
                    Bytes::from(request.body),
                    limit,
                )
                .await
            }
            None => {
                let proxy = local.expect("INFALLIBLE: checked above that one of the two is set");
                proxy
                    .send(
                        &request.method,
                        &request.url,
                        &request.headers,
                        Bytes::from(request.body),
                        limit,
                    )
                    .await
            }
        };
        let result = sent.map(|sent| {
            let decoded = decode_body(&DecodeInput {
                bytes: &sent.body,
                media_type: &media_type(&sent.headers),
                charset: None,
                encoding: header(&sent.headers, "content-encoding"),
                max_chars: limit,
                partial: sent.truncated,
            });
            Answer {
                status: sent.status,
                headers: sent.headers,
                text: decoded.text,
                flags: decoded.flags,
                millis: sent.millis,
            }
        });
        let _ = tx.send(result);
        ctx_wake();
    });
    app.composer.pending = Some((purpose, rx));
}

pub fn replay(app: &mut App, request: Outgoing) {
    send(app, request, Purpose::Replay);
}

/// Picks up a finished send (every frame, so replays report while another view is open).
pub fn poll(app: &mut App) {
    let Some((purpose, rx)) = &app.composer.pending else {
        return;
    };
    let Ok(result) = rx.try_recv() else { return };
    match purpose {
        Purpose::Replay => match &result {
            Ok(a) => app.flash(format!("Replayed: {} in {} ms", a.status, a.millis)),
            Err(e) => app.flash(format!("Replay failed: {e}")),
        },
        Purpose::Composer => app.composer.answer = Some(result),
    }
    app.composer.pending = None;
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    if app.settings.composer_text.is_empty() {
        app.settings.composer_text = SAMPLE_REQUEST.to_owned();
    }
    let parsed = parse_request(&app.settings.composer_text);
    let height = (ui.available_height() * 0.4).max(120.0);
    let edit = egui::ScrollArea::vertical()
        .id_salt("composer-text")
        .max_height(height)
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut app.settings.composer_text)
                    .code_editor()
                    .desired_width(f32::INFINITY)
                    .desired_rows(10),
            )
        });
    if edit.inner.lost_focus() {
        app.save_settings();
    }
    let send_now = edit.inner.has_focus()
        && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));
    ui.horizontal_wrapped(|ui| {
        let running = app.can_send();
        let sending = app.composer.pending.is_some();
        let can = running && parsed.is_ok() && !sending;
        let clicked = ui.add_enabled(can, egui::Button::new(if sending { "Sending…" } else { "Send" })).on_hover_text("Ctrl+Enter").clicked();
        if (clicked || (send_now && can))
            && let Ok(req) = parsed.clone()
        {
            app.save_settings();
            send(app, req, Purpose::Composer);
        }
        if ui.button("Load sample").clicked() {
            app.settings.composer_text = SAMPLE_REQUEST.to_owned();
        }
        match &parsed {
            Err((line, e)) => {
                ui.colored_label(egui::Color32::from_rgb(214, 69, 69), format!("Line {line}: {e}"));
            }
            Ok(_) if !running => {
                ui.weak(if app.is_local() { "Start the proxy to send." } else { "Not connected to the remote proxy." });
            }
            Ok(_) => {
                ui.weak("Sent through the proxy (its plugins apply), so it also shows in the request list.");
            }
        }
    });
    ui.separator();
    match &app.composer.answer {
        None => {
            ui.weak("Format: METHOD URL, then one name: value header per line, a blank line, and the body. Right-click a request in the list and choose Compose to start from it.");
        }
        Some(Err(e)) => {
            ui.colored_label(egui::Color32::from_rgb(214, 69, 69), e);
        }
        Some(Ok(a)) => {
            ui.horizontal(|ui| {
                ui.strong("RESPONSE");
                ui.weak(format!("{} ms", a.millis));
            });
            let mut text = status_line(a.status);
            for (k, v) in &a.headers {
                text.push_str(&format!("\n{k}: {v}"));
            }
            text.push_str("\n\n");
            if !a.flags.is_empty() {
                text.push_str(&a.flags.join(" "));
                text.push('\n');
            }
            text.push_str(a.text.as_deref().unwrap_or(""));
            egui::ScrollArea::both()
                .id_salt("composer-answer")
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(text).monospace())
                            .selectable(true)
                            .wrap_mode(egui::TextWrapMode::Wrap),
                    );
                });
        }
    }
}
