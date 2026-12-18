//! "Smart editor" behaviour as pure text transformations.
//!
//! Every function takes the buffer and a selection expressed as char indices
//! `(anchor, cursor)` — the same representation the editor widget uses — and
//! returns the new selection when it handled the keystroke, or `None` to let
//! the widget perform its default action.

use crate::text::{byte_of_char, line_bounds};

/// A selection as char indices. `anchor == cursor` means no selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub cursor: usize,
}

impl Selection {
    pub fn caret(at: usize) -> Self {
        Selection {
            anchor: at,
            cursor: at,
        }
    }
    pub fn range(self) -> (usize, usize) {
        (self.anchor.min(self.cursor), self.anchor.max(self.cursor))
    }
    pub fn is_empty(self) -> bool {
        self.anchor == self.cursor
    }
}

pub const INDENT: &str = "    ";

fn closing_for(c: char) -> Option<char> {
    match c {
        '{' => Some('}'),
        '[' => Some(']'),
        '(' => Some(')'),
        '$' => Some('$'),
        _ => None,
    }
}

/// Is the character at byte `b` escaped by an odd number of backslashes?
fn is_escaped(text: &str, b: usize) -> bool {
    text[..b].chars().rev().take_while(|&c| c == '\\').count() % 2 == 1
}

/// Handles a typed character: auto-closing pairs, wrapping a selection in
/// braces, and "typing over" an auto-inserted closer.
pub fn on_char(text: &mut String, sel: Selection, ch: char) -> Option<Selection> {
    let (start, end) = sel.range();
    let bs = byte_of_char(text, start);
    let be = byte_of_char(text, end);
    let next = text[be..].chars().next();

    // Wrap selection: select text, type '{' -> {text}
    if !sel.is_empty() {
        let close = closing_for(ch)?;
        text.insert(be, close);
        text.insert(bs, ch);
        return Some(Selection {
            anchor: start + 1,
            cursor: end + 1,
        });
    }

    // Type over a closer that is already there.
    if matches!(ch, '}' | ']' | ')' | '$') && next == Some(ch) && !is_escaped(text, bs) {
        // For '$', only step over if we're inside a $...$ pair on this line.
        if ch != '$' || dollar_count_before_on_line(text, bs) % 2 == 1 {
            return Some(Selection::caret(start + 1));
        }
    }

    let close = closing_for(ch)?;
    // Escaped: \{ \[ \( \$ — insert the matching escaped closer for \{ \[ \(.
    if is_escaped(text, bs) {
        return match ch {
            '{' | '[' | '(' => {
                text.insert_str(bs, &format!("{ch}\\{close}"));
                Some(Selection::caret(start + 1))
            }
            _ => None,
        };
    }
    // Only auto-close when followed by whitespace, end of text or a closer,
    // so typing in the middle of a word behaves normally.
    let next_ok =
        next.is_none_or(|c| c.is_whitespace() || matches!(c, '}' | ']' | ')' | ',' | '.' | '$'));
    if !next_ok {
        return None;
    }
    if ch == '$' {
        // Don't pair when closing an inline formula: "$x+1|" + '$'.
        if dollar_count_before_on_line(text, bs) % 2 == 1 {
            return None;
        }
    }
    // '[' and '(' only pair right after a command or in math-ish places;
    // in running text "(" pairing is more annoying than helpful.
    if ch == '(' || ch == '[' {
        let prev = text[..bs].chars().next_back();
        let after_cmd = prev
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '}' || c == '*' || c == ']')
            && text[..bs].rfind('\\').is_some_and(|p| {
                text[p + 1..bs]
                    .chars()
                    .all(|c| c.is_ascii_alphabetic() || matches!(c, '{' | '}' | '*' | '[' | ']'))
            });
        if !after_cmd && ch == '[' {
            return None;
        }
        if ch == '(' && !after_cmd && !prev.is_some_and(|c| c == '\\') {
            return None;
        }
    }
    text.insert(bs, close);
    text.insert(bs, ch);
    Some(Selection::caret(start + 1))
}

