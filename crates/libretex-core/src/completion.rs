//! Context-aware LaTeX autocompletion.
//!
//! The editor asks for suggestions for the "word" ending at the cursor
//! (see [`is_word_boundary`]). [`context_at`] inspects the text before the
//! cursor to decide *what* is being typed — a command, an environment name,
//! a `\ref` label, a `\cite` key, a file path... — and [`suggest`] ranks
//! candidates from the built-in catalogue plus the project's own symbols.
//! After the user accepts an item, [`apply_snippet`] adds braces, an
//! `\end{...}` line and so on, and returns where the cursor should go.

use crate::structure::ProjectSymbols;

/// Characters that separate completion "words". A backslash is *not* a
/// boundary so that `\sec` is one word.
pub fn is_word_boundary(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '{' | '}' | '[' | ']' | '(' | ')' | ',' | '$' | '=' | '&' | '~' | '^' | '_'
        )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Context {
    /// Typing `\name`; `prefix` excludes the backslash.
    Command {
        prefix: String,
    },
    /// Inside `\begin{` or `\end{`.
    Environment {
        prefix: String,
        is_end: bool,
    },
    /// Inside `\ref{`, `\eqref{`, `\cref{`, `\autoref{`, `\pageref{`.
    Label {
        prefix: String,
    },
    /// Inside `\cite{`, `\citep{`, `\parencite{`... (after a comma too).
    Citation {
        prefix: String,
    },
    /// Inside `\includegraphics{`.
    Image {
        prefix: String,
    },
    /// Inside `\input{` / `\include{` / `\subfile{`.
    TexFile {
        prefix: String,
    },
    /// Inside `\bibliography{` / `\addbibresource{`.
    BibFile {
        prefix: String,
    },
    /// Inside `\usepackage{` / `\RequirePackage{`.
    Package {
        prefix: String,
    },
    /// Inside `\documentclass{`.
    DocumentClass {
        prefix: String,
    },
    None,
}

/// What kind of thing an item completes; drives [`apply_snippet`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemKind {
    /// `snippet` is appended after the command name; `$0` marks the cursor.
    Command {
        snippet: &'static str,
    },
    Environment {
        name: String,
    },
    Argument,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Text that replaces the word under the cursor.
    pub insert: String,
    /// Short description shown at the right of the popup.
    pub detail: String,
    pub kind: ItemKind,
}

