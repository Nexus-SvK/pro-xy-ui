//! Compare two captured requests: a line diff of their responses (status, headers, body as
//! the inspector shows it, JSON formatted and sorted), and optionally of the requests too.
//! Mark one in the row menu, then choose "Compare with marked request" on another.

use eframe::egui;

use super::App;
use super::list::{body_text, request_head, response_head};
use crate::store::Exchange;

#[derive(Default)]
pub struct CompareState {
    /// The marked request, as it was when marked (it may leave the list later).
    marked: Option<Exchange>,
    open: Option<Comparison>,
    include_request: bool,
}

struct Comparison {
    a: Exchange,
    b: Exchange,
    include_request: bool,
    lines: Vec<(char, String)>,
    changed: usize,
}

impl CompareState {
    pub fn marked_seq(&self) -> Option<u64> {
        self.marked.as_ref().map(|ex| ex.seq)
    }

    pub fn mark(&mut self, ex: Exchange) {
        self.marked = Some(ex);
    }

    /// Opens the comparison of the marked request (A) with `b`.
    pub fn open_with(&mut self, b: Exchange) {
        if let Some(a) = self.marked.clone() {
            self.open = Some(Comparison::new(a, b, self.include_request));
        }
    }
}

/// The text that is compared: the response, after the request when `include_request`.
pub fn compared_text(ex: &Exchange, include_request: bool) -> String {
    let response = format!("{}\n\n{}", response_head(ex), body_text(&ex.res));
    if include_request {
        format!(
            "{}\n\n{}\n\n{response}",
            request_head(ex),
            body_text(&ex.req)
        )
    } else {
        response
    }
}

impl Comparison {
    fn new(a: Exchange, b: Exchange, include_request: bool) -> Self {
        let lines = super::raw_config::diff_lines(
            &compared_text(&a, include_request),
            &compared_text(&b, include_request),
        );
        let changed = lines.iter().filter(|(t, _)| *t == '-' || *t == '+').count();
        Self {
            a,
            b,
            include_request,
            lines,
            changed,
        }
    }
}

fn describe(ex: &Exchange) -> String {
    let status = ex.status.map_or("…".to_owned(), |s| s.to_string());
    format!("{} {} -> {status}", ex.method, ex.url)
}

pub fn dialog(app: &mut App, ctx: &egui::Context) {
    let Some(cmp) = app.compare.open.as_mut() else {
        return;
    };
    let screen = ctx.content_rect();
    let (width, height) = (screen.width() * 0.85, screen.height() * 0.8);
    let mut close = false;
    let mut rebuild = None;
    let modal = egui::Modal::new(egui::Id::unique("compare")).show(ctx, |ui| {
        ui.set_width(width);
        ui.heading("Compare responses");
        let red = egui::Color32::from_rgb(214, 69, 69);
        let green = egui::Color32::from_rgb(31, 157, 85);
        ui.horizontal(|ui| {
            ui.colored_label(red, "− A (marked):");
            ui.add(egui::Label::new(egui::RichText::new(describe(&cmp.a)).monospace()).truncate());
        });
        ui.horizontal(|ui| {
            ui.colored_label(green, "+ B:");
            ui.add(egui::Label::new(egui::RichText::new(describe(&cmp.b)).monospace()).truncate());
        });
        ui.horizontal(|ui| {
            let mut include = cmp.include_request;
            if ui
                .checkbox(&mut include, "Compare the requests too")
                .changed()
            {
                rebuild = Some(include);
            }
            if cmp.changed == 0 {
                ui.weak("The two are the same.");
            } else {
                ui.weak(format!(
                    "{} changed {}; unchanged stretches are folded.",
                    cmp.changed,
                    if cmp.changed == 1 { "line" } else { "lines" }
                ));
            }
        });
        ui.separator();
        let row_height = ui.text_style_height(&egui::TextStyle::Monospace) + 2.0;
        egui::ScrollArea::both()
            .id_salt("compare-lines")
            .max_height(height - 140.0)
            .auto_shrink([false, true])
            .show_rows(ui, row_height, cmp.lines.len(), |ui, range| {
                for (tag, text) in &cmp.lines[range] {
                    let (color, prefix) = match tag {
                        '+' => (green, "+ "),
                        '-' => (red, "− "),
                        '…' => (ui.visuals().weak_text_color(), "  "),
                        _ => (ui.visuals().text_color(), "  "),
                    };
                    let text = if *tag == '…' {
                        format!("{prefix}… {text}")
                    } else {
                        format!("{prefix}{text}")
                    };
                    ui.add(
                        egui::Label::new(egui::RichText::new(text).monospace().color(color))
                            .extend(),
                    );
                }
            });
        ui.separator();
        if ui.button("Close").clicked() {
            close = true;
        }
    });
    if let Some(include) = rebuild {
        app.compare.include_request = include;
        if let Some(c) = app.compare.open.take() {
            app.compare.open = Some(Comparison::new(c.a, c.b, include));
        }
    }
    if close || modal.should_close() {
        app.compare.open = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{BodyState, Store};
    use bytes::Bytes;
    use pro_xy::events::Event;
    use std::sync::Arc;

    fn exchange(url: &str, status: u16, body: &str) -> Exchange {
        let mut s = Store::new(10, 1 << 20, Arc::new(|| {}));
        s.apply(Event::Request {
            id: 1,
            method: "GET".into(),
            url: url.into(),
            orig_url: None,
            headers: vec![("accept".into(), "*/*".into())],
            body: Bytes::new(),
        });
        s.apply(Event::Response {
            id: 1,
            status,
            headers: vec![("content-type".into(), "application/json".into())],
        });
        s.apply(Event::Chunk {
            id: 1,
            data: Bytes::from(body.to_owned()),
        });
        s.apply(Event::End {
            id: 1,
            bytes: body.len() as u64,
            aborted: false,
        });
        for _ in 0..200 {
            s.poll();
            if s.rows()[0].res.state == BodyState::Done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        s.rows()[0].clone()
    }

    #[test]
    fn compares_formatted_responses_line_by_line() {
        // Key order differs but the JSON is formatted and sorted first, so only the real
        // change shows.
        let a = exchange("http://a.test/x", 200, r#"{"b":1,"a":"same"}"#);
        let b = exchange("http://b.test/x", 404, r#"{"a":"same","b":2}"#);
        let cmp = Comparison::new(a.clone(), b, false);
        let changed: Vec<String> = cmp
            .lines
            .iter()
            .filter(|(t, _)| *t != ' ' && *t != '…')
            .map(|(t, l)| format!("{t}{}", l.trim()))
            .collect();
        assert_eq!(
            changed,
            ["-200 OK", "+404 Not Found", "-\"b\": 1", "+\"b\": 2"]
        );
        assert_eq!(cmp.changed, 4);
        // The same response twice: nothing changed.
        assert_eq!(Comparison::new(a.clone(), a, false).changed, 0);
    }

    #[test]
    fn the_requests_are_compared_only_when_asked() {
        let a = exchange("http://a.test/x", 200, "{}");
        let b = exchange("http://b.test/x", 200, "{}");
        assert_eq!(Comparison::new(a.clone(), b.clone(), false).changed, 0);
        let with = Comparison::new(a, b, true);
        assert!(
            with.lines
                .iter()
                .any(|(t, l)| *t == '-' && l == "GET http://a.test/x"),
            "{:?}",
            with.lines
        );
    }
}
