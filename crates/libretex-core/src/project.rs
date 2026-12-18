//! A LibreTeX project is simply a folder. Everything inside it (sub folders,
//! `.tex` sources, `.bib` databases, images and other attachments) belongs to
//! the project; build by-products are hidden from the tree.

use std::cmp::Ordering;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// What kind of file a project entry is. Drives icons, what opens in the
/// editor and what the completion engine offers in `\includegraphics{}` etc.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileKind {
    Folder,
    /// `.tex`, `.ltx`
    Tex,
    /// `.bib`
    Bib,
    /// `.sty`, `.cls`, `.bst`, `.def`, `.cfg`, `.bbx`, `.cbx`
    Package,
    /// Images usable with `\includegraphics`.
    Image,
    /// A PDF (attachment or build output).
    Pdf,
    /// Other plain text (`.txt`, `.md`, `.csv`, `.dat`, ...).
    Text,
    Other,
}

impl FileKind {
    pub fn from_path(path: &Path) -> FileKind {
        if path.is_dir() {
            return FileKind::Folder;
        }
        Self::from_extension(path.extension().and_then(|e| e.to_str()).unwrap_or(""))
    }

    pub fn from_extension(ext: &str) -> FileKind {
        match ext.to_ascii_lowercase().as_str() {
            "tex" | "ltx" | "latex" => FileKind::Tex,
            "bib" => FileKind::Bib,
            "sty" | "cls" | "bst" | "def" | "cfg" | "bbx" | "cbx" | "clo" | "dtx" | "ins" => {
                FileKind::Package
            }
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "eps" | "svg" | "tif" | "tiff" | "webp" => {
                FileKind::Image
            }
            "pdf" => FileKind::Pdf,
            "txt" | "md" | "csv" | "tsv" | "dat" | "json" | "toml" | "yaml" | "yml" | "xml"
            | "lua" | "py" | "r" | "m" | "gp" | "tikz" | "pgf" => FileKind::Text,
            _ => FileKind::Other,
        }
    }

    /// Files that open in the text editor.
    pub fn is_editable(self) -> bool {
        matches!(
            self,
            FileKind::Tex | FileKind::Bib | FileKind::Package | FileKind::Text
        )
    }
}

/// Auxiliary files TeX produces; they never show up in the project tree.
const BUILD_EXTENSIONS: &[&str] = &[
    "aux",
    "log",
    "out",
    "toc",
    "lof",
    "lot",
    "fls",
    "fdb_latexmk",
    "synctex",
    "bbl",
    "blg",
    "bcf",
    "run.xml",
    "nav",
    "snm",
    "vrb",
    "idx",
    "ind",
    "ilg",
    "glo",
    "gls",
    "glg",
    "xdv",
    "dvi",
    "lol",
    "thm",
    "loa",
    "ist",
    "acn",
    "acr",
    "alg",
    "libretex-tmp",
];

/// Folders that are never part of a project.
const IGNORED_DIRS: &[&str] = &[
    ".git",
    ".svn",
    ".hg",
    "node_modules",
    "target",
    "__pycache__",
];

/// Is this a by-product of compilation (or a temp file) rather than a source?
pub fn is_build_artifact(path: &Path) -> bool {
    let name = match path.file_name().and_then(|n| n.to_str()) {
        Some(n) => n.to_ascii_lowercase(),
        None => return false,
    };
    if name.ends_with(".synctex.gz") || name.ends_with('~') || name.starts_with(".~") {
        return true;
    }
    BUILD_EXTENSIONS
        .iter()
        .any(|ext| name.ends_with(&format!(".{ext}")))
}

fn is_hidden_or_ignored_dir(name: &str) -> bool {
    name.starts_with('.') || IGNORED_DIRS.contains(&name)
}

/// One entry of the project tree.
#[derive(Clone, Debug)]
pub struct FileNode {
    /// Absolute path.
    pub path: PathBuf,
    pub name: String,
    pub kind: FileKind,
    /// Sorted: folders first, then files, both case-insensitively by name.
    pub children: Vec<FileNode>,
}

impl FileNode {
    pub fn is_dir(&self) -> bool {
        self.kind == FileKind::Folder
    }