fn dollar_count_before_on_line(text: &str, b: usize) -> usize {
    let (ls, _) = line_bounds(text, b);
    let line = &text[ls..b];
    let mut count = 0;
    let mut prev_backslash = false;
    for c in line.chars() {
        if c == '$' && !prev_backslash {
            count += 1;
        }
        prev_backslash = c == '\\' && !prev_backslash;
    }
    count
}

/// Backspace between an empty pair `{|}` deletes both characters.
pub fn on_backspace(text: &mut String, sel: Selection) -> Option<Selection> {
    if !sel.is_empty() || sel.cursor == 0 {
        return None;
    }
    let b = byte_of_char(text, sel.cursor);
    let prev = text[..b].chars().next_back()?;
    let next = text[b..].chars().next()?;
    if closing_for(prev) == Some(next) && !is_escaped(text, b - prev.len_utf8()) {
        text.replace_range(b - prev.len_utf8()..b + next.len_utf8(), "");
        return Some(Selection::caret(sel.cursor - 1));
    }
    None
}

/// Name of the environment opened by `\begin{name}` at the end of `line`.
fn begin_at_end(line: &str) -> Option<&str> {
    let code = crate::project::strip_comment(line).trim_end();
    let p = code.rfind("\\begin{")?;
    let after = &code[p + 7..];
    let close = after.find('}')?;
    let name = &after[..close];
    // Allow trailing arguments: \begin{tabular}{ll}, \begin{figure}[h]
    let rest = &after[close + 1..];
    let rest_ok = rest.chars().all(|c| !c.is_whitespace() || c == ' ');
    if name.is_empty() || !rest_ok || rest.contains("\\end{") {
        return None;
    }
    Some(name)
}

/// Is `\begin{name}` unbalanced in the whole document (more begins than ends)?
fn needs_end(text: &str, name: &str) -> bool {
    let b = text.matches(&format!("\\begin{{{name}}}")).count();
    let e = text.matches(&format!("\\end{{{name}}}")).count();
    b > e
}

/// Enter: keeps the current indentation, indents after `\begin{...}` and
/// inserts the matching `\end{...}` when it is missing. Inside an
/// `itemize`/`enumerate` line that starts with `\item`, continues the list.
pub fn on_enter(text: &mut String, sel: Selection) -> Selection {
    let (start, end) = sel.range();
    let bs = byte_of_char(text, start);
    let be = byte_of_char(text, end);
    text.replace_range(bs..be, "");

    let (ls, _) = line_bounds(text, bs);
    let line_before = text[ls..bs].to_string();
    let indent: String = line_before
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let rest_of_line = &text[bs..line_bounds(text, bs).1];

    if let Some(name) = begin_at_end(&line_before) {
        let name = name.to_string();
        if rest_of_line.trim().is_empty() && needs_end(text, &name) {
            let body = format!("\n{indent}{INDENT}");
            let ins = format!("{body}\n{indent}\\end{{{name}}}");
            text.insert_str(bs, &ins);
            return Selection::caret(start + body.chars().count());
        }
        let ins = format!("\n{indent}{INDENT}");
        text.insert_str(bs, &ins);
        return Selection::caret(start + ins.chars().count());
    }

    // Continue \item lists; an empty "\item " line ends the list item instead.
    let trimmed = line_before.trim_start();
    if trimmed.starts_with("\\item") {
        if trimmed.trim_end() == "\\item" && rest_of_line.trim().is_empty() {
            // Remove the empty item, keep the cursor on a fresh line.
            let item_start = ls + indent.len();
            text.replace_range(item_start..bs, "");
            return Selection::caret(crate::text::char_of_byte(text, item_start));
        }
        let ins = format!("\n{indent}\\item ");
        text.insert_str(bs, &ins);
        return Selection::caret(start + ins.chars().count());
    }

    let ins = format!("\n{indent}");
    text.insert_str(bs, &ins);
    Selection::caret(start + ins.chars().count())
}

/// Char ranges of the lines the selection touches: (first line start byte,
/// last line end byte).
fn selected_lines(text: &str, sel: Selection) -> (usize, usize) {
    let (s, e) = sel.range();
    let bs = byte_of_char(text, s);
    let mut be = byte_of_char(text, e);
    // A selection ending at the very start of a line doesn't include it.
    if e > s && be > 0 && text.as_bytes()[be - 1] == b'\n' {
        be -= 1;
    }
    (line_bounds(text, bs).0, line_bounds(text, be).1)
}