/// Determines the completion context from the text before the cursor.
pub fn context_at(before: &str) -> Context {
    // The current word.
    let word_start = before
        .char_indices()
        .rev()
        .find(|&(_, c)| is_word_boundary(c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let word = &before[word_start..];

    if let Some(name) = word.strip_prefix('\\') {
        if name
            .chars()
            .all(|c| c.is_ascii_alphabetic() || c == '@' || c == '*')
        {
            return Context::Command {
                prefix: name.to_string(),
            };
        }
        return Context::None;
    }
    if word.contains('\\') {
        return Context::None;
    }

    // Are we inside the first {...} argument of some command? Walk back over
    // the current word and any comma separated items before it.
    let head = &before[..word_start];
    let Some(brace) = head.rfind('{') else {
        return Context::None;
    };
    let between = &head[brace + 1..];
    if between.contains(['}', '\n', '{']) {
        return Context::None;
    }
    let before_brace = &head[..brace];
    // Skip an optional [...] argument: \includegraphics[width=...]{
    let before_brace = if before_brace.ends_with(']') {
        match before_brace.rfind('[') {
            Some(p) => &before_brace[..p],
            None => before_brace,
        }
    } else {
        before_brace
    };
    let before_brace = before_brace.trim_end_matches('*');
    let cmd_start = match before_brace.rfind('\\') {
        Some(p) => p,
        None => return Context::None,
    };
    let cmd = &before_brace[cmd_start + 1..];
    if !cmd.chars().all(|c| c.is_ascii_alphabetic()) {
        return Context::None;
    }
    let prefix = word.to_string();
    let multi = !between.trim().is_empty();
    match cmd {
        "begin" | "end" if !multi => Context::Environment {
            prefix,
            is_end: cmd == "end",
        },
        "ref" | "eqref" | "cref" | "Cref" | "autoref" | "pageref" | "nameref" | "vref"
        | "labelcref" => Context::Label { prefix },
        c if c.contains("cite") || c == "nocite" => Context::Citation { prefix },
        "includegraphics" | "includesvg" | "includepdf" => Context::Image { prefix },
        "input" | "include" | "subfile" | "includeonly" => Context::TexFile { prefix },
        "bibliography" | "addbibresource" => Context::BibFile { prefix },
        "usepackage" | "RequirePackage" => Context::Package { prefix },
        "documentclass" if !multi => Context::DocumentClass { prefix },
        _ => Context::None,
    }
}

/// Built-in command catalogue: `name|snippet|description`. `$0` marks where
/// the cursor goes after the snippet is inserted.
const COMMANDS: &str = r"
section|{$0}|Section heading
section*|{$0}|Unnumbered section
subsection|{$0}|Subsection heading
subsubsection|{$0}|Subsubsection heading
chapter|{$0}|Chapter heading
part|{$0}|Part heading
paragraph|{$0}|Paragraph heading
begin|{$0}|Begin environment
end|{$0}|End environment
label|{$0}|Label for cross references
ref|{$0}|Reference a label
eqref|{$0}|Reference an equation
pageref|{$0}|Page of a label
autoref|{$0}|Reference with type name (hyperref)
cite|{$0}|Citation
citep|{$0}|Parenthetical citation (natbib)
citet|{$0}|Textual citation (natbib)
parencite|{$0}|Parenthetical citation (biblatex)
textcite|{$0}|Textual citation (biblatex)
footnote|{$0}|Footnote
emph|{$0}|Emphasis
textbf|{$0}|Bold
textit|{$0}|Italic
texttt|{$0}|Monospace
textsc|{$0}|Small caps
underline|{$0}|Underline
textcolor|{$0}{}|Coloured text (xcolor)
color|{$0}|Switch colour (xcolor)
url|{$0}|URL (hyperref)
href|{$0}{}|Hyperlink (hyperref)
includegraphics|[width=\linewidth]{$0}|Insert an image (graphicx)
input|{$0}|Insert another .tex file
include|{$0}|Include a chapter file
usepackage|{$0}|Load a package
documentclass|{$0}|Document class
title|{$0}|Document title
author|{$0}|Document author
date|{$0}|Document date
maketitle||Typeset the title
tableofcontents||Table of contents
listoffigures||List of figures
listoftables||List of tables
bibliography|{$0}|BibTeX database
bibliographystyle|{$0}|BibTeX style
addbibresource|{$0}|BibLaTeX database
printbibliography||Print bibliography (biblatex)
caption|{$0}|Caption
centering||Center content
item| $0|List item
newpage||New page
clearpage||Flush floats and start a new page
linebreak||Line break
noindent||No paragraph indent
vspace|{$0}|Vertical space
hspace|{$0}|Horizontal space
newcommand|{\$0}{}|Define a command
renewcommand|{\$0}{}|Redefine a command
newenvironment|{$0}{}{}|Define an environment
setlength|{$0}{}|Set a length
textwidth||Text width
linewidth||Line width
today||Today's date
LaTeX||LaTeX logo
TeX||TeX logo
frac|{$0}{}|Fraction
dfrac|{$0}{}|Display-style fraction
sqrt|{$0}|Square root
sum|_{$0}^{}|Sum
prod|_{$0}^{}|Product
int|_{$0}^{}|Integral
iint||Double integral
oint||Contour integral
lim|_{$0}|Limit
infty||Infinity
partial||Partial derivative
nabla||Nabla
cdot||Centered dot
cdots||Centered dots
ldots||Ellipsis
vdots||Vertical dots
ddots||Diagonal dots
times||Times
div||Division
pm||Plus-minus
mp||Minus-plus
leq||Less or equal
geq||Greater or equal
neq||Not equal
approx||Approximately
equiv||Equivalent
sim||Similar
propto||Proportional
in||Element of
notin||Not an element of
subset||Subset
subseteq||Subset or equal
cup||Union
cap||Intersection
emptyset||Empty set
forall||For all
exists||Exists
neg||Negation
land||Logical and
lor||Logical or
to||Right arrow
rightarrow||Right arrow
leftarrow||Left arrow
Rightarrow||Implies
Leftrightarrow||If and only if
mapsto||Maps to
left|( $0 \right)|Scalable delimiters
mathbb|{$0}|Blackboard bold
mathcal|{$0}|Calligraphic
mathrm|{$0}|Upright roman in math
mathbf|{$0}|Bold in math
boldsymbol|{$0}|Bold symbol (amsmath)
operatorname|{$0}|Operator name (amsmath)
text|{$0}|Text inside math (amsmath)
hat|{$0}|Hat accent
bar|{$0}|Bar accent
vec|{$0}|Vector arrow
tilde|{$0}|Tilde accent
dot|{$0}|Dot accent
overline|{$0}|Overline
underbrace|{$0}_{}|Underbrace
binom|{$0}{}|Binomial coefficient
alpha||Greek alpha
beta||Greek beta
gamma||Greek gamma
Gamma||Greek Gamma
delta||Greek delta
Delta||Greek Delta
epsilon||Greek epsilon
varepsilon||Greek epsilon (variant)
zeta||Greek zeta
eta||Greek eta
theta||Greek theta
Theta||Greek Theta
iota||Greek iota
kappa||Greek kappa
lambda||Greek lambda
Lambda||Greek Lambda
mu||Greek mu
nu||Greek nu
xi||Greek xi
pi||Greek pi
Pi||Greek Pi
rho||Greek rho
sigma||Greek sigma
Sigma||Greek Sigma
tau||Greek tau
phi||Greek phi
varphi||Greek phi (variant)
Phi||Greek Phi
chi||Greek chi
psi||Greek psi
Psi||Greek Psi
omega||Greek omega
Omega||Greek Omega
toprule||Top rule (booktabs)
midrule||Middle rule (booktabs)
bottomrule||Bottom rule (booktabs)
cmidrule|{$0}|Partial rule (booktabs)
hline||Horizontal line in a table
multicolumn|{$0}{}{}|Span columns
tikz|{$0}|Inline TikZ picture
draw| $0;|TikZ path
node|{$0};|TikZ node
fill| $0;|TikZ filled path
usetikzlibrary|{$0}|Load TikZ libraries
frametitle|{$0}|Beamer frame title
pause||Beamer overlay pause
setmainfont|{$0}|Main font (fontspec)
setsansfont|{$0}|Sans font (fontspec)
setmonofont|{$0}|Mono font (fontspec)
setdefaultlanguage|{$0}|Main language (polyglossia)
setotherlanguage|{$0}|Other language (polyglossia)
geometry|{$0}|Page layout (geometry)
hypersetup|{$0}|hyperref options
definecolor|{$0}{HTML}{}|Define a colour (xcolor)
";

const ENVIRONMENTS: &str = r"
document|Document body
itemize|Bulleted list
enumerate|Numbered list
description|Description list
equation|Numbered equation
equation*|Unnumbered equation
align|Aligned equations (amsmath)
align*|Aligned equations, unnumbered
gather|Gathered equations (amsmath)
gather*|Gathered equations, unnumbered
multline|Multi-line equation
split|Split equation
cases|Piecewise cases
matrix|Matrix
pmatrix|Matrix in parentheses
bmatrix|Matrix in brackets
vmatrix|Determinant
figure|Floating figure
figure*|Full-width figure
table|Floating table
table*|Full-width table
tabular|Table body
center|Centered block
flushleft|Left aligned block
flushright|Right aligned block
quote|Short quotation
quotation|Long quotation
verbatim|Verbatim text
abstract|Abstract
minipage|Mini page
thebibliography|Manual bibliography
tikzpicture|TikZ drawing
frame|Beamer slide
block|Beamer block
columns|Beamer columns
column|Beamer column
theorem|Theorem
lemma|Lemma
proof|Proof (amsthm)
definition|Definition
remark|Remark
appendix|Appendix
";

const PACKAGES: &[&str] = &[
    "amsmath",
    "amssymb",
    "amsthm",
    "mathtools",
    "graphicx",
    "geometry",
    "hyperref",
    "xcolor",
    "booktabs",
    "babel",
    "polyglossia",
    "fontspec",
    "tikz",
    "pgfplots",
    "natbib",
    "biblatex",
    "cleveref",
    "caption",
    "subcaption",
    "float",
    "enumitem",
    "listings",
    "siunitx",
    "multirow",
    "longtable",
    "array",
    "tabularx",
    "fancyhdr",
    "setspace",
    "microtype",
    "csquotes",
    "lipsum",
    "url",
    "xparse",
    "etoolbox",
    "parskip",
    "titlesec",
    "tcolorbox",
    "unicode-math",
    "algorithm2e",
    "appendix",
    "colortbl",
    "wrapfig",
];

const CLASSES: &[&str] = &[
    "article",
    "report",
    "book",
    "beamer",
    "letter",
    "memoir",
    "scrartcl",
    "scrreprt",
    "scrbook",
    "standalone",
    "minimal",
];

/// Iterates the static catalogue as (name, snippet, detail).
fn commands() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    COMMANDS.lines().filter(|l| !l.is_empty()).filter_map(|l| {
        let mut parts = l.splitn(3, '|');
        Some((parts.next()?, parts.next()?, parts.next()?))
    })
}

fn environments() -> impl Iterator<Item = (&'static str, &'static str)> {
    ENVIRONMENTS
        .lines()
        .filter(|l| !l.is_empty())
        .filter_map(|l| l.split_once('|'))
}

/// Ranks a candidate against a typed prefix. Prefix matches win, then
/// case-insensitive prefix, then "contains". `None` means no match.
fn score(candidate: &str, prefix: &str) -> Option<u32> {
    if prefix.is_empty() {
        return Some(3);
    }
    if candidate == prefix {
        return Some(0);
    }
    if candidate.starts_with(prefix) {
        return Some(1);
    }
    let lc = candidate.to_lowercase();
    let lp = prefix.to_lowercase();
    if lc.starts_with(&lp) {
        return Some(2);
    }
    if lp.len() >= 2 && lc.contains(&lp) {
        return Some(4);
    }
    None
}

const MAX_ITEMS: usize = 50;

fn rank(mut items: Vec<(u32, Item)>) -> Vec<Item> {
    // Stable sort: within the same score, catalogue order (most common
    // commands first) or alphabetical order (project symbols) is kept.
    items.sort_by_key(|a| a.0);
    let mut seen = std::collections::HashSet::new();
    items.retain(|(_, i)| seen.insert(i.insert.clone()));
    items.into_iter().take(MAX_ITEMS).map(|(_, i)| i).collect()
}

fn args<'a>(
    candidates: impl IntoIterator<Item = &'a String>,
    prefix: &str,
    detail: &str,
) -> Vec<Item> {
    rank(
        candidates
            .into_iter()
            .filter_map(|c| {
                score(c, prefix).map(|s| {
                    (
                        s,
                        Item {
                            insert: c.clone(),
                            detail: detail.to_string(),
                            kind: ItemKind::Argument,
                        },
                    )
                })
            })
            .collect(),
    )
}

