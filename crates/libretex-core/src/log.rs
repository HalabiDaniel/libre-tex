//! Turns a TeX `.log` into structured, clickable diagnostics.
//!
//! TeX logs are not machine readable: the file currently being read is only
//! visible through the `(./file.tex ... )` nesting, messages wrap at 79
//! columns and every package words its warnings differently. This parser
//! follows the same heuristics as established LaTeX front ends: it tracks the
//! open-file stack, understands both the classic `! Error` + `l.123` style and
//! the `file:line: error` style, and recognises LaTeX/package warnings and
//! over/underfull boxes.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Error,
    Warning,
    /// Overfull / underfull boxes. Usually harmless; shown dimmed.
    BadBox,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    /// The file as written in the log (e.g. `./chapters/intro.tex`).
    pub file: Option<String>,
    /// One-based line number.
    pub line: Option<usize>,
}

impl Diagnostic {
    /// Resolves [`Self::file`] against the folder the main document lives in.
    pub fn resolved_path(&self, base_dir: &Path) -> Option<PathBuf> {
        let f = self.file.as_deref()?;
        let p = Path::new(f);
        let full = if p.is_absolute() {
            p.to_path_buf()
        } else {
            crate::project::normalize(&base_dir.join(p))
        };
        Some(full)
    }
}

/// TeX hard-wraps log lines at this width (`max_print_line`).
const WRAP: usize = 79;

/// Joins lines TeX split because they hit the 79 column limit.
pub(crate) fn unwrap_lines(log: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut continuing = false;
    for raw in log.lines() {
        let line = raw.trim_end_matches('\r');
        if continuing {
            if let Some(last) = out.last_mut() {
                last.push_str(line);
            }
        } else {
            out.push(line.to_string());
        }
        continuing = line.chars().count() == WRAP;
    }
    out
}

/// Does the token after an opening parenthesis look like a file name?
fn looks_like_file(token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    let t = token.trim_end_matches(['"', '\'']);
    let t = t.trim_start_matches('"');
    if t.starts_with("./") || t.starts_with("../") || t.starts_with('/') {
        return true;
    }
    // Windows drive paths such as C:\... or C:/...
    let b = t.as_bytes();
    if b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
    {
        return true;
    }
    // bare file names with an extension: article.cls, size10.clo, foo.tex
    match t.rsplit_once('.') {
        Some((stem, ext)) => {
            !stem.is_empty()
                && (1..=8).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
                && ext.starts_with(|c: char| c.is_ascii_alphabetic())
        }
        None => false,
    }
}

/// Updates the open-file stack with the parentheses found in one log line.
fn track_files(line: &str, stack: &mut Vec<Option<String>>) {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '(' => {
                let start = i + 1;
                let mut end = start;
                while end < chars.len() && !matches!(chars[end], ' ' | '(' | ')' | '[' | '{' | '<')
                {
                    end += 1;
                }
                let token: String = chars[start..end].iter().collect();
                if looks_like_file(&token) {
                    stack.push(Some(token.trim_matches('"').to_string()));
                } else {
                    stack.push(None);
                }
                i = end;
            }
            ')' => {
                stack.pop();
                i += 1;
            }
            _ => i += 1,
        }
    }
}

fn current_file(stack: &[Option<String>]) -> Option<String> {
    stack.iter().rev().find_map(|f| f.clone())
}

/// Parses `file:line: message` (TeX's `-file-line-error` style).
pub fn parse_file_line_error(line: &str) -> Option<(String, usize, String)> {
    // Search for ":<digits>: " – the file part may itself contain ':' (C:\...).
    let bytes = line.as_bytes();
    let mut i = 0;
    while let Some(pos) = line[i..].find(':') {
        let colon = i + pos;
        let mut j = colon + 1;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > colon + 1 && j + 1 < bytes.len() && bytes[j] == b':' && bytes[j + 1] == b' ' {
            let file = &line[..colon];
            if looks_like_file(file) || file.contains('/') || file.contains('\\') {
                let n: usize = line[colon + 1..j].parse().ok()?;
                return Some((file.to_string(), n, line[j + 2..].trim().to_string()));
            }
        }
        i = colon + 1;
    }
    None
}

