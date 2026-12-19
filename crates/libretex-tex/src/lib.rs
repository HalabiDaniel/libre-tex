//! The LaTeX compiler used by LibreTeX: [Tectonic](https://tectonic-typesetting.github.io)
//! (a self-contained XeTeX + BibTeX + xdvipdfmx) linked into the executable,
//! reading TeX packages from an offline bundle that is embedded as well.
//!
//! Nothing here touches the network. Compilation happens fully in memory; only
//! the final PDF (and SyncTeX file) are written next to the main document, so
//! project folders stay free of `.aux`/`.log` clutter.

use std::path::PathBuf;
use std::time::Duration;

#[cfg(feature = "engine")]
mod bundle;
#[cfg(feature = "engine")]
mod engine;

#[cfg(feature = "engine")]
pub use bundle::{LayeredBundle, RecordingBundle, layered_over, open_bundle, open_layered};
#[cfg(feature = "engine")]
pub use engine::{compile_with_bundle, trimmed_icu_data_len};

/// Re-exported so tools (the bundle builder) use the exact same versions.
#[cfg(feature = "engine")]
pub use {tectonic, tectonic_bundles};

/// What to compile.
#[derive(Clone, Debug)]
pub struct CompileRequest {
    /// The root `.tex` document.
    pub main_file: PathBuf,
    /// Where to write the PDF. `None` = next to the main file.
    pub output_dir: Option<PathBuf>,
    /// Write the PDF (and SyncTeX file) to disk. When `false` the PDF is only
    /// returned in memory.
    pub write_outputs: bool,
    pub synctex: bool,
    /// Where the compiled LaTeX format (`.fmt`) is cached. Generating it
    /// takes a few seconds and happens once per bundle version.
    pub format_cache_dir: PathBuf,
    /// Package layers read before the built-in bundle, highest priority
    /// first: folders of imported files and installed pack zips.
    pub extra_layers: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageLevel {
    Note,
    Warning,
    Error,
}

/// A message from the engine driver itself (as opposed to the TeX log), e.g.
/// "file `foo.sty` not found in bundle".
#[derive(Clone, Debug)]
pub struct EngineMessage {
    pub level: MessageLevel,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct CompileOutput {
    /// The engine finished without a fatal error *and* produced a PDF.
    pub success: bool,
    pub pdf: Option<Vec<u8>>,
    pub pdf_path: Option<PathBuf>,
    /// Gzipped SyncTeX data, if requested.
    pub synctex: Option<Vec<u8>>,
    /// The TeX `.log` of the last pass.
    pub log: String,
    pub messages: Vec<EngineMessage>,
    pub elapsed: Duration,
}

impl CompileOutput {
    pub fn failed(message: impl Into<String>) -> Self {
        CompileOutput {
            messages: vec![EngineMessage {
                level: MessageLevel::Error,
                text: message.into(),
            }],
            ..Default::default()
        }
    }
}

/// Is a TeX engine compiled into this build?
pub const ENGINE_AVAILABLE: bool = cfg!(feature = "engine");

/// Is the package bundle embedded in the executable?
pub const BUNDLE_EMBEDDED: bool = cfg!(libretex_embedded_bundle);

/// Compiles a document with the default (embedded or side-loaded) bundle.
///
/// Tectonic's engines keep global state, so calls are serialised; run this
/// on a worker thread.
pub fn compile(req: &CompileRequest) -> CompileOutput {
    #[cfg(feature = "engine")]
    {
        let start = std::time::Instant::now();
        let mut out = match open_layered(&req.extra_layers) {
            Ok(b) => compile_with_bundle(req, b),
            Err(e) => CompileOutput::failed(e),
        };
        out.elapsed = start.elapsed();
        out
    }
    #[cfg(not(feature = "engine"))]
    {
        let _ = req;
        CompileOutput::failed(
            "This build of LibreTeX was compiled without the TeX engine (feature `engine`).",
        )
    }
}

/// Human readable description of where TeX packages come from.
pub fn bundle_description() -> String {
    #[cfg(feature = "engine")]
    {
        bundle::describe()
    }
    #[cfg(not(feature = "engine"))]
    {
        "no TeX engine in this build".to_string()
    }
}
