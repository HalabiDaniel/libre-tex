//! Lightweight structural analysis of LaTeX sources: the document outline,
//! `\label`s, user-defined commands and BibTeX keys. These feed the outline
//! panel and the completion engine (`\ref{`, `\cite{`...).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::project::{FileKind, FileNode, strip_comment, tex_relative_path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineItem {
    /// 0 = \part, 1 = \chapter, 2 = \section, ... 6 = \subparagraph
    pub level: u8,
    pub title: String,
    /// Zero-based line in the source.
    pub line: usize,
}

const SECTIONING: &[(&str, u8)] = &[
    ("part", 0),
    ("chapter", 1),
    ("section", 2),
    ("subsection", 3),
    ("subsubsection", 4),
    ("paragraph", 5),
    ("subparagraph", 6),
    // beamer
    ("frametitle", 3),
];

/// Reads a balanced `{...}` group starting at `s[0] == '{'`. Returns the
/// inner text and the byte length consumed.
pub fn read_group(s: &str) -> Option<(&str, usize)> {
    if !s.starts_with('{') {
        return None;
    }
    let mut depth = 0usize;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&s[1..i], i + 1));
                }
            }
            _ => {}
        }
    }
    None
}

/// Skips an optional `*` and `[...]` argument after a command name.
fn skip_star_and_optional(s: &str) -> &str {
    let mut s = s.trim_start_matches('*').trim_start();
    if s.starts_with('[') {
        let mut depth = 0;
        for (i, c) in s.char_indices() {
            match c {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        s = s[i + 1..].trim_start();
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    s
}

/// Finds `\name` occurrences in a comment-stripped line, yielding the text
/// following each command name (only when the name is not a prefix of a
/// longer command, e.g. `\section` vs `\sectionmark`).
fn find_command<'a>(code: &'a str, name: &str) -> Vec<&'a str> {
    let pat = format!("\\{name}");
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(p) = code[from..].find(&pat) {
        let start = from + p;
        let after = start + pat.len();
        let next = code[after..].chars().next();
        if !next.is_some_and(|c| c.is_ascii_alphabetic() || c == '@') {
            out.push(&code[after..]);
        }
        from = after;
    }
    out
}

/// Collapses whitespace and strips simple formatting from a section title.
fn clean_title(t: &str) -> String {
    let mut s = t.split_whitespace().collect::<Vec<_>>().join(" ");
    for cmd in ["\\textbf{", "\\emph{", "\\textit{", "\\texttt{"] {
        s = s.replace(cmd, "");
    }
    s.replace(['{', '}'], "")
}

pub fn outline(source: &str) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    for (line_no, raw) in source.lines().enumerate() {
        let code = strip_comment(raw);
        if !code.contains('\\') {
            continue;
        }
        for &(name, level) in SECTIONING {
            for rest in find_command(code, name) {
                let rest = skip_star_and_optional(rest);
                let title = read_group(rest)
                    .map(|(t, _)| clean_title(t))
                    .unwrap_or_else(|| clean_title(rest.trim_start_matches('{')));
                items.push(OutlineItem {
                    level,
                    title,
                    line: line_no,
                });
            }
        }
    }
    items.sort_by_key(|i| i.line);
    items
}

/// Arguments of every `\name{...}` in the source (comments ignored),
/// together with their zero-based line numbers.
pub fn command_arguments(source: &str, name: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for (line_no, raw) in source.lines().enumerate() {
        let code = strip_comment(raw);
        for rest in find_command(code, name) {
            if let Some((arg, _)) = read_group(skip_star_and_optional(rest)) {
                out.push((arg.trim().to_string(), line_no));
            }
        }
    }
    out
}

pub fn labels(source: &str) -> Vec<(String, usize)> {
    command_arguments(source, "label")
}