/// Extracts `N` from "... on input line N." / "... at lines N--M" / "... at line N".
fn trailing_line_number(text: &str) -> Option<usize> {
    for marker in ["on input line ", "at lines ", "at line ", "on line "] {
        if let Some(p) = text.rfind(marker) {
            let digits: String = text[p + marker.len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(n) = digits.parse() {
                return Some(n);
            }
        }
    }
    None
}

/// Parses a complete TeX log.
pub fn parse_log(log: &str) -> Vec<Diagnostic> {
    let lines = unwrap_lines(log);
    let mut stack: Vec<Option<String>> = Vec::new();
    let mut out: Vec<Diagnostic> = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let line = &lines[i];

        // 1. file:line: error
        if let Some((file, n, msg)) = parse_file_line_error(line) {
            let (message, consumed) = collect_error_context(&msg, &lines, i + 1);
            push_unique(
                &mut out,
                Diagnostic {
                    severity: Severity::Error,
                    message,
                    file: Some(file),
                    line: Some(n),
                },
            );
            i += 1 + consumed;
            continue;
        }

        // 2. Classic "! Message" errors, line number in a following "l.123".
        if let Some(msg) = line.strip_prefix("! ") {
            let mut line_no = None;
            let mut j = i + 1;
            while j < lines.len() && j < i + 30 {
                if let Some(rest) = lines[j].strip_prefix("l.") {
                    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                    line_no = digits.parse().ok();
                    break;
                }
                if lines[j].starts_with("! ") {
                    break;
                }
                j += 1;
            }
            let (message, _) = collect_error_context(msg, &lines, i + 1);
            push_unique(
                &mut out,
                Diagnostic {
                    severity: Severity::Error,
                    message,
                    file: current_file(&stack),
                    line: line_no,
                },
            );
            i += 1;
            continue;
        }

        // 3. LaTeX / package / class warnings, possibly spanning several lines.
        if let Some(pos) = warning_start(line) {
            let mut text = line[pos..].trim().to_string();
            let mut j = i + 1;
            while j < lines.len() {
                let next = lines[j].trim();
                let is_cont = !next.is_empty()
                    && (lines[j].starts_with(' ')
                        || next.starts_with('(')
                            && !next.starts_with("(./")
                            && !looks_like_file(next.trim_start_matches('(')))
                    && !text.ends_with('.');
                if !is_cont {
                    break;
                }
                // Package continuation lines are prefixed by "(pkgname)".
                let cleaned = match next.strip_prefix('(') {
                    Some(r) => r.split_once(')').map_or(next, |(_, rest)| rest.trim()),
                    None => next,
                };
                text.push(' ');
                text.push_str(cleaned);
                j += 1;
            }
            let line_no = trailing_line_number(&text);
            push_unique(
                &mut out,
                Diagnostic {
                    severity: Severity::Warning,
                    message: text,
                    file: current_file(&stack),
                    line: line_no,
                },
            );
            track_files(line, &mut stack);
            i = j;
            continue;
        }

        // 4. Bad boxes.
        if line.starts_with("Overfull \\") || line.starts_with("Underfull \\") {
            let msg = line
                .split(" in paragraph")
                .next()
                .unwrap_or(line)
                .split(" detected at")
                .next()
                .unwrap_or(line)
                .split(" has occurred while")
                .next()
                .unwrap_or(line)
                .to_string();
            push_unique(
                &mut out,
                Diagnostic {
                    severity: Severity::BadBox,
                    message: msg,
                    file: current_file(&stack),
                    line: trailing_line_number(line),
                },
            );
            // The offending text follows on the next line(s); it can contain
            // parentheses that must not disturb the file stack.
            i += 1;
            while i < lines.len() && !lines[i].trim().is_empty() && !lines[i].starts_with('(') {
                if lines[i].starts_with(' ')
                    || lines[i].starts_with('[')
                    || lines[i].starts_with('\\')
                {
                    i += 1;
                } else {
                    break;
                }
            }
            continue;
        }

        track_files(line, &mut stack);
        i += 1;
    }
    out
}

/// Where a warning starts in a line, if any.
fn warning_start(line: &str) -> Option<usize> {
    for pat in [
        "LaTeX Warning:",
        "LaTeX Font Warning:",
        "pdfTeX warning",
        "Warning:",
    ] {
        if let Some(p) = line.find(pat) {
            if pat == "Warning:" {
                // "Package foo Warning:" / "Class bar Warning:"
                let before = &line[..p];
                let ok = before.trim_end().rsplit_once(' ').is_some_and(|(head, _)| {
                    let h = head.trim_start();
                    h.ends_with("Package") || h.ends_with("Class") || h.ends_with("LaTeX")
                });
                if !ok {
                    continue;
                }
                let start = before
                    .rfind("Package")
                    .or_else(|| before.rfind("Class"))
                    .unwrap_or(p);
                return Some(start);
            }
            return Some(p);
        }
    }
    None
}

/// For "Undefined control sequence" TeX prints the offending context on the
/// next lines ("l.12 \foo"); appending a short excerpt makes the message
/// actionable. Returns the message and how many lines were folded into it.
fn collect_error_context(msg: &str, lines: &[String], from: usize) -> (String, usize) {
    let mut message = msg.trim().to_string();
    for (k, l) in lines.iter().enumerate().skip(from).take(8) {
        if let Some(rest) = l.strip_prefix("l.") {
            let ctx = rest.trim_start_matches(|c: char| c.is_ascii_digit()).trim();
            if !ctx.is_empty() && message.len() < 200 {
                message.push_str(" — ");
                message.push_str(ctx);
            }
            return (message, k - from + 1);
        }
        if l.is_empty() || l.starts_with("! ") {
            break;
        }
    }
    (message, 0)
}