    /// Depth-first iterator over all files (not folders) below this node.
    pub fn files(&self) -> Vec<&FileNode> {
        let mut out = Vec::new();
        fn walk<'a>(n: &'a FileNode, out: &mut Vec<&'a FileNode>) {
            for c in &n.children {
                if c.is_dir() {
                    walk(c, out);
                } else {
                    out.push(c);
                }
            }
        }
        walk(self, &mut out);
        out
    }
}

/// Recursively scan `root`. Hidden folders, VCS folders and build artifacts
/// are skipped. Symlinked directories are not followed (avoids cycles).
pub fn scan(root: &Path) -> io::Result<FileNode> {
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
    let mut node = FileNode {
        path: root.to_path_buf(),
        name,
        kind: FileKind::Folder,
        children: Vec::new(),
    };
    scan_into(&mut node, 0)?;
    Ok(node)
}

const MAX_DEPTH: usize = 32;

fn scan_into(node: &mut FileNode, depth: usize) -> io::Result<()> {
    if depth > MAX_DEPTH {
        return Ok(());
    }
    for entry in fs::read_dir(&node.path)? {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if ft.is_dir() {
            if is_hidden_or_ignored_dir(&name) {
                continue;
            }
            let mut child = FileNode {
                path,
                name,
                kind: FileKind::Folder,
                children: Vec::new(),
            };
            // An unreadable sub folder should not break the whole tree.
            let _ = scan_into(&mut child, depth + 1);
            node.children.push(child);
        } else if ft.is_file() || ft.is_symlink() {
            if is_build_artifact(&path) {
                continue;
            }
            let kind = FileKind::from_path(&path);
            node.children.push(FileNode {
                path,
                name,
                kind,
                children: Vec::new(),
            });
        }
    }
    node.children.sort_by(compare_nodes);
    Ok(())
}

fn compare_nodes(a: &FileNode, b: &FileNode) -> Ordering {
    match (a.is_dir(), b.is_dir()) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => a
            .name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name)),
    }
}

/// Reads at most the first 64 KiB of a file as (lossy) UTF-8. Enough to look
/// for `\documentclass` and magic comments without loading huge files.
fn read_head(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut f = fs::File::open(path).ok()?;
    let mut buf = vec![0u8; 64 * 1024];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Parses a TeXShop/TeXstudio style `% !TEX root = ../main.tex` comment.
pub fn magic_root(source: &str) -> Option<String> {
    for line in source.lines().take(50) {
        let l = line.trim_start();
        if !l.starts_with('%') {
            if l.is_empty() {
                continue;
            }
            break;
        }
        let body = l.trim_start_matches('%').trim_start();
        let lower = body.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("!tex root") {
            let offset = body.len() - rest.len();
            let value = body[offset..].trim_start();
            if let Some(v) = value.strip_prefix('=') {
                let v = v.trim();
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// Does this source look like a complete document (not an `\input` fragment)?
pub fn is_root_document(source: &str) -> bool {
    let mut has_class = false;
    for line in source.lines() {
        let code = strip_comment(line);
        if code.contains("\\documentclass") {
            has_class = true;
        }
        if has_class && code.contains("\\begin{document}") {
            return true;
        }
    }
    false
}

/// Removes a `%` comment from a line, honouring `\%` escapes.
pub fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'%' => return &line[..i],
            _ => i += 1,
        }
    }
    line
}

/// Picks the most likely main document of a project:
/// 1. `main.tex` / `<folder-name>.tex` at the top level if they are root documents,
/// 2. otherwise the shallowest root document (alphabetical tiebreak),
/// 3. otherwise whatever a `% !TEX root` comment points at.
pub fn detect_main_file(tree: &FileNode) -> Option<PathBuf> {
    let files = tree.files();
    let tex: Vec<&FileNode> = files
        .into_iter()
        .filter(|f| f.kind == FileKind::Tex)
        .collect();

    let mut roots: Vec<(usize, &FileNode)> = Vec::new();
    let mut magic: Option<PathBuf> = None;
    for f in &tex {
        let Some(head) = read_head(&f.path) else {
            continue;
        };
        if is_root_document(&head) {
            let depth = f
                .path
                .strip_prefix(&tree.path)
                .map(|p| p.components().count())
                .unwrap_or(usize::MAX);
            roots.push((depth, f));
        } else if magic.is_none()
            && let Some(target) = magic_root(&head)
            && let Some(dir) = f.path.parent()
        {
            let candidate = normalize(&dir.join(target));
            if candidate.is_file() {
                magic = Some(candidate);
            }
        }
    }

    let folder_name = format!("{}.tex", tree.name).to_lowercase();
    for preferred in ["main.tex", folder_name.as_str()] {
        if let Some((_, f)) = roots
            .iter()
            .find(|(d, f)| *d == 1 && f.name.to_lowercase() == preferred)
        {
            return Some(f.path.clone());
        }
    }
    roots.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.path.cmp(&b.1.path)));
    roots.first().map(|(_, f)| f.path.clone()).or(magic)
}

