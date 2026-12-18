//! Builds `bundle/libretex-bundle.zip`, the curated offline TeX package
//! bundle that gets embedded into `libretex.exe`.
//!
//! How it works:
//! 1. Every document in the corpus folder is compiled against Tectonic's
//!    full TeX Live bundle (downloaded on demand by range requests and cached
//!    by Tectonic, or a local `.ttb`/`.zip`/folder given with `--source`),
//!    through a [`RecordingBundle`] that notes each file TeX opens — including
//!    everything needed to build the LaTeX format itself.
//! 2. Files matching the patterns in `extra-files.txt` are added on top
//!    (TikZ libraries, beamer themes, language files... that a document may
//!    load on demand).
//! 3. Everything is written into a deflated zip plus the `SHA256SUM` digest
//!    Tectonic uses to key its format cache.
//!
//! ```text
//! cargo run --release -p libretex-bundler -- [--source URL|PATH] [--corpus DIR]
//!     [--extra FILE] [--out FILE] [--keep-going]
//! ```

use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use libretex_tex::{CompileRequest, MessageLevel, RecordingBundle, compile_with_bundle};
use sha2::{Digest, Sha256};
use tectonic_bundles::Bundle;
use tectonic_io_base::OpenResult;
use tectonic_status_base::NoopStatusBackend;

struct Args {
    source: String,
    corpus: PathBuf,
    extra: PathBuf,
    out: PathBuf,
    keep_going: bool,
}

fn parse_args() -> Result<Args> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bundle");
    let mut a = Args {
        source: tectonic_bundles::get_fallback_bundle_url(libretex_tex::tectonic::FORMAT_SERIAL),
        corpus: root.join("corpus"),
        extra: root.join("extra-files.txt"),
        out: root.join("libretex-bundle.zip"),
        keep_going: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut val = || it.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--source" => a.source = val()?,
            "--corpus" => a.corpus = val()?.into(),
            "--extra" => a.extra = val()?.into(),
            "--out" => a.out = val()?.into(),
            "--keep-going" => a.keep_going = true,
            "-h" | "--help" => {
                println!(
                    "usage: libretex-bundler [--source URL|PATH] [--corpus DIR] [--extra FILE] [--out FILE] [--keep-going]"
                );
                std::process::exit(0);
            }
            other => bail!("unknown argument {other}"),
        }
    }
    Ok(a)
}

fn open_source(source: &str) -> Result<Box<dyn Bundle>> {
    tectonic_bundles::detect_bundle(source.to_string(), false, None)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .with_context(|| format!("cannot open bundle {source}"))
}

/// `*` matches any run of characters; everything else is literal.
fn glob_match(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == name;
    }
    let mut rest = name;
    if !rest.starts_with(parts[0]) {
        return false;
    }
    rest = &rest[parts[0].len()..];
    for (i, part) in parts.iter().enumerate().skip(1) {
        if i == parts.len() - 1 {
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(p) => rest = &rest[p + part.len()..],
            None => return false,
        }
    }
    true
}