/// Suggestions for the given context. Command completion needs at least one
/// typed letter so the popup does not appear on every lone backslash.
pub fn suggest(ctx: &Context, symbols: &ProjectSymbols) -> Vec<Item> {
    match ctx {
        Context::Command { prefix } => {
            if prefix.is_empty() {
                return Vec::new();
            }
            let mut items: Vec<(u32, Item)> = commands()
                .filter_map(|(name, snippet, detail)| {
                    score(name, prefix).map(|s| {
                        (
                            s,
                            Item {
                                insert: format!("\\{name}"),
                                detail: detail.to_string(),
                                kind: ItemKind::Command { snippet },
                            },
                        )
                    })
                })
                .collect();
            for name in &symbols.commands {
                if let Some(s) = score(name, prefix) {
                    items.push((
                        s,
                        Item {
                            insert: format!("\\{name}"),
                            detail: "Defined in project".into(),
                            kind: ItemKind::Command { snippet: "" },
                        },
                    ));
                }
            }
            // Don't offer exactly what was typed if it's the only option.
            let out = rank(items);
            if out.len() == 1 && out[0].insert[1..] == *prefix {
                return Vec::new();
            }
            out
        }
        Context::Environment { prefix, is_end } => {
            let mut items: Vec<(u32, Item)> = environments()
                .map(|(n, d)| (n.to_string(), d.to_string()))
                .chain(
                    symbols
                        .environments
                        .iter()
                        .map(|n| (n.clone(), "Defined in project".to_string())),
                )
                .filter_map(|(name, detail)| {
                    score(&name, prefix).map(|s| {
                        (
                            s,
                            Item {
                                insert: name.clone(),
                                detail,
                                kind: if *is_end {
                                    ItemKind::Argument
                                } else {
                                    ItemKind::Environment { name }
                                },
                            },
                        )
                    })
                })
                .collect();
            items.retain(|(_, i)| !i.insert.is_empty());
            rank(items)
        }
        Context::Label { prefix } => args(&symbols.labels, prefix, "label"),
        Context::Citation { prefix } => args(&symbols.citations, prefix, "citation"),
        Context::Image { prefix } => args(&symbols.images, prefix, "image"),
        Context::TexFile { prefix } => args(&symbols.tex_files, prefix, "file"),
        Context::BibFile { prefix } => args(&symbols.bib_files, prefix, "bibliography"),
        Context::Package { prefix } => {
            let all: Vec<String> = PACKAGES.iter().map(|s| s.to_string()).collect();
            args(&all, prefix, "package")
        }
        Context::DocumentClass { prefix } => {
            let all: Vec<String> = CLASSES.iter().map(|s| s.to_string()).collect();
            args(&all, prefix, "class")
        }
        Context::None => Vec::new(),
    }
}