/// Commands defined with `\newcommand`, `\renewcommand`, `\DeclareMathOperator`
/// and `\def`, without the leading backslash.
pub fn defined_commands(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    for def in [
        "newcommand",
        "renewcommand",
        "providecommand",
        "DeclareMathOperator",
        "NewDocumentCommand",
    ] {
        for (arg, _) in command_arguments(source, def) {
            if let Some(name) = arg.strip_prefix('\\') {
                out.push(name.to_string());
            }
        }
    }
    // \newcommand\foo{...} without braces and \def\foo
    for raw in source.lines() {
        let code = strip_comment(raw);
        for def in ["newcommand", "def"] {
            for rest in find_command(code, def) {
                let rest = rest.trim_start_matches('*').trim_start();
                if let Some(r) = rest.strip_prefix('\\') {
                    let name: String = r.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
                    if !name.is_empty() {
                        out.push(name);
                    }
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Environments defined with `\newenvironment` / `\newtheorem`.
pub fn defined_environments(source: &str) -> Vec<String> {
    let mut out: Vec<String> = [
        "newenvironment",
        "renewenvironment",
        "newtheorem",
        "NewDocumentEnvironment",
    ]
    .iter()
    .flat_map(|d| command_arguments(source, d))
    .map(|(a, _)| a)
    .filter(|a| !a.is_empty() && !a.contains('\\'))
    .collect();
    out.sort();
    out.dedup();
    out
}

/// Entry keys of a BibTeX/BibLaTeX database (`@article{key, ...}`).
/// `@string`, `@preamble` and `@comment` blocks are skipped.
pub fn bib_keys(source: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut rest = source;
    while let Some(at) = rest.find('@') {
        rest = &rest[at + 1..];
        let kind: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect();
        let after = rest[kind.len()..].trim_start();
        let lower = kind.to_ascii_lowercase();
        if kind.is_empty() || matches!(lower.as_str(), "string" | "preamble" | "comment") {
            continue;
        }
        let Some(body) = after.strip_prefix('{').or_else(|| after.strip_prefix('(')) else {
            continue;
        };
        let key: String = body
            .chars()
            .take_while(|&c| c != ',' && c != '\n' && c != '}')
            .collect();
        let key = key.trim();
        if !key.is_empty() && !key.contains(' ') {
            keys.push(key.to_string());
        }
    }
    keys
}

/// Everything the completion engine knows about a project.
#[derive(Clone, Debug, Default)]
pub struct ProjectSymbols {
    pub labels: BTreeSet<String>,
    pub citations: BTreeSet<String>,
    pub commands: BTreeSet<String>,
    pub environments: BTreeSet<String>,
    /// Image paths relative to the project root, forward slashes.
    pub images: BTreeSet<String>,
    /// `.tex` files relative to the project root, without the extension.
    pub tex_files: BTreeSet<String>,
    pub bib_files: BTreeSet<String>,
}

impl ProjectSymbols {
    /// Builds symbols from the project tree. `read` returns the current text
    /// of a file, so unsaved editor buffers win over what is on disk.
    pub fn collect(tree: &FileNode, mut read: impl FnMut(&Path) -> Option<String>) -> Self {
        let mut s = ProjectSymbols::default();
        let root: PathBuf = tree.path.clone();
        for f in tree.files() {
            let rel = tex_relative_path(&root, &f.path).unwrap_or_else(|| f.name.clone());
            match f.kind {
                FileKind::Tex | FileKind::Package => {
                    if f.kind == FileKind::Tex {
                        s.tex_files
                            .insert(rel.strip_suffix(".tex").unwrap_or(&rel).to_string());
                    }
                    if let Some(src) = read(&f.path) {
                        s.add_tex_source(&src);
                    }
                }
                FileKind::Bib => {
                    s.bib_files
                        .insert(rel.strip_suffix(".bib").unwrap_or(&rel).to_string());
                    if let Some(src) = read(&f.path) {
                        s.citations.extend(bib_keys(&src));
                    }
                }
                FileKind::Image | FileKind::Pdf => {
                    s.images.insert(rel);
                }
                _ => {}
            }
        }
        s
    }

    pub fn add_tex_source(&mut self, src: &str) {
        self.labels.extend(labels(src).into_iter().map(|(l, _)| l));
        self.commands.extend(defined_commands(src));
        self.environments.extend(defined_environments(src));
        // \bibitem{key} in thebibliography
        self.citations.extend(
            command_arguments(src, "bibitem")
                .into_iter()
                .map(|(k, _)| k),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_levels_and_titles() {
        let src = "\\chapter{Intro}\n% \\section{commented}\n\\section*[short]{A \\emph{nice}\n  title}\n\\subsection{B}\\label{sec:b}\n\\sectionmark{x}";
        let o = outline(src);
        assert_eq!(o.len(), 3);
        assert_eq!(
            o[0],
            OutlineItem {
                level: 1,
                title: "Intro".into(),
                line: 0
            }
        );
        assert_eq!(o[1].level, 2);
        assert_eq!(o[1].title, "A nice");
        assert_eq!(o[2].line, 4);
    }

    #[test]
    fn labels_and_commands() {
        let src = "\\label{eq:1} \\label{fig:a}\n%\\label{no}\n\\newcommand{\\R}{\\mathbb{R}}\n\\newcommand\\N{x}\n\\def\\eps{\\varepsilon}\n\\DeclareMathOperator{\\tr}{tr}\n\\newtheorem{theorem}{Theorem}";
        let l: Vec<_> = labels(src).into_iter().map(|x| x.0).collect();
        assert_eq!(l, ["eq:1", "fig:a"]);
        assert_eq!(defined_commands(src), ["N", "R", "eps", "tr"]);
        assert_eq!(defined_environments(src), ["theorem"]);
    }

    #[test]
    fn bib() {
        let src = "@string{x = \"y\"}\n@Article{knuth84,\n title={x}}\n@book{ lamport94 ,}\n@comment{nope}\n% user@example.com";
        assert_eq!(bib_keys(src), ["knuth84", "lamport94"]);
    }

    #[test]
    fn groups() {
        assert_eq!(read_group("{a{b}\\}c}d"), Some(("a{b}\\}c", 9)));
        assert_eq!(read_group("{open"), None);
    }
}