fn main() -> Result<()> {
    let args = parse_args()?;
    println!("source bundle: {}", args.source);

    let accessed = Arc::new(Mutex::new(BTreeSet::new()));
    let work = std::env::temp_dir().join(format!("libretex-bundler-{}", std::process::id()));
    let fmt_cache = work.join("formats");
    let out_dir = work.join("out");
    fs::create_dir_all(&out_dir)?;

    // 1. Compile the corpus through the recorder.
    let mut docs: Vec<PathBuf> = fs::read_dir(&args.corpus)
        .with_context(|| format!("reading corpus {}", args.corpus.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "tex"))
        .collect();
    docs.sort();
    let mut failures = 0;
    for doc in &docs {
        let req = CompileRequest {
            main_file: doc.clone(),
            output_dir: Some(out_dir.clone()),
            write_outputs: true,
            synctex: true,
            format_cache_dir: fmt_cache.clone(),
        };
        let bundle = RecordingBundle::new(open_source(&args.source)?, accessed.clone());
        let out = compile_with_bundle(&req, Box::new(bundle));
        let name = doc.file_name().unwrap().to_string_lossy();
        if out.success {
            println!("  ok    {name} ({:.1}s)", out.elapsed.as_secs_f64());
        } else {
            failures += 1;
            println!("  FAIL  {name}");
            for m in out
                .messages
                .iter()
                .filter(|m| m.level == MessageLevel::Error)
            {
                println!("        {}", m.text);
            }
            for d in libretex_core_log_errors(&out.log) {
                println!("        {d}");
            }
        }
    }
    if failures > 0 && !args.keep_going {
        bail!("{failures} corpus document(s) failed; fix them or pass --keep-going");
    }

    // 2. Extra patterns.
    let mut names: BTreeSet<String> = accessed.lock().unwrap().clone();
    let recorded = names.len();
    if args.extra.exists() {
        let patterns: Vec<String> = fs::read_to_string(&args.extra)?
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(String::from)
            .collect();
        let mut src = open_source(&args.source)?;
        // Network/cached bundles load their file index lazily on first read.
        let _ = src.input_open_name("article.cls", &mut NoopStatusBackend::default());
        let all = src.all_files();
        println!("source bundle lists {} files", all.len());
        for p in &patterns {
            let before = names.len();
            names.extend(all.iter().filter(|n| glob_match(p, n)).cloned());
            if names.len() == before && !all.iter().any(|n| glob_match(p, n)) {
                println!("  note: pattern `{p}` matched nothing");
            }
        }
    }
    // The digest file is regenerated below.
    names.remove("SHA256SUM");
    println!(
        "{} files ({} recorded from the corpus, {} from extra patterns)",
        names.len(),
        recorded,
        names.len().saturating_sub(recorded)
    );

    // 3. Write the zip.
    if let Some(dir) = args.out.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = args.out.with_extension("zip.partial");
    let mut zip = zip::ZipWriter::new(fs::File::create(&tmp)?);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(9));
    let mut source = open_source(&args.source)?;
    let mut status = NoopStatusBackend::default();
    let mut hasher = Sha256::new();
    let mut total = 0usize;
    for name in &names {
        let mut handle = match source.input_open_name(name, &mut status) {
            OpenResult::Ok(h) => h,
            OpenResult::NotAvailable => {
                println!("  warning: {name} vanished from the source bundle");
                continue;
            }
            OpenResult::Err(e) => bail!("reading {name}: {e}"),
        };
        let mut data = Vec::new();
        handle.read_to_end(&mut data)?;
        hasher.update(name.as_bytes());
        hasher.update([0u8]);
        hasher.update((data.len() as u64).to_le_bytes());
        hasher.update(&data);
        total += data.len();
        zip.start_file(name.as_str(), opts)?;
        zip.write_all(&data)?;
    }
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    zip.start_file("SHA256SUM", opts)?;
    zip.write_all(digest.as_bytes())?;
    zip.finish()?;
    fs::rename(&tmp, &args.out)?;

    let size = fs::metadata(&args.out)?.len();
    println!(
        "wrote {} — {:.1} MB uncompressed, {:.1} MB zipped, digest {}",
        args.out.display(),
        total as f64 / 1_048_576.0,
        size as f64 / 1_048_576.0,
        &digest[..16]
    );
    let _ = fs::remove_dir_all(&work);

    // Sanity check: the result must compile the corpus on its own.
    verify(&args.out, &docs)?;
    Ok(())
}

/// Re-compiles the corpus against the new bundle alone.
fn verify(bundle_path: &Path, docs: &[PathBuf]) -> Result<()> {
    println!("verifying the curated bundle...");
    let work = std::env::temp_dir().join(format!("libretex-verify-{}", std::process::id()));
    let mut failures = 0;
    for doc in docs {
        let bundle = tectonic_bundles::zip::ZipBundle::open(bundle_path)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let req = CompileRequest {
            main_file: doc.clone(),
            output_dir: Some(work.join("out")),
            write_outputs: false,
            synctex: false,
            format_cache_dir: work.join("formats"),
        };
        let out = compile_with_bundle(&req, Box::new(bundle));
        let name = doc.file_name().unwrap().to_string_lossy();
        if out.success {
            println!("  ok    {name} ({:.1}s)", out.elapsed.as_secs_f64());
        } else {
            failures += 1;
            println!("  FAIL  {name}");
            for m in out
                .messages
                .iter()
                .filter(|m| m.level == MessageLevel::Error)
            {
                println!("        {}", m.text);
            }
        }
    }
    let _ = fs::remove_dir_all(&work);
    if failures > 0 {
        bail!("{failures} document(s) fail with the curated bundle");
    }
    println!("all corpus documents compile offline with the curated bundle");
    Ok(())
}

/// First few `! error` lines of a log, for quick feedback.
fn libretex_core_log_errors(log: &str) -> Vec<String> {
    log.lines()
        .filter(|l| l.starts_with("! ") || l.contains(".tex:") && l.contains(": "))
        .take(5)
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::glob_match;

    #[test]
    fn globs() {
        assert!(glob_match(
            "tikzlibrary*.code.tex",
            "tikzlibrarycalc.code.tex"
        ));
        assert!(!glob_match("tikzlibrary*.code.tex", "pgflibraryx.code.tex"));
        assert!(glob_match("*.bst", "plain.bst"));
        assert!(glob_match("exact.sty", "exact.sty"));
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(!glob_match("a*b*c", "aXXcYYb"));
    }
}