/// Applies `f` to every line in the selection and keeps the selection
/// covering the same lines.
fn map_lines(text: &mut String, sel: Selection, f: impl Fn(&str) -> String) -> Selection {
    let (ls, le) = selected_lines(text, sel);
    let old_chars = text[ls..le].chars().count();
    let new_block = text[ls..le]
        .split('\n')
        .map(&f)
        .collect::<Vec<_>>()
        .join("\n");
    let new_chars = new_block.chars().count();
    let start_char = crate::text::char_of_byte(text, ls);
    text.replace_range(ls..le, &new_block);
    if sel.is_empty() {
        // Single line: shift the caret by the number of chars added/removed.
        let cur = (sel.cursor as isize + new_chars as isize - old_chars as isize)
            .max(start_char as isize) as usize;
        return Selection::caret(cur);
    }
    Selection {
        anchor: start_char,
        cursor: start_char + new_chars,
    }
}

/// Ctrl+/ : comments or uncomments the selected lines with `% `.
pub fn toggle_comment(text: &mut String, sel: Selection) -> Selection {
    let (ls, le) = selected_lines(text, sel);
    let all_commented = text[ls..le]
        .split('\n')
        .filter(|l| !l.trim().is_empty())
        .all(|l| l.trim_start().starts_with('%'));
    map_lines(text, sel, |line| {
        let indent_len = line.len() - line.trim_start().len();
        let (indent, body) = line.split_at(indent_len);
        if all_commented {
            let body = body
                .strip_prefix("% ")
                .or_else(|| body.strip_prefix('%'))
                .unwrap_or(body);
            format!("{indent}{body}")
        } else if body.is_empty() {
            line.to_string()
        } else {
            format!("{indent}% {body}")
        }
    })
}

/// Tab with a multi-line selection indents every line.
pub fn indent(text: &mut String, sel: Selection) -> Selection {
    map_lines(text, sel, |l| {
        if l.is_empty() {
            l.to_string()
        } else {
            format!("{INDENT}{l}")
        }
    })
}

/// Shift+Tab removes one level of indentation from every selected line.
pub fn outdent(text: &mut String, sel: Selection) -> Selection {
    map_lines(text, sel, |l| {
        if let Some(r) = l.strip_prefix(INDENT) {
            r.to_string()
        } else if let Some(r) = l.strip_prefix('\t') {
            r.to_string()
        } else {
            l.trim_start_matches(' ').to_string()
        }
    })
}