/// Lexically normalises `a/b/../c` to `a/c` without touching the filesystem.
pub fn normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Path of `path` relative to `root`, with forward slashes, as LaTeX expects
/// it in `\input{}` and `\includegraphics{}`.
pub fn tex_relative_path(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    Some(parts.join("/"))
}

/// Characters Windows refuses in file names, plus path separators.
const FORBIDDEN_NAME_CHARS: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Validates a single file or folder name typed by the user.
pub fn validate_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Name cannot be empty".into());
    }
    if trimmed != name {
        return Err("Name cannot start or end with spaces".into());
    }
    if name == "." || name == ".." {
        return Err("Invalid name".into());
    }
    if let Some(c) = name
        .chars()
        .find(|c| FORBIDDEN_NAME_CHARS.contains(c) || c.is_control())
    {
        return Err(format!("Name cannot contain '{c}'"));
    }
    if name.ends_with('.') {
        return Err("Name cannot end with a dot".into());
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem.as_str()) {
        return Err(format!("'{stem}' is a reserved name on Windows"));
    }
    Ok(())
}

/// Template for a brand-new document.
pub const NEW_DOCUMENT_TEMPLATE: &str = r"\documentclass[11pt]{article}

\usepackage{amsmath}
\usepackage{graphicx}
\usepackage[margin=2.5cm]{geometry}
\usepackage{hyperref}

\title{Untitled Document}
\author{}
\date{\today}

\begin{document}

\maketitle

\section{Introduction}

Start writing here.

\end{document}
";

/// Creates a new file inside `dir`. `.tex` files that are the first document
/// in a project get the document template; others start empty.
pub fn create_file(dir: &Path, name: &str, contents: &str) -> io::Result<PathBuf> {
    validate_name(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let path = dir.join(name);
    if path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("'{name}' already exists"),
        ));
    }
    fs::write(&path, contents)?;
    Ok(path)
}

pub fn create_folder(dir: &Path, name: &str) -> io::Result<PathBuf> {
    validate_name(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let path = dir.join(name);
    if path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("'{name}' already exists"),
        ));
    }
    fs::create_dir(&path)?;
    Ok(path)
}

/// Renames a file or folder in place (same parent directory).
pub fn rename(path: &Path, new_name: &str) -> io::Result<PathBuf> {
    validate_name(new_name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent folder"))?;
    let target = parent.join(new_name);
    // Allow pure case changes on case-insensitive file systems.
    let case_change = target
        .to_string_lossy()
        .eq_ignore_ascii_case(&path.to_string_lossy());
    if target.exists() && !case_change {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("'{new_name}' already exists"),
        ));
    }
    fs::rename(path, &target)?;
    Ok(target)
}

/// Moves `path` into the folder `dest_dir`.
pub fn move_into(path: &Path, dest_dir: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid path"))?;
    if dest_dir.starts_with(path) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "cannot move a folder into itself",
        ));
    }
    let target = dest_dir.join(name);
    if target.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("'{}' already exists there", name.to_string_lossy()),
        ));
    }
    fs::rename(path, &target)?;
    Ok(target)
}

