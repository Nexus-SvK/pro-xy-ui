//! The selected request and response: headers, flags and decoded bodies, with Ctrl+F find.
//! Text is split into display lines (wrapped at the panel width) and only the lines in view
//! are laid out, so a 1 MB body scrolls as cheaply as a short one.

use std::sync::Arc;

use eframe::egui;
use egui::text::{LayoutJob, TextFormat};

use super::App;
use super::list::{request_head, response_head, row_menu};
use crate::store::{Body, BodyState, Exchange};

const MAX_MATCHES: usize = 5000;

#[derive(Default)]
pub struct InspectorState {
    find_open: bool,
    find_focus: bool,
    term: String,
    current: usize,
    jump: bool,
    doc: Option<(DocKey, Doc)>,
}

#[derive(Clone, PartialEq)]
struct DocKey {
    seq: u64,
    states: (BodyState, BodyState),
    lens: (usize, usize, usize),
    status: Option<u16>,
    width: usize,
    term: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Heading,
    Text,
    Note,
}

struct Line {
    block: usize,
    start: usize,
    end: usize,
    kind: Kind,
}

struct Doc {
    blocks: Vec<Arc<str>>,
    lines: Vec<Line>,
    /// (block, start, end) of each match, in order.
    matches: Vec<(usize, usize, usize)>,
    more: bool,
}

fn body_block(body: &Body, waiting: &str) -> (Arc<str>, Kind) {
    match body.state {
        BodyState::Streaming => (Arc::from(waiting), Kind::Note),
        BodyState::Decoding => (Arc::from("(decoding…)"), Kind::Note),
        BodyState::Done => (
            body.text.clone().unwrap_or_else(|| Arc::from("")),
            Kind::Text,
        ),
    }
}

/// Case-insensitive (ASCII) search for `term` in `hay`.
fn find_all(hay: &str, term: &str, block: usize, out: &mut Vec<(usize, usize, usize)>) -> bool {
    let (h, t) = (hay.as_bytes(), term.as_bytes());
    if t.is_empty() || t.len() > h.len() {
        return false;
    }
    let mut i = 0;
    while i + t.len() <= h.len() {
        if h[i..i + t.len()].eq_ignore_ascii_case(t)
            && hay.is_char_boundary(i)
            && hay.is_char_boundary(i + t.len())
        {
            if out.len() >= MAX_MATCHES {
                return true;
            }
            out.push((block, i, i + t.len()));
            i += t.len();
        } else {
            i += 1;
        }
    }
    false
}

fn build(ex: &Exchange, width: usize, term: &str) -> Doc {
    let req_head: Arc<str> = Arc::from(request_head(ex));
    let (req_body, req_kind) = body_block(&ex.req, "(receiving…)");
    let res_head: Arc<str> = Arc::from(if ex.status.is_some() {
        response_head(ex)
    } else {
        if ex.imported.is_some() {
            "No response (imported)".to_owned()
        } else {
            "Waiting for the response…".to_owned()
        }
    });
    let (res_body, res_kind) = if ex.status.is_some() {
        body_block(&ex.res, "(waiting for the response body…)")
    } else {
        (Arc::from(""), Kind::Note)
    };
    let flags = |b: &Body| -> Arc<str> { Arc::from(b.flags.join(" ")) };
    let blocks: Vec<Arc<str>> = vec![
        Arc::from("REQUEST"),
        req_head,
        flags(&ex.req),
        req_body,
        Arc::from("RESPONSE"),
        res_head,
        flags(&ex.res),
        res_body,
    ];
    let kinds = [
        Kind::Heading,
        Kind::Text,
        Kind::Note,
        req_kind,
        Kind::Heading,
        if ex.status.is_some() {
            Kind::Text
        } else {
            Kind::Note
        },
        Kind::Note,
        res_kind,
    ];
    let mut lines = Vec::new();
    for (b, text) in blocks.iter().enumerate() {
        if text.is_empty() {
            continue;
        }
        if b == 4 {
            lines.push(Line {
                block: 0,
                start: 0,
                end: 0,
                kind: Kind::Text,
            }); // a blank line between the two
        }
        let mut offset = 0;
        for raw_line in text.split('\n') {
            // Wrap long lines into rows of `width` characters.
            let mut start = offset;
            let mut count = 0;
            for (i, _) in raw_line.char_indices() {
                if count == width {
                    lines.push(Line {
                        block: b,
                        start,
                        end: offset + i,
                        kind: kinds[b],
                    });
                    start = offset + i;
                    count = 0;
                }
                count += 1;
            }
            lines.push(Line {
                block: b,
                start,
                end: offset + raw_line.len(),
                kind: kinds[b],
            });
            offset += raw_line.len() + 1;
        }
    }
    let mut matches = Vec::new();
    let mut more = false;
    if !term.is_empty() {
        for b in [1, 3, 5, 7] {
            if kinds[b] == Kind::Text && find_all(&blocks[b], term, b, &mut matches) {
                more = true;
                break;
            }
        }
    }
    Doc {
        blocks,
        lines,
        matches,
        more,
    }
}