/// Wraps the selection in `\cmd{...}` (Ctrl+B → `\textbf`, Ctrl+I → `\emph`).
/// With no selection, inserts `\cmd{}` and puts the caret inside.
pub fn wrap_command(text: &mut String, sel: Selection, cmd: &str) -> Selection {
    let (s, e) = sel.range();
    let bs = byte_of_char(text, s);
    let be = byte_of_char(text, e);
    let inner = text[bs..be].to_string();
    let open = format!("\\{cmd}{{");
    text.replace_range(bs..be, &format!("{open}{inner}}}"));
    let open_len = open.chars().count();
    if sel.is_empty() {
        Selection::caret(s + open_len)
    } else {
        Selection {
            anchor: s + open_len,
            cursor: e + open_len,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caret_text(t: &str) -> (String, Selection) {
        let c = t.find('|').unwrap();
        let mut s = t.to_string();
        s.remove(c);
        let ci = s[..c].chars().count();
        (s, Selection::caret(ci))
    }

    fn render(t: &str, sel: Selection) -> String {
        let mut s = t.to_string();
        s.insert(byte_of_char(t, sel.cursor), '|');
        s
    }

    fn typed(before: &str, ch: char) -> Option<String> {
        let (mut t, sel) = caret_text(before);
        on_char(&mut t, sel, ch).map(|s| render(&t, s))
    }

    #[test]
    fn pairs() {
        assert_eq!(typed("\\textbf|", '{').as_deref(), Some("\\textbf{|}"));
        assert_eq!(typed("\\textbf{|}", '}').as_deref(), Some("\\textbf{}|"));
        assert_eq!(typed("word| more", '$').as_deref(), Some("word$|$ more"));
        assert_eq!(typed("$x|$", '$').as_deref(), Some("$x$|"));
        assert_eq!(typed("a $x+1|", '$'), None);
        assert_eq!(typed("|abc", '{'), None); // middle of a word
        assert_eq!(typed("\\|", '{').as_deref(), Some("\\{|\\}"));
        assert_eq!(typed("\\section|", '[').as_deref(), Some("\\section[|]"));
        assert_eq!(typed("see [|", '['), None);
        assert_eq!(typed("\\left|", '(').as_deref(), Some("\\left(|)"));
        assert_eq!(typed("text |", '('), None);
    }

    #[test]
    fn wrap_selection_in_braces() {
        let mut t = "a word b".to_string();
        let s = on_char(
            &mut t,
            Selection {
                anchor: 2,
                cursor: 6,
            },
            '{',
        )
        .unwrap();
        assert_eq!(t, "a {word} b");
        assert_eq!(s.range(), (3, 7));
    }

    #[test]
    fn backspace_pair() {
        let (mut t, sel) = caret_text("x{|}y");
        let s = on_backspace(&mut t, sel).unwrap();
        assert_eq!(render(&t, s), "x|y");
        let (mut t, sel) = caret_text("x{a|}");
        assert!(on_backspace(&mut t, sel).is_none());
    }

    #[test]
    fn enter_completes_environments() {
        let (mut t, sel) = caret_text("  \\begin{itemize}|");
        let s = on_enter(&mut t, sel);
        assert_eq!(
            render(&t, s),
            "  \\begin{itemize}\n      |\n  \\end{itemize}"
        );

        // Already balanced: just indent.
        let (mut t, sel) = caret_text("\\begin{proof}|\n\\end{proof}");
        let s = on_enter(&mut t, sel);
        assert_eq!(render(&t, s), "\\begin{proof}\n    |\n\\end{proof}");

        let (mut t, sel) = caret_text("\\begin{tabular}{ll}|");
        let s = on_enter(&mut t, sel);
        assert_eq!(render(&t, s), "\\begin{tabular}{ll}\n    |\n\\end{tabular}");
    }

    #[test]
    fn enter_continues_items() {
        let (mut t, sel) = caret_text("    \\item one|");
        let s = on_enter(&mut t, sel);
        assert_eq!(render(&t, s), "    \\item one\n    \\item |");
        let (mut t, sel) = caret_text("    \\item one\n    \\item |");
        let s = on_enter(&mut t, sel);
        assert_eq!(render(&t, s), "    \\item one\n    |");
        let (mut t, sel) = caret_text("  plain|");
        let s = on_enter(&mut t, sel);
        assert_eq!(render(&t, s), "  plain\n  |");
    }

    #[test]
    fn comments() {
        let mut t = "a\n  b\n\nc".to_string();
        let all = Selection {
            anchor: 0,
            cursor: t.chars().count(),
        };
        let s = toggle_comment(&mut t, all);
        assert_eq!(t, "% a\n  % b\n\n% c");
        toggle_comment(&mut t, s);
        assert_eq!(t, "a\n  b\n\nc");

        let (mut t, sel) = caret_text("ab|c");
        let s = toggle_comment(&mut t, sel);
        assert_eq!(render(&t, s), "% ab|c");
    }

    #[test]
    fn indentation() {
        let mut t = "a\nb\nc".to_string();
        let s = indent(
            &mut t,
            Selection {
                anchor: 0,
                cursor: 3,
            },
        );
        assert_eq!(t, "    a\n    b\nc");
        outdent(&mut t, s);
        assert_eq!(t, "a\nb\nc");
    }

    #[test]
    fn wrap() {
        let mut t = "x bold y".to_string();
        let s = wrap_command(
            &mut t,
            Selection {
                anchor: 2,
                cursor: 6,
            },
            "textbf",
        );
        assert_eq!(t, "x \\textbf{bold} y");
        assert_eq!(s.range(), (10, 14));
        let (mut t, sel) = caret_text("a|");
        let s = wrap_command(&mut t, sel, "emph");
        assert_eq!(render(&t, s), "a\\emph{|}");
    }
}