/// Permanently deletes a file or folder (LibreTeX keeps no backups, so the UI
/// asks for confirmation first).
pub fn delete(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Copies external files (images, data, `.bib` files...) into `dest_dir`.
/// Name clashes get a ` (2)`, ` (3)` ... suffix instead of overwriting.
pub fn import_files(sources: &[PathBuf], dest_dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for src in sources {
        let Some(name) = src.file_name() else {
            continue;
        };
        let target = unique_path(&dest_dir.join(name));
        if src.is_dir() {
            copy_dir(src, &target)?;
        } else {
            fs::copy(src, &target)?;
        }
        out.push(target);
    }
    Ok(out)
}

fn copy_dir(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

/// `dir/name.ext` if free, else `dir/name (2).ext`, `dir/name (3).ext`, ...
pub fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or(Path::new(""));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|i| parent.join(format!("{stem} ({i}){ext}")))
        .find(|p| !p.exists())
        .expect("infinite iterator")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    const DOC: &str = "\\documentclass{article}\n\\begin{document}\nhi\n\\end{document}\n";

    #[test]
    fn scan_hides_build_files_and_sorts() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(&r.join("main.tex"), DOC);
        write(&r.join("main.aux"), "");
        write(&r.join("main.synctex.gz"), "");
        write(&r.join("figures/plot.png"), "");
        write(&r.join(".git/config"), "");
        write(&r.join("Bib.bib"), "");
        let tree = scan(r).unwrap();
        let names: Vec<_> = tree.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["figures", "Bib.bib", "main.tex"]);
        assert_eq!(tree.children[0].children[0].kind, FileKind::Image);
    }

    #[test]
    fn main_file_detection() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(
            &r.join("chapters/intro.tex"),
            "% !TEX root = ../thesis.tex\n\\section{Intro}",
        );
        write(&r.join("thesis.tex"), DOC);
        write(&r.join("old/draft.tex"), DOC);
        let tree = scan(r).unwrap();
        assert_eq!(detect_main_file(&tree).unwrap(), r.join("thesis.tex"));

        write(&r.join("main.tex"), DOC);
        let tree = scan(r).unwrap();
        assert_eq!(detect_main_file(&tree).unwrap(), r.join("main.tex"));
    }

    #[test]
    fn magic_comment_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(&r.join("ch/a.tex"), "% !TeX root = ../root.ltx\ntext");
        write(&r.join("root.ltx"), "not detected as tex root by extension");
        let tree = scan(r).unwrap();
        // root.ltx is a Tex kind file but not a root document; the magic
        // comment resolves to it.
        assert_eq!(detect_main_file(&tree).unwrap(), r.join("root.ltx"));
    }

    #[test]
    fn comments_are_ignored_when_detecting_roots() {
        assert!(!is_root_document(
            "% \\documentclass{article}\n\\begin{document}"
        ));
        assert!(is_root_document(
            "\\documentclass{book} % x\n\\begin{document}"
        ));
        assert_eq!(strip_comment(r"50\% off % note"), r"50\% off ");
    }

    #[test]
    fn name_validation() {
        assert!(validate_name("chapter1.tex").is_ok());
        assert!(validate_name("a/b.tex").is_err());
        assert!(validate_name("con.tex").is_err());
        assert!(validate_name(" x").is_err());
        assert!(validate_name("x.").is_err());
    }

    #[test]
    fn file_operations() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let f = create_file(r, "a.tex", "x").unwrap();
        assert!(create_file(r, "a.tex", "y").is_err());
        let sub = create_folder(r, "sub").unwrap();
        let moved = move_into(&f, &sub).unwrap();
        assert_eq!(moved, sub.join("a.tex"));
        let renamed = rename(&moved, "b.tex").unwrap();
        assert!(renamed.exists());
        assert!(move_into(&sub, &sub.join("x")).is_err());

        let ext = tempfile::tempdir().unwrap();
        write(&ext.path().join("img.png"), "png");
        let imported = import_files(&[ext.path().join("img.png")], r).unwrap();
        let again = import_files(&[ext.path().join("img.png")], r).unwrap();
        assert_eq!(imported[0], r.join("img.png"));
        assert_eq!(again[0], r.join("img (2).png"));

        delete(&sub).unwrap();
        assert!(!sub.exists());
        assert_eq!(
            tex_relative_path(r, &r.join("figs").join("a.png")).unwrap(),
            "figs/a.png"
        );
        assert_eq!(normalize(Path::new("a/b/../c/./d")), PathBuf::from("a/c/d"));
    }
}