impl InspectorState {
    /// The find bar's text, when it is open.
    #[cfg(test)]
    pub fn find_term(&self) -> Option<&str> {
        self.find_open.then_some(self.term.as_str())
    }

    /// Mirrors the list's search in Ctrl+F, so the request on view shows where it matched;
    /// closes the find bar when the search that opened it is cleared.
    pub fn follow_search(&mut self, before: &str, now: &str) {
        let now = now.trim();
        if !now.is_empty() {
            self.find_open = true;
            self.term = now.to_owned();
            self.current = 0;
            self.jump = true;
        } else if self.find_open && self.term == before.trim() {
            self.find_open = false;
            self.term.clear();
        }
    }
}

fn find_bar(app: &mut App, ui: &mut egui::Ui, count: usize, more: bool) {
    ui.horizontal(|ui| {
        let edit = ui.add(
            egui::TextEdit::singleline(&mut app.inspector.term)
                .hint_text("Find in inspector")
                .desired_width(ui.available_width() - 200.0),
        );
        if std::mem::take(&mut app.inspector.find_focus) {
            edit.request_focus();
        }
        if edit.changed() {
            app.inspector.current = 0;
            app.inspector.jump = true;
        }
        let (enter, shift, esc) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::Enter),
                i.modifiers.shift,
                i.key_pressed(egui::Key::Escape),
            )
        });
        if edit.lost_focus() && enter && count > 0 {
            app.inspector.current = if shift {
                (app.inspector.current + count - 1) % count
            } else {
                (app.inspector.current + 1) % count
            };
            app.inspector.jump = true;
            edit.request_focus();
        }
        if !app.inspector.term.is_empty() {
            ui.label(format!(
                "{} of {count}{}",
                if count > 0 {
                    app.inspector.current + 1
                } else {
                    0
                },
                if more { "+" } else { "" }
            ));
        }
        if ui
            .add_enabled(count > 0, egui::Button::new("⬆"))
            .on_hover_text("Previous (Shift+Enter)")
            .clicked()
        {
            app.inspector.current = (app.inspector.current + count - 1) % count;
            app.inspector.jump = true;
        }
        if ui
            .add_enabled(count > 0, egui::Button::new("⬇"))
            .on_hover_text("Next (Enter)")
            .clicked()
        {
            app.inspector.current = (app.inspector.current + 1) % count;
            app.inspector.jump = true;
        }
        if ui.button("×").on_hover_text("Close (Esc)").clicked() || (esc && edit.has_focus()) {
            app.inspector.find_open = false;
            app.inspector.term.clear();
        }
    });
    ui.separator();
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
        app.inspector.find_open = true;
        app.inspector.find_focus = true;
    }
    let (ex, dropped) = app.current();
    let Some(ex) = ex.cloned() else {
        ui.weak("Select a request on the left to inspect it.");
        return;
    };
    let font = egui::FontId::monospace(12.5);
    let row_height = ui.fonts_mut(|f| f.row_height(&font)) + 2.0;
    let char_width = ui.fonts_mut(|f| f.glyph_width(&font, 'x')).max(1.0);
    let width = ((ui.available_width() - 24.0) / char_width)
        .floor()
        .max(20.0) as usize;
    let term = if app.inspector.find_open {
        app.inspector.term.clone()
    } else {
        String::new()
    };
    let key = DocKey {
        seq: ex.seq,
        states: (ex.req.state, ex.res.state),
        lens: (
            ex.req.text.as_deref().map_or(0, str::len),
            ex.res.text.as_deref().map_or(0, str::len),
            ex.res_headers.len(),
        ),
        status: ex.status,
        width,
        term: term.clone(),
    };
    if app.inspector.doc.as_ref().is_none_or(|(k, _)| *k != key) {
        app.inspector.doc = Some((key, build(&ex, width, &term)));
    }
    let (count, more) = app
        .inspector
        .doc
        .as_ref()
        .map_or((0, false), |(_, d)| (d.matches.len(), d.more));
    if app.inspector.current >= count.max(1) {
        app.inspector.current = 0;
    }
    if app.inspector.find_open {
        find_bar(app, ui, count, more);
    }
    if dropped {
        ui.colored_label(
            egui::Color32::from_rgb(214, 158, 46),
            "This request has left the list (row limit); showing what was captured.",
        );
    }

    let (_, doc) = app
        .inspector
        .doc
        .as_ref()
        .expect("INFALLIBLE: built just above");
    let mut scroll = egui::ScrollArea::both()
        .auto_shrink(false)
        .id_salt("inspector");
    if std::mem::take(&mut app.inspector.jump)
        && let Some(&(b, start, _)) = doc.matches.get(app.inspector.current)
        && let Some(line) = doc
            .lines
            .iter()
            .position(|l| l.block == b && l.start <= start && start <= l.end)
    {
        scroll = scroll.vertical_scroll_offset((line as f32 * row_height - 120.0).max(0.0));
    }
    let visuals = ui.visuals().clone();
    let current = app.inspector.current;
    let output = scroll.show_rows(ui, row_height, doc.lines.len(), |ui, range| {
        for line in &doc.lines[range] {
            let text = &doc.blocks[line.block][line.start..line.end];
            let color = match line.kind {
                Kind::Heading => visuals.weak_text_color(),
                Kind::Note => visuals.weak_text_color(),
                Kind::Text => visuals.text_color(),
            };
            let mut job = LayoutJob::default();
            let plain = TextFormat {
                font_id: font.clone(),
                color,
                ..Default::default()
            };
            let mut at = line.start;
            for (i, &(b, s, e)) in doc.matches.iter().enumerate() {
                if b != line.block || e <= line.start || s >= line.end {
                    continue;
                }
                let (s, e) = (s.max(line.start), e.min(line.end));
                if s > at {
                    job.append(&doc.blocks[b][at..s], 0.0, plain.clone());
                }
                let bg = if i == current {
                    egui::Color32::from_rgb(245, 158, 11)
                } else {
                    egui::Color32::from_rgb(253, 230, 138)
                };
                job.append(
                    &doc.blocks[b][s..e],
                    0.0,
                    TextFormat {
                        background: bg,
                        color: egui::Color32::BLACK,
                        ..plain.clone()
                    },
                );
                at = e;
            }
            if at < line.end || line.start == line.end {
                job.append(&doc.blocks[line.block][at..line.end], 0.0, plain.clone());
            }
            if line.kind == Kind::Heading {
                job = LayoutJob::simple_singleline(
                    text.to_owned(),
                    egui::FontId::proportional(11.5),
                    color,
                );
            }
            ui.add(
                egui::Label::new(job)
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(true),
            );
        }
    });
    let area = ui.interact(
        output.inner_rect,
        egui::Id::unique("inspector-menu"),
        egui::Sense::click(),
    );
    let mut actions = Vec::new();
    let running = app.can_send();
    let local = app.is_local();
    let marked = app.compare.marked_seq();
    area.context_menu(|ui| row_menu(ui, &ex, running, local, marked, &mut actions));
    super::apply_actions(app, ui.ctx(), actions);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_case_insensitively_and_stops_at_the_limit() {
        let mut out = Vec::new();
        assert!(!find_all("Content-Type: JSON; json", "json", 3, &mut out));
        assert_eq!(out, [(3, 14, 18), (3, 20, 24)]);
        let mut many = Vec::new();
        assert!(find_all(&"a".repeat(MAX_MATCHES + 5), "a", 1, &mut many));
        assert_eq!(many.len(), MAX_MATCHES);
        let mut none = Vec::new();
        assert!(!find_all("café", "é", 1, &mut none) && none.len() == 1);
    }

    #[test]
    fn follows_the_list_search_and_lets_go_when_it_is_cleared() {
        let mut s = InspectorState::default();
        s.follow_search("", "ord");
        s.follow_search("ord", "ord-1");
        assert!(s.find_open && s.term == "ord-1");
        s.follow_search("ord-1", "");
        assert!(!s.find_open && s.term.is_empty());
        // A find the user typed in the inspector stays when the list search is cleared.
        s.find_open = true;
        s.term = "token".into();
        s.follow_search("x", "");
        assert!(s.find_open && s.term == "token");
    }
}
