//! Locating the offline TeX package bundle.
//!
//! Lookup order:
//! 1. `LIBRETEX_BUNDLE` environment variable (a `.zip`, `.ttb` or folder) —
//!    lets power users point at a full TeX Live bundle,
//! 2. `libretex-bundle.zip` next to the executable (development builds),
//! 3. the bundle embedded in the executable at build time.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tectonic_bundles::Bundle;
use tectonic_errors::prelude::*;
use tectonic_io_base::{InputHandle, IoProvider, OpenResult, digest::DigestData};
use tectonic_status_base::StatusBackend;

pub const SIDE_BUNDLE_NAME: &str = "libretex-bundle.zip";
pub const BUNDLE_ENV: &str = "LIBRETEX_BUNDLE";

#[cfg(libretex_embedded_bundle)]
static EMBEDDED: &[u8] = include_bytes!(env!("LIBRETEX_BUNDLE_PATH"));

enum Source {
    Path(PathBuf),
    #[cfg(libretex_embedded_bundle)]
    Embedded,
}

fn locate() -> Option<Source> {
    if let Some(p) = std::env::var_os(BUNDLE_ENV).filter(|p| !p.is_empty()) {
        return Some(Source::Path(PathBuf::from(p)));
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.to_path_buf()))
    {
        let side = dir.join(SIDE_BUNDLE_NAME);
        if side.is_file() {
            return Some(Source::Path(side));
        }
    }
    #[cfg(libretex_embedded_bundle)]
    {
        Some(Source::Embedded)
    }
    #[cfg(not(libretex_embedded_bundle))]
    {
        None
    }
}

pub fn describe() -> String {
    match locate() {
        Some(Source::Path(p)) => format!("bundle at {}", p.display()),
        #[cfg(libretex_embedded_bundle)]
        Some(Source::Embedded) => format!(
            "embedded offline bundle ({:.1} MB)",
            EMBEDDED.len() as f64 / 1_048_576.0
        ),
        None => "no package bundle found".to_string(),
    }
}

/// Opens the bundle LibreTeX compiles against.
pub fn open_bundle() -> std::result::Result<Box<dyn Bundle>, String> {
    match locate() {
        Some(Source::Path(p)) => {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !(p.is_dir() || ext == "zip" || ext == "ttb") {
                return Err(format!(
                    "{}: bundle must be a .zip, a .ttb or a folder",
                    p.display()
                ));
            }
            // Only local paths reach detect_bundle, so no network access.
            match tectonic_bundles::detect_bundle(p.display().to_string(), true, None) {
                Ok(Some(b)) => Ok(b),
                Ok(None) => Err(format!("{}: unrecognised bundle", p.display())),
                Err(e) => Err(format!("{}: {e}", p.display())),
            }
        }
        #[cfg(libretex_embedded_bundle)]
        Some(Source::Embedded) => {
            tectonic_bundles::zip::ZipBundle::new(std::io::Cursor::new(EMBEDDED))
                .map(|b| Box::new(b) as Box<dyn Bundle>)
                .map_err(|e| format!("embedded bundle is corrupt: {e}"))
        }
        None => Err(format!(
            "No TeX package bundle available. This build has no embedded bundle; put \
             {SIDE_BUNDLE_NAME} next to the executable or set {BUNDLE_ENV}."
        )),
    }
}

/// Wraps a bundle and records the name of every file successfully read from
/// it. The bundle builder compiles a corpus of documents through this to
/// learn exactly which TeX files the curated bundle must contain.
pub struct RecordingBundle {
    inner: Box<dyn Bundle>,
    pub accessed: Arc<Mutex<BTreeSet<String>>>,
}

impl RecordingBundle {
    pub fn new(inner: Box<dyn Bundle>, accessed: Arc<Mutex<BTreeSet<String>>>) -> Self {
        RecordingBundle { inner, accessed }
    }
}

impl IoProvider for RecordingBundle {
    fn input_open_name(
        &mut self,
        name: &str,
        status: &mut dyn StatusBackend,
    ) -> OpenResult<InputHandle> {
        let r = self.inner.input_open_name(name, status);
        if let OpenResult::Ok(_) = &r {
            self.accessed.lock().unwrap().insert(name.to_string());
        }
        r
    }
}

impl Bundle for RecordingBundle {
    fn get_digest(&mut self) -> Result<DigestData> {
        self.inner.get_digest()
    }

    fn all_files(&self) -> Vec<String> {
        self.inner.all_files()
    }
}
