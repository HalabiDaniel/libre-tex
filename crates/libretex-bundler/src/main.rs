//! Builds LibreTeX's TeX file collections from Tectonic's TeX Live bundle:
//!
//! * the **built-in bundle** `bundle/libretex-bundle.zip`, embedded into the
//!   executable (`bundle/base/`), and
//! * the downloadable **packs** in `bundle/dist/packs/` with their
//!   `index.json` (`bundle/packs/<id>/`, kits in `bundle/kits.toml`).
//!
//! Each of them is defined by a folder with a `corpus/` of documents and an
//! `extra-files.txt` of file name patterns:
//!
//! 1. Every corpus document is compiled against Tectonic's full TeX Live
//!    bundle (downloaded on demand and cached by Tectonic, or a local
//!    `.ttb`/`.zip`/folder given with `--source`) through a
//!    [`RecordingBundle`] that notes each file TeX opens.
//! 2. Files matching `extra-files.txt` are added (TikZ libraries, beamer
//!    themes, fonts... that documents load on demand).
//! 3. For a pack, files the built-in bundle or the pack's dependencies
//!    already provide are left out.
//! 4. The zip is written deterministically, and the corpus is compiled again
//!    against the result alone (plus the base and dependencies for a pack)
//!    to prove it is complete.
//!
//! ```text
//! cargo run --release -p libretex-bundler -- [base|packs|all] [--only ID,...]
//!     [--source URL|PATH] [--keep-going]
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use libretex_core::packs::{
    INDEX_FORMAT, Kit, PACK_MANIFEST, PackIndex, PackInfo, PackManifest, hex, sha256_file,
};
use libretex_tex::{
    CompileRequest, MessageLevel, RecordingBundle, compile_with_bundle, layered_over,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tectonic_bundles::Bundle;
use tectonic_io_base::OpenResult;
use tectonic_status_base::NoopStatusBackend;

#[derive(PartialEq)]
enum Command {
    Base,
    Packs,
    All,
    /// Compile one document against the full source and against the
    /// built-in bundle plus the built packs, and compare the warnings.
    Check(PathBuf),
}

struct Args {
    command: Command,
    only: Option<Vec<String>>,
    source: String,
    root: PathBuf,
    keep_going: bool,
}

impl Args {
    fn base_zip(&self) -> PathBuf {
        self.root.join("libretex-bundle.zip")
    }
    fn dist(&self) -> PathBuf {
        self.root.join("dist").join("packs")
    }
}

fn parse_args() -> Result<Args> {
    let mut a = Args {
        command: Command::Base,
        only: None,
        source: tectonic_bundles::get_fallback_bundle_url(libretex_tex::tectonic::FORMAT_SERIAL),
        root: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bundle"),
        keep_going: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut val = || it.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "base" => a.command = Command::Base,
            "packs" => a.command = Command::Packs,
            "all" => a.command = Command::All,
            "check" => a.command = Command::Check(val()?.into()),
            "--only" => a.only = Some(val()?.split(',').map(|s| s.trim().to_string()).collect()),
            "--source" => a.source = val()?,
            "--root" => a.root = val()?.into(),
            "--keep-going" => a.keep_going = true,
            "-h" | "--help" => {
                println!(
                    "usage: libretex-bundler [base|packs|all] [--only ID,...] [--source URL|PATH] \
                     [--root DIR] [--keep-going]"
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

fn open_zip(path: &Path) -> Result<Box<dyn Bundle>> {
    Ok(Box::new(
        tectonic_bundles::zip::ZipBundle::<fs::File>::open(path)
            .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?,
    ))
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

/// `pack.toml`.
#[derive(Deserialize)]
struct PackMeta {
    name: String,
    description: String,
    #[serde(default)]
    depends: Vec<String>,
}

#[derive(Deserialize)]
struct KitsFile {
    #[serde(default)]
    kit: Vec<Kit>,
}

fn main() -> Result<()> {
    let args = parse_args()?;
    println!("source bundle: {}", args.source);
    let mut source = Source::new(&args.source)?;
    if let Command::Check(doc) = &args.command {
        return check(&args, doc);
    }
    if args.command != Command::Packs {
        build_base(&args, &mut source)?;
    }
    if args.command != Command::Base {
        build_packs(&args, &mut source)?;
    }
    Ok(())
}

/// The full TeX Live bundle, opened once for reading files.
struct Source {
    spec: String,
    bundle: Box<dyn Bundle>,
    all: Option<Vec<String>>,
}

impl Source {
    fn new(spec: &str) -> Result<Source> {
        Ok(Source {
            spec: spec.to_string(),
            bundle: open_source(spec)?,
            all: None,
        })
    }

    fn all_files(&mut self) -> &[String] {
        if self.all.is_none() {
            // Network/cached bundles load their file index lazily on first read.
            let _ = self
                .bundle
                .input_open_name("article.cls", &mut NoopStatusBackend::default());
            self.all = Some(self.bundle.all_files());
        }
        self.all.as_deref().unwrap_or_default()
    }

    fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        match self
            .bundle
            .input_open_name(name, &mut NoopStatusBackend::default())
        {
            OpenResult::Ok(mut h) => {
                let mut data = Vec::new();
                h.read_to_end(&mut data)?;
                Ok(Some(data))
            }
            OpenResult::NotAvailable => Ok(None),
            OpenResult::Err(e) => bail!("reading {name}: {e}"),
        }
    }
}

fn corpus_docs(unit: &Path) -> Result<Vec<PathBuf>> {
    let dir = unit.join("corpus");
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut docs: Vec<PathBuf> = fs::read_dir(&dir)
        .with_context(|| format!("reading corpus {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "tex"))
        .collect();
    docs.sort();
    Ok(docs)
}

/// Compiles `docs` against the full source and returns every file TeX read.
fn record(source: &str, docs: &[PathBuf], keep_going: bool) -> Result<BTreeSet<String>> {
    let accessed = Arc::new(Mutex::new(BTreeSet::new()));
    let work = std::env::temp_dir().join(format!("libretex-bundler-{}", std::process::id()));
    let mut failures = 0;
    for doc in docs {
        let req = CompileRequest {
            main_file: doc.clone(),
            output_dir: Some(work.join("out")),
            write_outputs: false,
            synctex: true,
            format_cache_dir: work.join("formats"),
            extra_layers: Vec::new(),
        };
        let bundle = RecordingBundle::new(open_source(source)?, accessed.clone());
        let out = compile_with_bundle(&req, Box::new(bundle));
        if !report(doc, &out) {
            failures += 1;
        }
    }
    if failures > 0 && !keep_going {
        bail!("{failures} corpus document(s) failed; fix them or pass --keep-going");
    }
    let names = accessed.lock().unwrap().clone();
    Ok(names)
}

fn report(doc: &Path, out: &libretex_tex::CompileOutput) -> bool {
    let name = doc.file_name().unwrap().to_string_lossy();
    if out.success {
        println!("  ok    {name} ({:.1}s)", out.elapsed.as_secs_f64());
        return true;
    }
    println!("  FAIL  {name}");
    for m in out
        .messages
        .iter()
        .filter(|m| m.level == MessageLevel::Error)
    {
        println!("        {}", m.text);
    }
    for l in out
        .log
        .lines()
        .filter(|l| l.starts_with("! ") || l.contains("not found"))
        .take(5)
    {
        println!("        {l}");
    }
    false
}

/// Adds the files matching `unit/extra-files.txt`.
fn add_patterns(unit: &Path, source: &mut Source, names: &mut BTreeSet<String>) -> Result<()> {
    let list = unit.join("extra-files.txt");
    if !list.exists() {
        return Ok(());
    }
    let patterns: Vec<String> = fs::read_to_string(&list)?
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect();
    let all = source.all_files();
    for p in &patterns {
        let mut matched = false;
        for n in all.iter().filter(|n| glob_match(p, n)) {
            names.insert(n.clone());
            matched = true;
        }
        if !matched {
            println!("  note: pattern `{p}` matched nothing");
        }
    }
    Ok(())
}

/// Writes `names` from the source into a zip with fixed timestamps (so an
/// unchanged pack rebuilds byte for byte). Returns the content digest.
fn write_zip(
    source: &mut Source,
    names: &BTreeSet<String>,
    out: &Path,
    manifest: Option<&PackManifest>,
    with_digest_file: bool,
) -> Result<String> {
    if let Some(dir) = out.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = out.with_extension("zip.partial");
    let mut zip = zip::ZipWriter::new(fs::File::create(&tmp)?);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(9))
        .last_modified_time(zip::DateTime::default());
    let mut hasher = Sha256::new();
    let mut total = 0usize;
    for name in names {
        let Some(data) = source.read(name)? else {
            println!("  warning: {name} vanished from the source bundle");
            continue;
        };
        hasher.update(name.as_bytes());
        hasher.update([0u8]);
        hasher.update((data.len() as u64).to_le_bytes());
        hasher.update(&data);
        total += data.len();
        zip.start_file(name.as_str(), opts)?;
        zip.write_all(&data)?;
    }
    let digest = hex(&hasher.finalize());
    if with_digest_file {
        zip.start_file("SHA256SUM", opts)?;
        zip.write_all(digest.as_bytes())?;
    }
    if let Some(m) = manifest {
        let mut m = m.clone();
        if m.version.is_empty() {
            m.version = digest[..10].to_string();
        }
        zip.start_file(PACK_MANIFEST, opts)?;
        zip.write_all(toml::to_string(&m)?.as_bytes())?;
    }
    zip.finish()?;
    fs::rename(&tmp, out)?;
    println!(
        "  wrote {} — {} files, {:.1} MB uncompressed, {:.1} MB zipped",
        out.file_name().unwrap().to_string_lossy(),
        names.len(),
        total as f64 / 1_048_576.0,
        fs::metadata(out)?.len() as f64 / 1_048_576.0
    );
    Ok(digest)
}

/// Compiles `docs` against `base` with `layers` on top.
fn verify(docs: &[PathBuf], base: &Path, layers: &[PathBuf]) -> Result<()> {
    let work = std::env::temp_dir().join(format!("libretex-verify-{}", std::process::id()));
    let mut failures = 0;
    for doc in docs {
        let req = CompileRequest {
            main_file: doc.clone(),
            output_dir: Some(work.join("out")),
            write_outputs: false,
            synctex: false,
            format_cache_dir: work.join("formats"),
            extra_layers: Vec::new(),
        };
        let bundle = layered_over(open_zip(base)?, layers);
        if !report(doc, &compile_with_bundle(&req, bundle)) {
            failures += 1;
        }
    }
    let _ = fs::remove_dir_all(&work);
    if failures > 0 {
        bail!("{failures} document(s) fail with the built files alone");
    }
    Ok(())
}

fn check(args: &Args, doc: &Path) -> Result<()> {
    let work = std::env::temp_dir().join(format!("libretex-check-{}", std::process::id()));
    let req = CompileRequest {
        main_file: doc.to_path_buf(),
        output_dir: None,
        write_outputs: false,
        synctex: false,
        format_cache_dir: work.join("formats"),
        extra_layers: Vec::new(),
    };
    let summary = |label: &str, out: &libretex_tex::CompileOutput| {
        let diags = libretex_core::log::parse_log(&out.log);
        let (e, w, _) = libretex_core::log::summarize(&diags);
        println!("{label}: success={} errors={e} warnings={w}", out.success);
        for d in diags
            .iter()
            .filter(|d| d.severity != libretex_core::log::Severity::BadBox)
            .take(8)
        {
            println!("    {:?}: {}", d.severity, d.message);
        }
        for m in out
            .messages
            .iter()
            .filter(|m| m.level != MessageLevel::Note)
            .take(6)
        {
            println!("    engine {:?}: {}", m.level, m.text);
        }
        for f in libretex_core::packs::missing_files(&out.log) {
            println!("    missing file: {f}");
        }
    };
    let full = compile_with_bundle(&req, open_source(&args.source)?);
    summary("full TeX Live", &full);
    let mut layers: Vec<PathBuf> = fs::read_dir(args.dist())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "zip"))
        .collect();
    layers.sort();
    if let Some(only) = &args.only {
        layers.retain(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            only.iter().any(|id| name.starts_with(&format!("{id}-")))
        });
    }
    println!(
        "layers: {}",
        layers
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let ours = compile_with_bundle(&req, layered_over(open_zip(&args.base_zip())?, &layers));
    summary("built-in + all packs", &ours);
    let _ = fs::remove_dir_all(&work);
    Ok(())
}

fn build_base(args: &Args, source: &mut Source) -> Result<()> {
    let unit = args.root.join("base");
    println!("built-in bundle ({})", unit.display());
    let docs = corpus_docs(&unit)?;
    let mut names = record(&source.spec, &docs, args.keep_going)?;
    add_patterns(&unit, source, &mut names)?;
    // The digest file is regenerated.
    names.remove("SHA256SUM");
    write_zip(source, &names, &args.base_zip(), None, true)?;
    println!("verifying...");
    verify(&docs, &args.base_zip(), &[])?;
    println!("built-in bundle ok");
    Ok(())
}

fn build_packs(args: &Args, source: &mut Source) -> Result<()> {
    let base_zip = args.base_zip();
    if !base_zip.exists() {
        bail!("{} is missing; build the base first", base_zip.display());
    }
    let mut base_bundle = open_zip(&base_zip)?;
    let base_files: BTreeSet<String> = base_bundle.all_files().into_iter().collect();
    let base_digest = base_bundle
        .get_digest()
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .to_string();

    // Read every pack definition.
    let packs_dir = args.root.join("packs");
    let mut metas: BTreeMap<String, PackMeta> = BTreeMap::new();
    for entry in
        fs::read_dir(&packs_dir).with_context(|| format!("reading {}", packs_dir.display()))?
    {
        let dir = entry?.path();
        let toml_path = dir.join("pack.toml");
        if !toml_path.is_file() {
            continue;
        }
        let id = dir.file_name().unwrap().to_string_lossy().into_owned();
        let meta: PackMeta = toml::from_str(&fs::read_to_string(&toml_path)?)
            .with_context(|| format!("parsing {}", toml_path.display()))?;
        metas.insert(id, meta);
    }

    // Dependencies first.
    let mut order: Vec<String> = Vec::new();
    fn visit(
        id: &str,
        metas: &BTreeMap<String, PackMeta>,
        order: &mut Vec<String>,
        stack: &mut Vec<String>,
    ) -> Result<()> {
        if order.iter().any(|o| o == id) {
            return Ok(());
        }
        if stack.iter().any(|s| s == id) {
            bail!("dependency cycle: {} -> {id}", stack.join(" -> "));
        }
        let meta = metas
            .get(id)
            .with_context(|| format!("unknown pack `{id}`"))?;
        stack.push(id.to_string());
        for d in &meta.depends {
            visit(d, metas, order, stack)?;
        }
        stack.pop();
        order.push(id.to_string());
        Ok(())
    }
    let wanted: Vec<String> = args
        .only
        .clone()
        .unwrap_or_else(|| metas.keys().cloned().collect());
    for id in &wanted {
        visit(id, &metas, &mut order, &mut Vec::new())?;
    }

    let dist = args.dist();
    let _ = fs::remove_dir_all(&dist);
    fs::create_dir_all(&dist)?;

    struct Built {
        zip: PathBuf,
        files: BTreeSet<String>,
        info: PackInfo,
    }
    let mut built: BTreeMap<String, Built> = BTreeMap::new();
    for id in &order {
        let meta = &metas[id];
        let unit = packs_dir.join(id);
        println!("pack `{id}`");

        // Transitive dependencies, nearest first.
        let mut deps: Vec<String> = Vec::new();
        let mut queue: Vec<String> = meta.depends.clone();
        while let Some(d) = queue.pop() {
            if !deps.contains(&d) {
                queue.extend(metas[&d].depends.iter().cloned());
                deps.push(d);
            }
        }

        let docs = corpus_docs(&unit)?;
        let mut names = record(&source.spec, &docs, args.keep_going)?;
        add_patterns(&unit, source, &mut names)?;
        names.retain(|n| {
            n != "SHA256SUM"
                && !base_files.contains(n)
                && !deps.iter().any(|d| built[d].files.contains(n))
        });
        if names.is_empty() {
            println!("  warning: pack `{id}` adds no files");
        }

        let mut manifest = PackManifest {
            id: id.clone(),
            name: meta.name.clone(),
            description: meta.description.clone(),
            version: String::new(),
            depends: meta.depends.clone(),
        };
        let tmp = dist.join(format!("{id}.zip"));
        let digest = write_zip(source, &names, &tmp, Some(&manifest), false)?;
        manifest.version = digest[..10].to_string();
        let info0 = PackInfo {
            id: id.clone(),
            version: manifest.version.clone(),
            ..Default::default()
        };
        let file_name = libretex_core::packs::PackStore::file_name_for(&info0);
        let zip_path = dist.join(&file_name);
        fs::rename(&tmp, &zip_path)?;

        let layers: Vec<PathBuf> = std::iter::once(zip_path.clone())
            .chain(deps.iter().map(|d| built[d].zip.clone()))
            .collect();
        println!("  verifying...");
        verify(&docs, &base_zip, &layers)?;

        let info = PackInfo {
            id: id.clone(),
            name: meta.name.clone(),
            description: meta.description.clone(),
            version: manifest.version.clone(),
            size: fs::metadata(&zip_path)?.len(),
            sha256: sha256_file(&zip_path)?,
            url: file_name,
            depends: meta.depends.clone(),
            files: names.iter().cloned().collect(),
        };
        built.insert(
            id.clone(),
            Built {
                zip: zip_path,
                files: names,
                info,
            },
        );
    }

    let kits: Vec<Kit> = match fs::read_to_string(args.root.join("kits.toml")) {
        Ok(t) => {
            toml::from_str::<KitsFile>(&t)
                .context("parsing kits.toml")?
                .kit
        }
        Err(_) => Vec::new(),
    };
    for k in &kits {
        for p in &k.packs {
            if !metas.contains_key(p) {
                bail!("kit `{}` names unknown pack `{p}`", k.id);
            }
        }
    }
    let index = PackIndex {
        format: INDEX_FORMAT,
        base_digest,
        packs: order.iter().map(|id| built[id].info.clone()).collect(),
        kits,
    };
    fs::write(dist.join("index.json"), index.to_json())?;
    let total: u64 = index.packs.iter().map(|p| p.size).sum();
    println!(
        "wrote {} packs ({:.1} MB) and index.json to {}",
        index.packs.len(),
        total as f64 / 1_048_576.0,
        dist.display()
    );
    Ok(())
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
