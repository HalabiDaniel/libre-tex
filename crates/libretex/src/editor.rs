//! The code editor: a syntax-highlighted `TextEdit` with a line-number
//! gutter, LaTeX-aware autocompletion and smart keystroke handling
//! (auto-closing pairs, `\begin`/`\end`, list continuation, indentation,
//! comment toggling), plus find & replace.

use egui::text::{CCursor, CCursorRange};
use egui::{Align, Event, FontId, Key, Modifiers, TextEdit};
use libretex_core::completion::{self, Item, apply_snippet, context_at, is_word_boundary};
use libretex_core::editing::{self, INDENT, Selection};
use libretex_core::structure::ProjectSymbols;
use libretex_core::text::{byte_of_char, char_of_line, line_col_of_char};

use crate::document::Document;

#[derive(Default)]
pub struct FindState {
    pub open: bool,
    pub query: String,
    pub replacement: String,
    pub match_case: bool,
    /// Char ranges of matches in the active document.
    matches: Vec<(usize, usize)>,
    current: usize,
    matches_for: u64,
    focus_query: bool,
}

impl FindState {
    pub fn open(&mut self, initial: Option<String>) {
        self.open = true;
        self.focus_query = true;
        if let Some(q) = initial.filter(|q| !q.is_empty() && !q.contains('\n')) {
            self.query = q;
        }
        self.matches_for = 0;
    }

    fn refresh(&mut self, text: &str) {
        let key = crate::document::hash_text(&format!("{}{}{text}", self.query, self.match_case));
        if key == self.matches_for {
            return;
        }
        self.matches_for = key;
        self.matches.clear();
        if self.query.is_empty() {
            return;
        }
        let (hay, needle) = if self.match_case {
            (text.to_string(), self.query.clone())
        } else {
            (text.to_lowercase(), self.query.to_lowercase())
        };
        // Lowercasing can change byte lengths for some scripts; fall back to
        // case-sensitive search when it does.
        let (hay, needle) = if hay.len() == text.len() {
            (hay, needle)
        } else {
            (text.to_string(), self.query.clone())
        };
        let mut from = 0;
        while let Some(p) = hay[from..].find(&needle) {
            let b = from + p;
            let s = hay[..b].chars().count();
            let e = s + needle.chars().count();
            self.matches.push((s, e));
            from = b + needle.len().max(1);
        }
        if self.current >= self.matches.len() {
            self.current = 0;
        }
    }
}

/// Autocompletion popup state of one document.
#[derive(Default)]
pub struct Completion {
    open: bool,
    items: Vec<Item>,
    selected: usize,
    /// Char range of the word being completed.
    word: (usize, usize),
    /// Escape was pressed for the word starting here; stay closed for it.
    dismissed_at: Option<usize>,
    /// Ctrl+Space was pressed.
    forced: bool,
}

impl Completion {
    fn close(&mut self) {
        self.open = false;
        self.items.clear();
        self.selected = 0;
    }

    /// Recomputes suggestions for the word ending at `cursor`.
    fn refresh(&mut self, text: &str, cursor: usize, symbols: &ProjectSymbols) {
        let before_byte = byte_of_char(text, cursor);
        let before = &text[..before_byte];
        let word_start_byte = before
            .char_indices()
            .rev()
            .find(|&(_, c)| is_word_boundary(c))
            .map_or(0, |(i, c)| i + c.len_utf8());
        let start = cursor - before[word_start_byte..].chars().count();
        if self.dismissed_at.is_some_and(|d| d != start) {
            self.dismissed_at = None;
        }
        if self.dismissed_at == Some(start) && !self.forced {
            self.close();
            return;
        }
        self.forced = false;
        let previous = self.items.get(self.selected).map(|i| i.insert.clone());
        self.word = (start, cursor);
        self.items = completion::suggest(&context_at(before), symbols);
        let typed = &before[word_start_byte..];
        if self.items.len() == 1 && self.items[0].insert == typed {
            self.items.clear();
        }
        self.selected = previous
            .and_then(|p| self.items.iter().position(|i| i.insert == p))
            .unwrap_or(0);
        self.open = !self.items.is_empty();
    }
}

/// Replaces the word with the chosen item and expands its snippet.
fn accept(doc: &mut Document, index: usize, ctx: &egui::Context) {
    let Some(item) = doc.completion.items.get(index).cloned() else {
        return;
    };
    let (ws, we) = doc.completion.word;
    let bs = byte_of_char(&doc.text, ws);
    let be = byte_of_char(&doc.text, we);
    doc.text.replace_range(bs..be, &item.insert);
    let cursor = ws + item.insert.chars().count();
    let cursor = apply_snippet(&mut doc.text, cursor, &item);
    set_selection(ctx, doc.id, Selection::caret(cursor));
    doc.completion.close();
    doc.last_edit = Some(std::time::Instant::now());
}

