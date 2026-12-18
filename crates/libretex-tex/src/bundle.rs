//! Locating the offline TeX package bundle.
//!
//! Lookup order:
//! 1. `LIBRETEX_BUNDLE` environment variable (a `.zip`, `.ttb` or folder) —
//!    lets power users point at a full TeX Live bundle,
//! 2. `libretex-bundle.zip` next to the executable (development builds),
//! 3. the bundle embedded in the executable at build time.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::str::FromStr;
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

/// Opens the built-in bundle with `extra` layers on top. Each layer is a
/// pack zip or a folder of files (imported packages); earlier layers win.
pub fn open_layered(extra: &[PathBuf]) -> std::result::Result<Box<dyn Bundle>, String> {
    Ok(layered_over(open_bundle()?, extra))
}

/// Puts `extra` layers (pack zips or folders, highest priority first) on
/// top of `base`.
pub fn layered_over(base: Box<dyn Bundle>, extra: &[PathBuf]) -> Box<dyn Bundle> {
    if extra.is_empty() {
        return base;
    }
    let mut layers: Vec<Box<dyn Bundle>> = Vec::new();
    for path in extra {
        if path.is_dir() {
            layers.push(Box::new(DirLayer(path.clone())));
        } else {
            match tectonic_bundles::zip::ZipBundle::<std::fs::File>::open(path) {
                Ok(z) => layers.push(Box::new(z)),
                // A damaged pack must not stop every compile: skip it. The
                // documents that need it report the missing files.
                Err(e) => log_skip(path, &e.to_string()),
            }
        }
    }
    let identity = extra
        .iter()
        .map(|p| layer_identity(p))
        .collect::<Vec<_>>()
        .join("\n");
    layers.push(base);
    Box::new(LayeredBundle {
        layers,
        identity,
        digest: None,
    })
}

fn log_skip(path: &Path, why: &str) {
    eprintln!("libretex: ignoring package layer {}: {why}", path.display());
}

/// Cheap fingerprint of a layer's contents (names, sizes, times), so the
/// cached LaTeX format is rebuilt when packs or imported files change.
fn layer_identity(path: &Path) -> String {
    let stamp = |p: &Path| {
        let m = std::fs::metadata(p).ok();
        let len = m.as_ref().map_or(0, |m| m.len());
        let time = m
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        format!("{len}:{time}")
    };
    let mut id = format!("{}={}", path.display(), stamp(path));
    if path.is_dir() {
        let mut entries: Vec<String> = std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| format!("{}={}", e.file_name().to_string_lossy(), stamp(&e.path())))
            .collect();
        entries.sort();
        id.push('[');
        id.push_str(&entries.join(","));
        id.push(']');
    }
    id
}

/// Bundles searched in order; the first one that has a file provides it.
pub struct LayeredBundle {
    layers: Vec<Box<dyn Bundle>>,
    identity: String,
    digest: Option<DigestData>,
}

impl IoProvider for LayeredBundle {
    fn input_open_name(
        &mut self,
        name: &str,
        status: &mut dyn StatusBackend,
    ) -> OpenResult<InputHandle> {
        for layer in &mut self.layers {
            match layer.input_open_name(name, status) {
                OpenResult::NotAvailable => continue,
                other => return other,
            }
        }
        OpenResult::NotAvailable
    }
}

impl Bundle for LayeredBundle {
    fn get_digest(&mut self) -> Result<DigestData> {
        if let Some(d) = &self.digest {
            return Ok(*d);
        }
        // The base bundle is last; its digest names the TeX files, the
        // identity string the layers on top.
        let base = self
            .layers
            .last_mut()
            .expect("layered bundle has a base")
            .get_digest()?;
        use sha2::Digest;
        let mut h = sha2::Sha256::new();
        h.update(base.to_string().as_bytes());
        h.update(self.identity.as_bytes());
        let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let d = DigestData::from_str(&hex)?;
        self.digest = Some(d);
        Ok(d)
    }

    fn all_files(&self) -> Vec<String> {
        let mut all = BTreeSet::new();
        for l in &self.layers {
            all.extend(l.all_files());
        }
        all.into_iter().collect()
    }
}

/// A flat folder of files, looked up by name (imported packages).
struct DirLayer(PathBuf);

impl IoProvider for DirLayer {
    fn input_open_name(
        &mut self,
        name: &str,
        _status: &mut dyn StatusBackend,
    ) -> OpenResult<InputHandle> {
        // TeX asks for bare names; never let a name escape the folder.
        if name.is_empty() || name.contains(['/', '\\', ':']) || name.starts_with('.') {
            return OpenResult::NotAvailable;
        }
        let path = self.0.join(name);
        match std::fs::read(&path) {
            Ok(bytes) => OpenResult::Ok(InputHandle::new_read_only(
                name,
                std::io::Cursor::new(bytes),
                tectonic_io_base::InputOrigin::Other,
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => OpenResult::NotAvailable,
            Err(e) => OpenResult::Err(e.into()),
        }
    }
}

impl Bundle for DirLayer {
    fn get_digest(&mut self) -> Result<DigestData> {
        Ok(DigestData::zeros())
    }

    fn all_files(&self) -> Vec<String> {
        std::fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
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
