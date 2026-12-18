//! Incremental syntax highlighting with syntect.
//!
//! syntect is a line-by-line state machine. We remember the parser state at
//! the start and end of every line, so after an edit only the changed lines
//! are re-highlighted, until the state converges with what we had before
//! (usually immediately). This keeps typing smooth in long documents.

use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};

use egui::text::{ByteIndex, LayoutJob, TextFormat};
use egui::{Color32, FontId, Stroke};
use syntect::highlighting::{
    FontStyle, HighlightIterator, HighlightState, Highlighter, Style, Theme, ThemeSet,
};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

struct Assets {
    syntaxes: SyntaxSet,
    dark: Theme,
    light: Theme,
}

fn assets() -> &'static Assets {
    static A: OnceLock<Assets> = OnceLock::new();
    A.get_or_init(|| {
        let syntaxes = SyntaxSet::load_defaults_newlines();
        let mut themes = ThemeSet::load_defaults().themes;
        let dark = themes
            .remove("base16-ocean.dark")
            .unwrap_or_else(|| themes.values().next().cloned().unwrap_or_default());
        let light = themes
            .remove("InspiredGitHub")
            .unwrap_or_else(|| themes.values().next().cloned().unwrap_or_default());
        Assets {
            syntaxes,
            dark,
            light,
        }
    })
}

/// Loads syntaxes and themes on a background thread at start-up so the
/// first opened file doesn't stall.
pub fn warm_up() {
    std::thread::spawn(|| {
        let _ = assets();
    });
}

fn syntax_for(ext: &str) -> &'static SyntaxReference {
    let a = assets();
    let ext = match ext {
        "sty" | "cls" | "ltx" | "dtx" | "tikz" => "tex",
        e => e,
    };
    a.syntaxes
        .find_syntax_by_extension(ext)
        .unwrap_or_else(|| a.syntaxes.find_syntax_plain_text())
}

#[derive(Clone, PartialEq, Eq)]
struct LineState {
    parse: ParseState,
    highlight: HighlightState,
}

#[derive(Clone)]
struct LineCache {
    text_hash: u64,
    start: LineState,
    end: LineState,
    /// (byte range within the line incl. newline, style)
    spans: Vec<(std::ops::Range<usize>, Style)>,
}

fn hash_str(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Per-document highlighting state.
pub struct DocHighlighter {
    syntax: &'static SyntaxReference,
    dark: bool,
    lines: Vec<LineCache>,
    /// Cached galley for (text hash, wrap width, font size, dark).
    galley: Option<(u64, u32, u32, bool, Arc<egui::Galley>)>,
}

impl DocHighlighter {
    pub fn new(extension: &str) -> Self {
        DocHighlighter {
            syntax: syntax_for(extension),
            dark: true,
            lines: Vec::new(),
            galley: None,
        }
    }

    fn theme(&self) -> &'static Theme {
        if self.dark {
            &assets().dark
        } else {
            &assets().light
        }
    }

    fn initial_state(&self) -> LineState {
        let highlighter = Highlighter::new(self.theme());
        LineState {
            parse: ParseState::new(self.syntax),
            highlight: HighlightState::new(&highlighter, ScopeStack::new()),
        }
    }

    /// Re-highlights lines whose text or incoming state changed.
    fn update(&mut self, text: &str, dark: bool) {
        if dark != self.dark {
            self.dark = dark;
            self.lines.clear();
        }
        let a = assets();
        let highlighter = Highlighter::new(self.theme());
        let mut state = self.initial_state();
        let mut new_lines: Vec<LineCache> = Vec::with_capacity(self.lines.len().max(16));
        let mut old = std::mem::take(&mut self.lines).into_iter();

        for line in text.split_inclusive('\n') {
            let h = hash_str(line);
            let reused = match old.next() {
                Some(c) if c.text_hash == h && c.start == state => Some(c),
                _ => None,
            };
            let cache = match reused {
                Some(c) => c,
                None => {
                    let start = state.clone();
                    let mut parse = state.parse.clone();
                    let mut hl = state.highlight.clone();
                    let ops = parse.parse_line(line, &a.syntaxes).unwrap_or_default();
                    let mut spans = Vec::new();
                    let mut offset = 0;
                    for (style, piece) in HighlightIterator::new(&mut hl, &ops, line, &highlighter)
                    {
                        spans.push((offset..offset + piece.len(), style));
                        offset += piece.len();
                    }
                    LineCache {
                        text_hash: h,
                        start,
                        end: LineState {
                            parse,
                            highlight: hl,
                        },
                        spans,
                    }
                }
            };
            state = cache.end.clone();
            new_lines.push(cache);
        }
        self.lines = new_lines;
    }

    /// Builds (or reuses) the galley for the editor. Called by the
    /// `TextEdit` layouter every frame.
    pub fn layout(
        &mut self,
        ui: &egui::Ui,
        text: &str,
        wrap_width: f32,
        font: &FontId,
    ) -> Arc<egui::Galley> {
        let dark = ui.visuals().dark_mode;
        let h = hash_str(text);
        let ww = if wrap_width.is_finite() {
            wrap_width.to_bits()
        } else {
            0
        };
        let fs = font.size.to_bits();
        if let Some((gh, gw, gf, gd, g)) = &self.galley
            && *gh == h
            && *gw == ww
            && *gf == fs
            && *gd == dark
        {
            return g.clone();
        }
        self.update(text, dark);

        let default_color = if dark {
            Color32::from_gray(210)
        } else {
            Color32::from_gray(30)
        };
        let mut job = LayoutJob {
            text: text.to_owned(),
            ..Default::default()
        };
        job.wrap.max_width = wrap_width;
        let mut line_start = 0;
        for (line, cache) in text.split_inclusive('\n').zip(&self.lines) {
            for (range, style) in &cache.spans {
                let mut color =
                    Color32::from_rgb(style.foreground.r, style.foreground.g, style.foreground.b);
                if color == Color32::BLACK && dark || color == Color32::WHITE && !dark {
                    color = default_color;
                }
                let italics = style.font_style.contains(FontStyle::ITALIC);
                let underline = if style.font_style.contains(FontStyle::UNDERLINE) {
                    Stroke::new(1.0, color)
                } else {
                    Stroke::NONE
                };
                job.sections.push(egui::text::LayoutSection {
                    leading_space: 0.0,
                    wrap_indent: 0.0,
                    byte_range: ByteIndex(line_start + range.start)
                        ..ByteIndex(line_start + range.end),
                    format: TextFormat {
                        font_id: font.clone(),
                        color,
                        italics,
                        underline,
                        ..Default::default()
                    },
                });
            }
            line_start += line.len();
        }
        if job.sections.is_empty() || line_start < text.len() {
            job.sections.push(egui::text::LayoutSection {
                leading_space: 0.0,
                wrap_indent: 0.0,
                byte_range: ByteIndex(line_start)..ByteIndex(text.len()),
                format: TextFormat {
                    font_id: font.clone(),
                    color: default_color,
                    ..Default::default()
                },
            });
        }
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        self.galley = Some((h, ww, fs, dark, galley.clone()));
        galley
    }
}