pub struct EditorSettings {
    pub font_size: f32,
    pub word_wrap: bool,
    pub line_numbers: bool,
}

/// Shows the editor for `doc`. Returns true if the text changed.
pub fn editor_ui(
    ui: &mut egui::Ui,
    doc: &mut Document,
    symbols: &ProjectSymbols,
    settings: &EditorSettings,
    find: &mut FindState,
) -> bool {
    let mut changed = false;
    if find.open {
        changed |= find_bar(ui, doc, find);
    }

    let ctx = ui.ctx().clone();
    let id = doc.id;
    let font = FontId::monospace(settings.font_size);

    // Pending selection (find) or jump (diagnostics / outline).
    if let Some(line) = doc.pending_goto {
        let c = char_of_line(&doc.text, line);
        doc.pending_select = Some((c, c));
    }

    changed |= handle_keys(ui, doc);

    let line_count = doc.text.matches('\n').count() + 1;
    let digits = line_count.to_string().len().max(2) as f32;
    let char_w = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    let gutter = if settings.line_numbers {
        digits * char_w + 18.0
    } else {
        6.0
    };

    let mut scroll_target: Option<egui::Rect> = None;
    let doc_hl = &mut doc.highlighter;
    let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
        doc_hl.layout(ui, buf.as_str(), wrap, &font)
    };

    let scroll = if settings.word_wrap {
        egui::ScrollArea::vertical()
    } else {
        egui::ScrollArea::both()
    };
    let output = scroll
        .id_salt(("editor-scroll", id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut edit = TextEdit::multiline(&mut doc.text)
                .id(id)
                .code_editor()
                .lock_focus(true)
                // The margin must live on the frame: TextEdit ignores
                // `.margin()` when a custom frame is set.
                .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                    left: gutter.min(120.0) as i8,
                    right: 4,
                    top: 4,
                    bottom: 40,
                }))
                .layouter(&mut layouter);
            edit = if settings.word_wrap {
                edit.desired_width(ui.available_width())
            } else {
                edit.desired_width(f32::INFINITY)
            };
            let min_h = ui.available_height();
            ui.set_min_height(min_h);
            let out = edit.show(ui);

            // Line numbers in the left margin.
            let te = &out;
            if settings.line_numbers {
                let painter = ui.painter();
                let clip = ui.clip_rect();
                let color = ui.visuals().weak_text_color();
                let current_line = doc_cursor_line(te);
                let mut line = 0usize;
                let mut at_line_start = true;
                for row in &te.galley.rows {
                    let y = te.galley_pos.y + row.pos.y;
                    let h = row.rect().height();
                    if at_line_start && y + h >= clip.top() && y <= clip.bottom() {
                        let c = if Some(line) == current_line {
                            ui.visuals().strong_text_color()
                        } else {
                            color
                        };
                        painter.text(
                            egui::pos2(te.galley_pos.x - 10.0, y),
                            egui::Align2::RIGHT_TOP,
                            (line + 1).to_string(),
                            FontId::monospace(settings.font_size * 0.9),
                            c,
                        );
                    }
                    at_line_start = row.ends_with_newline;
                    if row.ends_with_newline {
                        line += 1;
                    }
                }
            }
            out
        })
        .inner;

    let te = &output;
    if te.response.response.changed() {
        changed = true;
    }

    // Autocompletion: refresh after typing, close when the caret moves away.
    let focused = te.response.response.has_focus();
    let caret = te
        .cursor_range
        .filter(|r| r.primary == r.secondary)
        .map(|r| r.primary.index.0);
    match caret {
        Some(c) if focused && (changed || doc.completion.forced) => {
            doc.completion.refresh(&doc.text, c, symbols)
        }
        Some(c) if focused && c == doc.completion.word.1 => {}
        _ => {
            // Clicking an item briefly takes focus from the editor; keep the
            // popup while the pointer is on it so the click can land.
            let popup_layer = egui::LayerId::new(egui::Order::Foreground, id.with("completion"));
            let over_popup =
                ctx.pointer_latest_pos().and_then(|p| ctx.layer_id_at(p)) == Some(popup_layer);
            if !over_popup {
                doc.completion.close();
            }
        }
    }
    if doc.completion.open {
        let anchor = te
            .galley
            .pos_from_cursor(CCursor::new(doc.completion.word.0));
        let pos = te.galley_pos + anchor.left_bottom().to_vec2() + egui::vec2(-4.0, 2.0);
        if let Some(i) = completion_popup(ui.ctx(), id, pos, &doc.completion) {
            accept(doc, i, &ctx);
            ctx.memory_mut(|m| m.request_focus(id));
            changed = true;
        }
    }
    doc.popup_open = doc.completion.open;

    // Apply a pending selection and scroll to it.
    if let Some((a, b)) = doc.pending_select.take() {
        let mut state = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
        state.store(&ctx, id);
        if !find.open {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        let r = te.galley.pos_from_cursor(CCursor::new(b));
        scroll_target = Some(r.translate(te.galley_pos.to_vec2()));
        if doc.pending_goto.take().is_some() {
            // Keep the jump target visible on the next frame too (layout
            // may change once the scroll area moves).
            ctx.request_repaint();
        }
    }
    if let Some(r) = scroll_target {
        ui.scroll_to_rect(r.expand(40.0), Some(Align::Center));
    }

    if let Some(range) = te.cursor_range {
        doc.cursor_line_col = line_col_of_char(&doc.text, range.primary.index.0);
    }
    if changed {
        doc.last_edit = Some(std::time::Instant::now());
    }
    changed
}

