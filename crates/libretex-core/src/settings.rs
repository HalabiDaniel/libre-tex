//! User preferences.
//!
//! LibreTeX is a single executable, so settings support two locations:
//!
//! * **Portable mode** – if a file named `libretex.portable` (or an existing
//!   `libretex-settings.toml`) sits next to the executable, settings are
//!   stored there. Copy the folder to a USB stick and everything travels.
//! * **Installed mode** – otherwise `%APPDATA%\LibreTeX\settings.toml` on
//!   Windows (`~/.config/libretex` on Linux, `~/Library/Application Support`
//!   on macOS).
//!
//! There are no accounts and nothing ever leaves the machine.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const APP_DIR_NAME: &str = "LibreTeX";
const PORTABLE_MARKER: &str = "libretex.portable";
const PORTABLE_SETTINGS: &str = "libretex-settings.toml";
const SETTINGS_FILE: &str = "settings.toml";
pub const MAX_RECENT: usize = 12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    pub editor_font_size: f32,
    pub ui_scale: f32,
    pub word_wrap: bool,
    pub line_numbers: bool,
    /// Recompile automatically while typing.
    pub auto_compile: bool,
    /// Idle time after the last keystroke before saving + compiling.
    pub auto_compile_delay_ms: u64,
    /// Save dirty buffers automatically before compiling (required for the
    /// instant preview to see unsaved changes).
    pub autosave: bool,
    /// Generate SyncTeX data for source <-> PDF navigation.
    pub synctex: bool,
    pub recent_projects: Vec<PathBuf>,
    /// Main document chosen by the user, per project root.
    pub main_files: BTreeMap<PathBuf, PathBuf>,
    pub pdf_zoom: f32,
    pub show_bad_boxes: bool,
    /// Where the list of downloadable package packs comes from. An
    /// `http(s)://` URL, or a local path to an `index.json` (offline mirror).
    pub packs_index_url: String,
}

/// The pack index published with LibreTeX releases.
pub const DEFAULT_PACKS_INDEX_URL: &str =
    "https://github.com/HalabiDaniel/libre-tex/releases/download/packs/index.json";

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: Theme::System,
            editor_font_size: 14.0,
            ui_scale: 1.0,
            word_wrap: true,
            line_numbers: true,
            auto_compile: true,
            auto_compile_delay_ms: 800,
            autosave: true,
            synctex: true,
            recent_projects: Vec::new(),
            main_files: BTreeMap::new(),
            pdf_zoom: 1.0,
            show_bad_boxes: false,
            packs_index_url: DEFAULT_PACKS_INDEX_URL.to_string(),
        }
    }
}

impl Settings {
    /// Where settings live for this executable (see module docs).
    pub fn location() -> Option<PathBuf> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        if let Some(dir) = &exe_dir
            && (dir.join(PORTABLE_MARKER).exists() || dir.join(PORTABLE_SETTINGS).exists())
        {
            return Some(dir.join(PORTABLE_SETTINGS));
        }
        dirs::config_dir().map(|d| d.join(APP_DIR_NAME).join(SETTINGS_FILE))
    }

    /// Directory for regenerable data (the compiled LaTeX format file).
    /// In portable mode this is next to the executable as well.
    pub fn cache_dir() -> Option<PathBuf> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        if let Some(dir) = &exe_dir
            && (dir.join(PORTABLE_MARKER).exists() || dir.join(PORTABLE_SETTINGS).exists())
        {
            return Some(dir.join("libretex-cache"));
        }
        dirs::cache_dir().map(|d| d.join(APP_DIR_NAME))
    }

    /// Directory for data that must survive cache clean-ups: downloaded
    /// package packs and imported packages. `%LOCALAPPDATA%\LibreTeX` on
    /// Windows, or `libretex-data` next to the executable in portable mode.
    pub fn data_dir() -> Option<PathBuf> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        if let Some(dir) = &exe_dir
            && (dir.join(PORTABLE_MARKER).exists() || dir.join(PORTABLE_SETTINGS).exists())
        {
            return Some(dir.join("libretex-data"));
        }
        dirs::data_local_dir().map(|d| d.join(APP_DIR_NAME))
    }

    pub fn load() -> Settings {
        Self::location()
            .map(|p| Self::load_from(&p))
            .unwrap_or_default()
    }

    /// Missing or corrupt files fall back to defaults rather than failing.
    pub fn load_from(path: &Path) -> Settings {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .map(Settings::sanitized)
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        match Self::location() {
            Some(p) => self.save_to(&p),
            None => Ok(()),
        }
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        // Write-then-rename so a crash never leaves a half-written file.
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, path)
    }

    fn sanitized(mut self) -> Settings {
        self.editor_font_size = self.editor_font_size.clamp(8.0, 40.0);
        self.ui_scale = self.ui_scale.clamp(0.5, 3.0);
        self.pdf_zoom = self.pdf_zoom.clamp(0.25, 5.0);
        self.auto_compile_delay_ms = self.auto_compile_delay_ms.clamp(150, 10_000);
        self.recent_projects.truncate(MAX_RECENT);
        if self.packs_index_url.trim().is_empty() {
            self.packs_index_url = DEFAULT_PACKS_INDEX_URL.to_string();
        }
        self
    }

    /// Moves `root` to the front of the recent list.
    pub fn touch_recent(&mut self, root: &Path) {
        self.recent_projects.retain(|p| p != root);
        self.recent_projects.insert(0, root.to_path_buf());
        self.recent_projects.truncate(MAX_RECENT);
    }

    pub fn forget_recent(&mut self, root: &Path) {
        self.recent_projects.retain(|p| p != root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_sanitize() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s/settings.toml");
        let mut s = Settings {
            theme: Theme::Dark,
            editor_font_size: 99.0,
            ..Default::default()
        };
        s.main_files
            .insert(PathBuf::from("/p"), PathBuf::from("/p/main.tex"));
        for i in 0..20 {
            s.touch_recent(Path::new(&format!("/proj{i}")));
        }
        s.touch_recent(Path::new("/proj5"));
        assert_eq!(s.recent_projects[0], PathBuf::from("/proj5"));
        assert_eq!(s.recent_projects.len(), MAX_RECENT);
        s.save_to(&path).unwrap();
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.theme, Theme::Dark);
        assert_eq!(loaded.editor_font_size, 40.0);
        assert_eq!(loaded.main_files.len(), 1);
    }

    #[test]
    fn corrupt_or_partial_files_use_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.toml");
        fs::write(&p, "this is { not toml").unwrap();
        assert_eq!(Settings::load_from(&p), Settings::default());
        fs::write(&p, "word_wrap = false\n").unwrap();
        let s = Settings::load_from(&p);
        assert!(!s.word_wrap);
        assert!(s.auto_compile);
    }
}
