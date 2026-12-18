//! An open file in the editor.

use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use libretex_core::structure::{OutlineItem, outline};

use crate::highlight::DocHighlighter;

pub fn hash_text(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

pub struct Document {
    pub path: PathBuf,
    pub text: String,
    /// Hash of the text as it is on disk (after the last load or save).
    saved_hash: u64,
    /// The file used CRLF line endings; they are restored on save.
    crlf: bool,
    pub id: egui::Id,
    pub highlighter: DocHighlighter,
    /// Zero-based line to jump to the next time the editor is shown.
    pub pending_goto: Option<usize>,
    /// Char range to select the next time the editor is shown.
    pub pending_select: Option<(usize, usize)>,
    /// The file changed on disk while it had unsaved edits.
    pub external_change: bool,
    pub last_edit: Option<Instant>,
    /// Was the completion popup open last frame (it then owns Enter/Tab)?
    pub popup_open: bool,
    pub completion: crate::editor::Completion,
    /// Cursor (line, column), zero-based, for the status bar.
    pub cursor_line_col: (usize, usize),
    outline_cache: Option<(u64, Vec<OutlineItem>)>,
    /// Invalid UTF-8 was replaced while loading.
    pub lossy: bool,
}

impl Document {
    pub fn open(path: &Path) -> io::Result<Document> {
        let bytes = std::fs::read(path)?;
        let (text, lossy) = match String::from_utf8(bytes) {
            Ok(s) => (s, false),
            Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), true),
        };
        let text = text
            .strip_prefix('\u{feff}')
            .map(str::to_owned)
            .unwrap_or(text);
        let crlf = text.contains("\r\n");
        let text = if crlf {
            text.replace("\r\n", "\n")
        } else {
            text
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        Ok(Document {
            path: path.to_path_buf(),
            saved_hash: hash_text(&text),
            text,
            crlf,
            id: egui::Id::unique(("editor", path.to_path_buf())),
            highlighter: DocHighlighter::new(&ext),
            pending_goto: None,
            pending_select: None,
            external_change: false,
            last_edit: None,
            popup_open: false,
            completion: Default::default(),
            cursor_line_col: (0, 0),
            outline_cache: None,
            lossy,
        })
    }

    pub fn title(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn is_dirty(&self) -> bool {
        hash_text(&self.text) != self.saved_hash
    }

    fn disk_text(&self) -> String {
        if self.crlf {
            self.text.replace('\n', "\r\n")
        } else {
            self.text.clone()
        }
    }

    pub fn save(&mut self) -> io::Result<()> {
        let data = self.disk_text();
        // Write-then-rename: a crash mid-save never truncates the user's file.
        let dir = self.path.parent().unwrap_or(Path::new("."));
        let tmp = dir.join(format!(
            ".{}.libretex-tmp",
            self.path.file_name().unwrap_or_default().to_string_lossy()
        ));
        std::fs::write(&tmp, data.as_bytes())?;
        if let Err(e) = std::fs::rename(&tmp, &self.path) {
            let _ = std::fs::remove_file(&tmp);
            // Some sync tools lock files; fall back to a direct write.
            std::fs::write(&self.path, data.as_bytes()).map_err(|_| e)?;
        }
        self.saved_hash = hash_text(&self.text);
        self.external_change = false;
        self.lossy = false;
        Ok(())
    }

    /// Reloads from disk. Returns whether the text changed.
    pub fn reload(&mut self) -> io::Result<bool> {
        let fresh = Document::open(&self.path)?;
        let changed = fresh.text != self.text;
        self.text = fresh.text;
        self.crlf = fresh.crlf;
        self.saved_hash = fresh.saved_hash;
        self.external_change = false;
        Ok(changed)
    }

    /// Called when the watcher reports the file changed on disk.
    pub fn on_disk_changed(&mut self) {
        let Ok(bytes) = std::fs::read(&self.path) else {
            return;
        };
        let disk = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
        let disk_hash = hash_text(disk.strip_prefix('\u{feff}').unwrap_or(&disk));
        if disk_hash == self.saved_hash {
            return; // our own save, or no real change
        }
        if self.is_dirty() {
            self.external_change = true;
        } else {
            let _ = self.reload();
        }
    }

    pub fn rename_to(&mut self, new_path: &Path) {
        self.path = new_path.to_path_buf();
        self.id = egui::Id::unique(("editor", new_path.to_path_buf()));
    }

    pub fn outline(&mut self) -> &[OutlineItem] {
        let h = hash_text(&self.text);
        if self.outline_cache.as_ref().is_none_or(|(oh, _)| *oh != h) {
            self.outline_cache = Some((h, outline(&self.text)));
        }
        &self.outline_cache.as_ref().unwrap().1
    }
}