fn push_unique(out: &mut Vec<Diagnostic>, d: Diagnostic) {
    if !out.contains(&d) {
        out.push(d);
    }
}

/// Counts per severity, for the status bar.
pub fn summarize(diags: &[Diagnostic]) -> (usize, usize, usize) {
    let count = |s| diags.iter().filter(|d| d.severity == s).count();
    (
        count(Severity::Error),
        count(Severity::Warning),
        count(Severity::BadBox),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = r"This is XeTeX, Version 3.141592653 (TeX Live 2023) (preloaded format=latex 2024.1.1)
entering extended mode
(./main.tex
LaTeX2e <2023-11-01> patch level 1
(article.cls
Document Class: article 2023/05/17 v1.4n Standard LaTeX document class
(size10.clo
File: size10.clo 2023/05/17 v1.4n Standard LaTeX file (size option)
))
(./chapters/intro.tex
! Undefined control sequence.
l.7 Some \foo
             bar.
)
LaTeX Warning: Reference `fig:plot' on page 1 undefined on input line 15.

Package natbib Warning: Citation `knuth84' on page 1 undefined on input line 20
(natbib)                .

Overfull \hbox (12.3pt too wide) in paragraph at lines 30--32
[]\TU/lmr/m/n/10 A very long line (with parens) that sticks out
 []

[1] (./main.aux) )
Output written on main.xdv (1 page).
";

    #[test]
    fn parses_errors_warnings_and_boxes() {
        let d = parse_log(LOG);
        let err = &d[0];
        assert_eq!(err.severity, Severity::Error);
        assert_eq!(err.file.as_deref(), Some("./chapters/intro.tex"));
        assert_eq!(err.line, Some(7));
        assert!(err.message.starts_with("Undefined control sequence."));
        assert!(err.message.contains("\\foo"));

        let warn = &d[1];
        assert_eq!(warn.severity, Severity::Warning);
        assert_eq!(warn.file.as_deref(), Some("./main.tex"));
        assert_eq!(warn.line, Some(15));

        let cite = &d[2];
        assert_eq!(cite.severity, Severity::Warning);
        assert!(cite.message.starts_with("Package natbib Warning: Citation"));
        assert_eq!(cite.line, Some(20));

        let bad = &d[3];
        assert_eq!(bad.severity, Severity::BadBox);
        assert_eq!(bad.line, Some(30));
        assert_eq!(bad.file.as_deref(), Some("./main.tex"));
        assert_eq!(summarize(&d), (1, 2, 1));
    }

    #[test]
    fn file_line_error_style() {
        let log = "(./main.tex\n./sections/a.tex:12: LaTeX Error: Environment foo undefined.\n\nSee the LaTeX manual.\n\nl.12 \\begin{foo}\n)";
        let d = parse_log(log);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].file.as_deref(), Some("./sections/a.tex"));
        assert_eq!(d[0].line, Some(12));
        assert!(
            d[0].message
                .starts_with("LaTeX Error: Environment foo undefined.")
        );
    }

    #[test]
    fn windows_paths() {
        let log = r"C:\Users\me\thesis\main.tex:3: Missing $ inserted.";
        let d = parse_log(log);
        assert_eq!(d[0].file.as_deref(), Some(r"C:\Users\me\thesis\main.tex"));
        assert_eq!(d[0].line, Some(3));
    }

    #[test]
    fn wrapped_lines_are_joined() {
        let long = format!("LaTeX Warning: {}", "x".repeat(79 - 15));
        assert_eq!(long.chars().count(), 79);
        let log = format!("(./main.tex\n{long}\nyz on input line 9.\n)");
        let d = parse_log(&log);
        assert_eq!(d[0].line, Some(9));
    }

    #[test]
    fn resolves_paths() {
        let d = Diagnostic {
            severity: Severity::Error,
            message: String::new(),
            file: Some("./ch/../a.tex".into()),
            line: Some(1),
        };
        assert_eq!(
            d.resolved_path(Path::new("/proj")).unwrap(),
            PathBuf::from("/proj/a.tex")
        );
    }

    #[test]
    fn file_heuristics() {
        assert!(looks_like_file("./main.tex"));
        assert!(looks_like_file("article.cls"));
        assert!(!looks_like_file("with"));
        assert!(!looks_like_file("12.3pt"));
        assert!(!looks_like_file("v1.4n"));
    }
}
