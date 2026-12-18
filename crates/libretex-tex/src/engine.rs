//! Runs Tectonic's processing session fully in memory.

use std::fmt::Arguments;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tectonic::driver::{OutputFormat, PassSetting, ProcessingSessionBuilder};
use tectonic::status::{MessageKind, StatusBackend};
use tectonic_bundles::Bundle;

use crate::{CompileOutput, CompileRequest, EngineMessage, MessageLevel};

/// XeTeX, BibTeX and xdvipdfmx keep process-global state: one at a time.
static ENGINE_LOCK: Mutex<()> = Mutex::new(());

/// ICU data trimmed to what the engine uses, when the build had it (see
/// `icu` in build.rs).
#[cfg(libretex_trimmed_icu)]
mod icu_data {
    include!(concat!(env!("OUT_DIR"), "/icu_data.rs"));

    /// Makes ICU read the trimmed data. In a static build it is already
    /// ICU's built-in data (it replaces `icudt<NN>_dat`); this also covers
    /// builds that link ICU's data library, and keeps the data from being
    /// left out by the linker.
    pub(crate) fn install() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let mut err = 0;
            // SAFETY: the data is a valid ICU common data file that lives
            // for the whole program, aligned as ICU requires.
            unsafe { udata_set_common_data(ICU_DATA.0.as_ptr(), &mut err) };
            if err > 0 {
                eprintln!("libretex: ICU did not accept the built-in data (error {err})");
            }
        });
    }
}

/// Size of the trimmed ICU data compiled into this build, if any.
pub fn trimmed_icu_data_len() -> Option<usize> {
    #[cfg(libretex_trimmed_icu)]
    return Some(icu_data::ICU_DATA.0.len());
    #[cfg(not(libretex_trimmed_icu))]
    None
}

/// Collects driver messages instead of printing them to a terminal.
#[derive(Default)]
struct CollectingStatus {
    messages: Vec<EngineMessage>,
}

impl StatusBackend for CollectingStatus {
    fn report(&mut self, kind: MessageKind, args: Arguments, err: Option<&tectonic::Error>) {
        let level = match kind {
            MessageKind::Note => MessageLevel::Note,
            MessageKind::Warning => MessageLevel::Warning,
            MessageKind::Error => MessageLevel::Error,
        };
        let mut text = args.to_string();
        if let Some(e) = err {
            for cause in e.chain() {
                text.push_str(": ");
                text.push_str(&cause.to_string());
            }
        }
        self.messages.push(EngineMessage { level, text });
    }

    fn dump_error_logs(&mut self, _output: &[u8]) {
        // The full log is returned separately and parsed into diagnostics.
    }
}