/// Draws the suggestion list under the word. Returns a clicked item.
fn completion_popup(
    ctx: &egui::Context,
    id: egui::Id,
    pos: egui::Pos2,
    c: &Completion,
) -> Option<usize> {
    let mut clicked = None;
    egui::Area::new(id.with("completion"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .constrain(true)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(340.0);
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (i, item) in c.items.iter().enumerate() {
                            let selected = i == c.selected;
                            let r = ui
                                .horizontal(|ui| {
                                    let r = ui.add(
                                        egui::Button::selectable(
                                            selected,
                                            egui::RichText::new(&item.insert).monospace(),
                                        )
                                        .min_size(egui::vec2(ui.available_width() * 0.6, 0.0)),
                                    );
                                    ui.weak(&item.detail);
                                    r
                                })
                                .inner;
                            if selected {
                                r.scroll_to_me(None);
                            }
                            if r.clicked() {
                                clicked = Some(i);
                            }
                        }
                    });
                ui.weak("Up/Down choose · Enter/Tab accept · Esc close");
            });
        });
    clicked
}

fn doc_cursor_line(te: &egui::text_edit::TextEditOutput) -> Option<usize> {
    let range = te.cursor_range?;
    let idx = range.primary.index.0;
    // Count newlines in the galley text up to the cursor.
    Some(
        te.galley
            .job
            .text
            .chars()
            .take(idx)
            .filter(|&c| c == '\n')
            .count(),
    )
}

fn current_selection(ctx: &egui::Context, id: egui::Id) -> Option<Selection> {
    let state = egui::TextEdit::load_state(ctx, id)?;
    let r = state.cursor.char_range()?;
    Some(Selection {
        anchor: r.secondary.index.0,
        cursor: r.primary.index.0,
    })
}

fn set_selection(ctx: &egui::Context, id: egui::Id, sel: Selection) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange {
        primary: CCursor::new(sel.cursor),
        secondary: CCursor::new(sel.anchor),
        h_pos: None,
    }));
    state.store(ctx, id);
}