/// Finishes an accepted completion. `text` already contains `item.insert`
/// ending at char index `cursor`. Adds the snippet tail (braces, `\end{}`
/// line...) and returns the new cursor char index.
pub fn apply_snippet(text: &mut String, cursor: usize, item: &Item) -> usize {
    let byte = crate::text::byte_of_char(text, cursor);
    match &item.kind {
        ItemKind::Argument => {
            // Jump over an auto-inserted closing brace.
            if text[byte..].starts_with('}') {
                cursor + 1
            } else {
                cursor
            }
        }
        ItemKind::Command { snippet } => {
            if snippet.is_empty() {
                return cursor;
            }
            // Don't duplicate braces the user already has: \section|{...}
            let next = text[byte..].chars().next();
            if snippet.starts_with('{') && next == Some('{') {
                return cursor;
            }
            let (head, tail) = snippet.split_once("$0").unwrap_or((snippet, ""));
            text.insert_str(byte, &format!("{head}{tail}"));
            cursor + head.chars().count()
        }
        ItemKind::Environment { name } => {
            let indent = crate::text::indent_of_line_at(text, byte).to_string();
            let mut b = byte;
            let mut c = cursor;
            if text[b..].starts_with('}') {
                b += 1;
                c += 1;
            } else {
                text.insert(b, '}');
                b += 1;
                c += 1;
            }
            // If the matching \end already follows, just leave the cursor.
            let end_tag = format!("\\end{{{name}}}");
            let rest_of_line_empty = text[b..].lines().next().is_none_or(|l| l.trim().is_empty());
            if !rest_of_line_empty || text[b..].trim_start().starts_with(&end_tag) {
                return c;
            }
            let body_indent = match name.as_str() {
                "itemize" | "enumerate" | "description" => format!("{indent}    \\item "),
                _ => format!("{indent}    "),
            };
            let opening = match name.as_str() {
                "tabular" | "tabularx" => "{l l}",
                "figure" | "figure*" | "table" | "table*" => "[htbp]",
                "minipage" => "{0.45\\textwidth}",
                _ => "",
            };
            let insertion = format!("{opening}\n{body_indent}\n{indent}{end_tag}");
            text.insert_str(b, &insertion);
            c + opening.chars().count() + 1 + body_indent.chars().count()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syms() -> ProjectSymbols {
        let mut s = ProjectSymbols::default();
        s.labels.insert("fig:plot".into());
        s.labels.insert("eq:main".into());
        s.citations.insert("knuth84".into());
        s.images.insert("figures/plot.png".into());
        s.commands.insert("R".into());
        s
    }

    #[test]
    fn contexts() {
        assert_eq!(
            context_at("Hello \\sec"),
            Context::Command {
                prefix: "sec".into()
            }
        );
        assert_eq!(
            context_at("\\begin{ite"),
            Context::Environment {
                prefix: "ite".into(),
                is_end: false
            }
        );
        assert_eq!(
            context_at("see \\ref{fig"),
            Context::Label {
                prefix: "fig".into()
            }
        );
        assert_eq!(
            context_at("\\cite{a,kn"),
            Context::Citation {
                prefix: "kn".into()
            }
        );
        assert_eq!(
            context_at("\\citep[p.~3]{kn"),
            Context::Citation {
                prefix: "kn".into()
            }
        );
        assert_eq!(
            context_at("\\includegraphics[width=3cm]{fig"),
            Context::Image {
                prefix: "fig".into()
            }
        );
        assert_eq!(
            context_at("\\usepackage{ams"),
            Context::Package {
                prefix: "ams".into()
            }
        );
        assert_eq!(context_at("\\textbf{bold"), Context::None);
        assert_eq!(context_at("\\ref{a} text"), Context::None);
        assert_eq!(context_at("plain words"), Context::None);
    }

    #[test]
    fn suggestions_rank_prefix_first() {
        let s = syms();
        let items = suggest(
            &Context::Command {
                prefix: "sub".into(),
            },
            &s,
        );
        assert_eq!(items[0].insert, "\\subsection");
        let items = suggest(
            &Context::Label {
                prefix: "fig".into(),
            },
            &s,
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].insert, "fig:plot");
        let items = suggest(&Context::Command { prefix: "R".into() }, &s);
        assert!(items.iter().any(|i| i.insert == "\\R"));
        assert!(
            suggest(
                &Context::Command {
                    prefix: String::new()
                },
                &s
            )
            .is_empty()
        );
    }

    #[test]
    fn command_snippet() {
        let item = Item {
            insert: "\\frac".into(),
            detail: String::new(),
            kind: ItemKind::Command { snippet: "{$0}{}" },
        };
        let mut t = String::from("$\\frac$");
        let c = apply_snippet(&mut t, 6, &item);
        assert_eq!(t, "$\\frac{}{}$");
        assert_eq!(c, 7);
    }

    #[test]
    fn environment_snippet() {
        let item = Item {
            insert: "itemize".into(),
            detail: String::new(),
            kind: ItemKind::Environment {
                name: "itemize".into(),
            },
        };
        // With an auto-closed brace after the cursor.
        let mut t = String::from("  \\begin{itemize}");
        let c = apply_snippet(&mut t, 16, &item);
        assert_eq!(t, "  \\begin{itemize}\n      \\item \n  \\end{itemize}");
        assert_eq!(c, 30);
        // Without the closing brace.
        let mut t = String::from("\\begin{itemize");
        let c = apply_snippet(&mut t, 14, &item);
        assert_eq!(t, "\\begin{itemize}\n    \\item \n\\end{itemize}");
        assert_eq!(c, 26);
    }
}