/// Compiles `req` against an explicit bundle. Used by [`crate::compile`] and
/// by the bundle builder (with a [`crate::RecordingBundle`]).
pub fn compile_with_bundle(req: &CompileRequest, mut bundle: Box<dyn Bundle>) -> CompileOutput {
    let start = std::time::Instant::now();
    let _guard = ENGINE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    #[cfg(libretex_trimmed_icu)]
    icu_data::install();
    let digest = bundle.get_digest().ok().map(|d| d.to_string());

    let main = req.main_file.as_path();
    let Some(file_name) = main.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return CompileOutput::failed(format!("invalid main file {}", main.display()));
    };
    if !main.is_file() {
        return CompileOutput::failed(format!("main file {} does not exist", main.display()));
    }
    if let Err(e) = fs::create_dir_all(&req.format_cache_dir) {
        return CompileOutput::failed(format!(
            "cannot create format cache {}: {e}",
            req.format_cache_dir.display()
        ));
    }

    let mut status = CollectingStatus::default();

    // The engine is C/C++ code behind an FFI boundary; a panic in the Rust
    // driver must not take the editor (and unsaved work) down with it.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut sb = ProcessingSessionBuilder::default(); // shell-escape disabled
        sb.bundle(bundle)
            .primary_input_path(main)
            .tex_input_name(&file_name)
            .format_name("latex")
            .format_cache_path(&req.format_cache_dir)
            .output_format(OutputFormat::Pdf)
            .pass(PassSetting::Default) // reruns TeX + BibTeX as needed
            .keep_logs(true)
            .keep_intermediates(false)
            .print_stdout(false)
            .synctex(req.synctex)
            // Tectonic defaults to 1970-01-01 (deterministic builds), which
            // would make \today print the wrong date.
            .build_date(build_date())
            .do_not_write_output_files();

        let mut session = match sb.create(&mut status) {
            Ok(s) => s,
            Err(e) => return Err(e),
        };
        let run = session.run(&mut status);
        Ok((run, session.into_file_data()))
    }));

    let mut out = CompileOutput {
        messages: Vec::new(),
        ..Default::default()
    };
    let stem = Path::new(&file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "texput".into());

    if let Some(d) = &digest {
        prune_formats(&req.format_cache_dir, d);
    }

    match result {
        Err(_) => {
            status.messages.push(EngineMessage {
                level: MessageLevel::Error,
                text: "the TeX engine crashed internally".into(),
            });
        }
        Ok(Err(e)) => {
            status.report(
                MessageKind::Error,
                format_args!("failed to start the LaTeX engine"),
                Some(&e),
            );
        }
        Ok(Ok((run, mut files))) => {
            if let Err(e) = &run {
                status.report(
                    MessageKind::Error,
                    format_args!("compilation failed"),
                    Some(e),
                );
            }
            if let Some(log) = files.remove(&format!("{stem}.log")) {
                out.log = String::from_utf8_lossy(&log.data).into_owned();
            }
            out.pdf = files.remove(&format!("{stem}.pdf")).map(|f| f.data);
            out.synctex = files.remove(&format!("{stem}.synctex.gz")).map(|f| f.data);
            out.success = run.is_ok() && out.pdf.is_some();
        }
    }

    if req.write_outputs {
        let dir = req
            .output_dir
            .clone()
            .or_else(|| main.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        if let Some(pdf) = &out.pdf {
            match write_atomically(&dir.join(format!("{stem}.pdf")), pdf) {
                Ok(p) => out.pdf_path = Some(p),
                Err(e) => status.messages.push(EngineMessage {
                    level: MessageLevel::Warning,
                    text: format!(
                        "could not write {stem}.pdf ({e}); is it open in another program? \
                         The preview is still up to date."
                    ),
                }),
            }
        }
        if let Some(sync) = &out.synctex {
            let _ = write_atomically(&dir.join(format!("{stem}.synctex.gz")), sync);
        }
    }

    out.messages = status.messages;
    out.elapsed = start.elapsed();
    out
}

/// "Now", unless `SOURCE_DATE_EPOCH` asks for a reproducible date.
fn build_date() -> std::time::SystemTime {
    std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .and_then(|secs| {
            std::time::SystemTime::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(secs))
        })
        .unwrap_or_else(std::time::SystemTime::now)
}

/// Writes to a temporary sibling and renames it over the target, so PDF
/// viewers watching the file never see a half-written document.
fn write_atomically(path: &Path, data: &[u8]) -> std::io::Result<PathBuf> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".{}.libretex-tmp",
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    fs::write(&tmp, data)?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(path.to_path_buf())
}

/// Every change of installed packs or imported files gives the bundle a new
/// digest and so a new ~20 MB format file. Keep the current one and the two
/// most recent others (switching back is then instant); delete the rest.
fn prune_formats(dir: &Path, current: &str) {
    let mut old: Vec<(std::time::SystemTime, std::path::PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".fmt") || name.starts_with(current) {
                return None;
            }
            let time = e.metadata().and_then(|m| m.modified()).ok()?;
            Some((time, e.path()))
        })
        .collect();
    old.sort_by_key(|e| std::cmp::Reverse(e.0));
    for (_, path) in old.into_iter().skip(2) {
        let _ = fs::remove_file(path);
    }
}