/// Intercepts keystrokes that the smart editor handles itself, before the
/// `TextEdit` sees them.
fn handle_keys(ui: &mut egui::Ui, doc: &mut Document) -> bool {
    let ctx = ui.ctx().clone();
    let id = doc.id;
    if !ctx.memory(|m| m.has_focus(id)) {
        return false;
    }
    let Some(mut sel) = current_selection(&ctx, id) else {
        return false;
    };
    let mut changed = false;

    // Popup navigation first: it owns arrows, Enter, Tab and Escape.
    let mut accept_index = None;
    ui.input_mut(|input| {
        let c = &mut doc.completion;
        input.events.retain(|event| {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if *key == Key::Space && modifiers.matches_logically(Modifiers::CTRL) {
                c.forced = true;
                return false;
            }
            if !c.open || c.items.is_empty() || !modifiers.is_none() {
                return true;
            }
            let n = c.items.len();
            match key {
                Key::ArrowDown => c.selected = (c.selected + 1) % n,
                Key::ArrowUp => c.selected = (c.selected + n - 1) % n,
                Key::Enter | Key::Tab => accept_index = Some(c.selected),
                Key::Escape => {
                    c.dismissed_at = Some(c.word.0);
                    c.close();
                }
                _ => return true,
            }
            false
        });
    });
    if let Some(i) = accept_index {
        accept(doc, i, &ctx);
        changed = true;
        sel = current_selection(&ctx, id).unwrap_or(sel);
    }
    if doc.completion.forced {
        ctx.request_repaint();
    }
    let popup_open = doc.completion.open;
    let text = &mut doc.text;

    ui.input_mut(|input| {
        input.events.retain(|event| {
            let handled: Option<Selection> = match event {
                Event::Text(t) => {
                    let mut chars = t.chars();
                    match (chars.next(), chars.next()) {
                        (Some(c), None) if "{[($}])".contains(c) => editing::on_char(text, sel, c),
                        _ => None,
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => match key {
                    Key::Enter if modifiers.is_none() && !popup_open => {
                        Some(editing::on_enter(text, sel))
                    }
                    Key::Backspace if modifiers.is_none() => editing::on_backspace(text, sel),
                    Key::Tab if !popup_open && !modifiers.command && !modifiers.alt => {
                        let (s, e) = sel.range();
                        let multi_line =
                            text[byte_of_char(text, s)..byte_of_char(text, e)].contains('\n');
                        if modifiers.shift {
                            Some(editing::outdent(text, sel))
                        } else if multi_line {
                            Some(editing::indent(text, sel))
                        } else {
                            // Soft tabs.
                            let bs = byte_of_char(text, s);
                            let be = byte_of_char(text, e);
                            text.replace_range(bs..be, INDENT);
                            Some(Selection::caret(s + INDENT.chars().count()))
                        }
                    }
                    Key::Slash if modifiers.matches_logically(Modifiers::COMMAND) => {
                        Some(editing::toggle_comment(text, sel))
                    }
                    Key::B if modifiers.matches_logically(Modifiers::COMMAND) => {
                        Some(editing::wrap_command(text, sel, "textbf"))
                    }
                    Key::I if modifiers.matches_logically(Modifiers::COMMAND) => {
                        Some(editing::wrap_command(text, sel, "textit"))
                    }
                    _ => None,
                },
                _ => None,
            };
            match handled {
                Some(new_sel) => {
                    sel = new_sel;
                    changed = true;
                    false // swallow the event
                }
                None => true,
            }
        });
    });

    if changed {
        set_selection(&ctx, id, sel);
    }
    changed
}

/// Find & replace bar above the editor. Returns true if text was replaced.
fn find_bar(ui: &mut egui::Ui, doc: &mut Document, find: &mut FindState) -> bool {
    let mut changed = false;
    find.refresh(&doc.text);
    let mut go: Option<isize> = None;
    ui.horizontal(|ui| {
        let q = ui.add(
            egui::TextEdit::singleline(&mut find.query)
                .hint_text("Find")
                .desired_width(180.0),
        );
        if find.focus_query {
            q.request_focus();
            find.focus_query = false;
        }
        if q.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            go = Some(if ui.input(|i| i.modifiers.shift) {
                -1
            } else {
                1
            });
            q.request_focus();
        }
        if q.changed() {
            find.refresh(&doc.text);
            if !find.matches.is_empty() {
                go = Some(0);
            }
        }
        ui.add(
            egui::TextEdit::singleline(&mut find.replacement)
                .hint_text("Replace")
                .desired_width(140.0),
        );
        ui.toggle_value(&mut find.match_case, "Aa")
            .on_hover_text("Match case");
        if ui
            .small_button("Prev")
            .on_hover_text("Previous (Shift+Enter)")
            .clicked()
        {
            go = Some(-1);
        }
        if ui
            .small_button("Next")
            .on_hover_text("Next (Enter)")
            .clicked()
        {
            go = Some(1);
        }
        let n = find.matches.len();
        if n == 0 {
            ui.weak(if find.query.is_empty() {
                ""
            } else {
                "no matches"
            });
        } else {
            ui.weak(format!("{}/{}", find.current + 1, n));
        }
        if ui.small_button("Replace").clicked() && n > 0 {
            let (s, e) = find.matches[find.current];
            let bs = byte_of_char(&doc.text, s);
            let be = byte_of_char(&doc.text, e);
            doc.text.replace_range(bs..be, &find.replacement);
            changed = true;
            find.matches_for = 0;
            find.refresh(&doc.text);
            go = Some(0);
        }
        if ui
            .small_button("All")
            .on_hover_text("Replace all")
            .clicked()
            && n > 0
        {
            for &(s, e) in find.matches.iter().rev() {
                let bs = byte_of_char(&doc.text, s);
                let be = byte_of_char(&doc.text, e);
                doc.text.replace_range(bs..be, &find.replacement);
            }
            changed = true;
            find.matches_for = 0;
            find.refresh(&doc.text);
        }
        if ui.small_button("×").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
            find.open = false;
            ui.memory_mut(|m| m.request_focus(doc.id));
        }
    });
    if let Some(step) = go {
        let n = find.matches.len() as isize;
        if n > 0 {
            find.current = ((find.current as isize + step).rem_euclid(n)) as usize;
            let (s, e) = find.matches[find.current];
            doc.pending_select = Some((s, e));
        }
    }
    ui.separator();
    changed
}
