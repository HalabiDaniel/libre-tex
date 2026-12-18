//! Package packs: optional collections of TeX files that extend the small
//! bundle built into the executable.
//!
//! * A **pack** is a zip of TeX files (packages, classes, fonts, styles)
//!   plus a [`PACK_MANIFEST`]. Packs are built by `libretex-bundler` from
//!   TeX Live and published with an [`PackIndex`] (`index.json`).
//! * A **kit** is a named set of packs installed with one click
//!   ("Student", "Researcher", ...).
//! * **Imported** files are the user's own packages, copied into a folder
//!   that every project can use.
//!
//! Installed packs and imported files live in a [`PackStore`] under the
//! per-user data folder. The engine reads them in this order: imported
//! files, installed packs, the built-in bundle. Nothing here touches the
//! network; downloading is the app's job.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Index format this build understands. Bumped only for incompatible
/// changes; older apps then ask the user to update.
pub const INDEX_FORMAT: u32 = 1;
/// Manifest stored inside every pack zip.
pub const PACK_MANIFEST: &str = "libretex-pack.toml";
const INSTALLED_FILE: &str = "installed.toml";
const USER_DIR: &str = "imported";

/// The list of downloadable packs and kits.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PackIndex {
    pub format: u32,
    /// Digest of the built-in bundle the packs were built against.
    #[serde(default)]
    pub base_digest: String,
    pub packs: Vec<PackInfo>,
    #[serde(default)]
    pub kits: Vec<Kit>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PackInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    /// Size of the zip in bytes.
    pub size: u64,
    /// Hex SHA-256 of the zip.
    pub sha256: String,
    /// Download location, absolute or relative to the index.
    pub url: String,
    #[serde(default)]
    pub depends: Vec<String>,
    /// Every file the pack provides, to find the pack a document needs.
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kit {
    pub id: String,
    pub name: String,
    pub description: String,
    pub packs: Vec<String>,
}

/// The manifest inside a pack zip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PackManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub version: String,
    #[serde(default)]
    pub depends: Vec<String>,
}

impl PackIndex {
    pub fn parse(json: &str) -> Result<PackIndex, String> {
        let index: PackIndex =
            serde_json::from_str(json).map_err(|e| format!("invalid pack index: {e}"))?;
        if index.format != INDEX_FORMAT {
            return Err(format!(
                "the pack list uses format {}, this version of LibreTeX reads format \
                 {INDEX_FORMAT}; please update LibreTeX",
                index.format
            ));
        }
        Ok(index)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("index serializes")
    }

    pub fn pack(&self, id: &str) -> Option<&PackInfo> {
        self.packs.iter().find(|p| p.id == id)
    }

    pub fn kit(&self, id: &str) -> Option<&Kit> {
        self.kits.iter().find(|k| k.id == id)
    }

    /// The packs `ids` need, dependencies first, each once.
    pub fn resolve<'a>(&'a self, ids: &[&str]) -> Result<Vec<&'a PackInfo>, String> {
        fn visit<'a>(
            index: &'a PackIndex,
            id: &str,
            stack: &mut Vec<String>,
            out: &mut Vec<&'a PackInfo>,
        ) -> Result<(), String> {
            if out.iter().any(|p| p.id == id) {
                return Ok(());
            }
            if stack.iter().any(|s| s == id) {
                return Err(format!(
                    "packs depend on each other in a cycle: {}",
                    stack.join(" → ")
                ));
            }
            let pack = index
                .pack(id)
                .ok_or_else(|| format!("unknown pack `{id}`"))?;
            stack.push(id.to_string());
            for dep in &pack.depends {
                visit(index, dep, stack, out)?;
            }
            stack.pop();
            out.push(pack);
            Ok(())
        }
        let mut out = Vec::new();
        for id in ids {
            visit(self, id, &mut Vec::new(), &mut out)?;
        }
        Ok(out)
    }

    /// The packs a kit installs, dependencies included.
    pub fn resolve_kit(&self, kit: &Kit) -> Result<Vec<&PackInfo>, String> {
        let ids: Vec<&str> = kit.packs.iter().map(String::as_str).collect();
        self.resolve(&ids)
    }

    /// The pack that provides `file` (a name as TeX asks for it; a name
    /// without extension is also tried as `.sty`, `.tex`, `.cls`, font).
    pub fn provider_of(&self, file: &str) -> Option<&PackInfo> {
        let candidates = file_candidates(file);
        self.packs
            .iter()
            .find(|p| p.files.iter().any(|f| candidates.iter().any(|c| c == f)))
    }

    /// Absolute download URL (or path) of `pack`, given where the index
    /// was loaded from.
    pub fn pack_url(&self, index_url: &str, pack: &PackInfo) -> String {
        let url = pack.url.trim();
        if url.contains("://") || Path::new(url).is_absolute() {
            return url.to_string();
        }
        match index_url.rfind(['/', '\\']) {
            Some(i) => format!("{}{}", &index_url[..=i], url),
            None => url.to_string(),
        }
    }
}

fn file_candidates(file: &str) -> Vec<String> {
    let file = file.trim();
    let mut c = vec![file.to_string()];
    let has_ext = Path::new(file).extension().is_some_and(|e| {
        let e = e.to_string_lossy();
        e.chars().all(|ch| ch.is_ascii_alphanumeric()) && e.len() <= 4
    });
    if !has_ext {
        for ext in ["sty", "tex", "cls", "otf", "ttf", "pfb", "tfm"] {
            c.push(format!("{file}.{ext}"));
        }
    }
    c
}

/// A pack installed in the store.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InstalledPack {
    pub id: String,
    pub name: String,
    pub version: String,
    pub sha256: String,
    pub size: u64,
    /// File name inside the store folder.
    pub file: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct InstalledList {
    #[serde(default)]
    packs: Vec<InstalledPack>,
}

/// Installed packs and imported files on disk.
#[derive(Clone, Debug)]
pub struct PackStore {
    root: PathBuf,
    pub installed: Vec<InstalledPack>,
}

impl PackStore {
    /// Opens (without creating) the store at `root`.
    pub fn open(root: &Path) -> PackStore {
        let installed = fs::read_to_string(root.join(INSTALLED_FILE))
            .ok()
            .and_then(|s| toml::from_str::<InstalledList>(&s).ok())
            .map(|l| l.packs)
            .unwrap_or_default()
            .into_iter()
            // Forget entries whose file was deleted by hand.
            .filter(|p| root.join(&p.file).is_file())
            .collect();
        PackStore {
            root: root.to_path_buf(),
            installed,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn user_dir(&self) -> PathBuf {
        self.root.join(USER_DIR)
    }

    pub fn is_installed(&self, id: &str) -> bool {
        self.installed.iter().any(|p| p.id == id)
    }

    pub fn get(&self, id: &str) -> Option<&InstalledPack> {
        self.installed.iter().find(|p| p.id == id)
    }

    /// Installed but different from what the index offers.
    pub fn has_update(&self, info: &PackInfo) -> bool {
        self.get(&info.id)
            .is_some_and(|p| !p.sha256.eq_ignore_ascii_case(&info.sha256))
    }

    /// Where a new download of `info` should be written.
    pub fn file_name_for(info: &PackInfo) -> String {
        let safe = |s: &str| -> String {
            s.chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect()
        };
        format!("{}-{}.zip", safe(&info.id), safe(&info.version))
    }

    pub fn path_of(&self, pack: &InstalledPack) -> PathBuf {
        self.root.join(&pack.file)
    }

    /// The folders and zips the engine should read, highest priority first:
    /// imported files, then packs (most recently installed first).
    pub fn layers(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if self.user_files().next().is_some() {
            out.push(self.user_dir());
        }
        for p in self.installed.iter().rev() {
            out.push(self.path_of(p));
        }
        out
    }

    /// Records a pack whose zip is already at `self.root/<pack.file>`.
    /// Replaces (and deletes the file of) an older version of the same pack.
    pub fn record_install(&mut self, pack: InstalledPack) -> io::Result<()> {
        if let Some(old) = self.installed.iter().position(|p| p.id == pack.id) {
            let old = self.installed.remove(old);
            if old.file != pack.file {
                let _ = fs::remove_file(self.root.join(&old.file));
            }
        }
        self.installed.push(pack);
        self.save()
    }

    pub fn remove(&mut self, id: &str) -> io::Result<()> {
        if let Some(i) = self.installed.iter().position(|p| p.id == id) {
            let p = self.installed.remove(i);
            match fs::remove_file(self.root.join(&p.file)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => {
                    self.installed.insert(i, p);
                    return Err(e);
                }
            }
        }
        self.save()
    }

    fn save(&self) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        let text = toml::to_string_pretty(&InstalledList {
            packs: self.installed.clone(),
        })
        .map_err(io::Error::other)?;
        let tmp = self.root.join(format!("{INSTALLED_FILE}.tmp"));
        fs::write(&tmp, text)?;
        fs::rename(&tmp, self.root.join(INSTALLED_FILE))
    }

    /// Imported files (name, size), sorted by name.
    pub fn user_files(&self) -> impl Iterator<Item = (String, u64)> {
        let mut v: Vec<(String, u64)> = fs::read_dir(self.user_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                m.is_file()
                    .then(|| (e.file_name().to_string_lossy().into_owned(), m.len()))
            })
            .collect();
        v.sort();
        v.into_iter()
    }

    pub fn remove_user_file(&self, name: &str) -> io::Result<()> {
        if name.contains(['/', '\\']) || name.starts_with('.') {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "bad file name"));
        }
        fs::remove_file(self.user_dir().join(name))
    }

    /// Imports TeX files: single files, folders (searched recursively) and
    /// zips (for example a CTAN `.tds.zip`). Files are flattened into one
    /// folder, as TeX finds them by name. Returns the imported names.
    ///
    /// A zip that is a LibreTeX pack is not handled here; see
    /// [`read_pack_manifest`].
    pub fn import(&self, sources: &[PathBuf]) -> io::Result<ImportReport> {
        let dir = self.user_dir();
        fs::create_dir_all(&dir)?;
        let mut report = ImportReport::default();
        for src in sources {
            if src.is_dir() {
                import_dir(src, &dir, &mut report, 0)?;
            } else if has_ext(src, "zip") {
                import_zip(src, &dir, &mut report)?;
            } else {
                let name = file_name(src);
                if is_importable(&name) {
                    copy_into(&dir, &name, &mut fs::File::open(src)?, &mut report)?;
                } else {
                    report.skipped.push(name);
                }
            }
        }
        report.imported.sort();
        report.imported.dedup();
        Ok(report)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportReport {
    pub imported: Vec<String>,
    /// Files that are not TeX files (documentation, sources, ...).
    pub skipped: Vec<String>,
}

/// File types TeX may load from the shared folder.
pub fn is_importable(name: &str) -> bool {
    const EXTS: &[&str] = &[
        "sty", "cls", "clo", "tex", "def", "cfg", "fd", "ldf", "bst", "bbx", "cbx", "lbx", "dbx",
        "ist", "lua", "otf", "ttf", "pfb", "tfm", "vf", "enc", "map", "afm", "png", "jpg", "jpeg",
        "pdf", "eps", "bib",
    ];
    let lower = name.to_ascii_lowercase();
    !lower.starts_with('.')
        && Path::new(&lower)
            .extension()
            .is_some_and(|e| EXTS.contains(&e.to_string_lossy().as_ref()))
}

fn has_ext(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn copy_into(
    dir: &Path,
    name: &str,
    src: &mut dyn Read,
    report: &mut ImportReport,
) -> io::Result<()> {
    if name.is_empty() || name.contains(['/', '\\', ':']) {
        report.skipped.push(name.to_string());
        return Ok(());
    }
    let tmp = dir.join(format!(".{name}.part"));
    {
        let mut out = fs::File::create(&tmp)?;
        io::copy(src, &mut out)?;
    }
    fs::rename(&tmp, dir.join(name))?;
    report.imported.push(name.to_string());
    Ok(())
}

fn import_dir(src: &Path, dir: &Path, report: &mut ImportReport, depth: usize) -> io::Result<()> {
    if depth > 12 {
        return Ok(());
    }
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let name = file_name(&path);
        if name.starts_with('.') {
            continue;
        }
        if entry.file_type()?.is_dir() {
            // Documentation and sources are not needed to compile.
            if !matches!(name.as_str(), "doc" | "source") {
                import_dir(&path, dir, report, depth + 1)?;
            }
        } else if is_importable(&name) && !in_doc_dir(&path) {
            copy_into(dir, &name, &mut fs::File::open(&path)?, report)?;
        } else {
            report.skipped.push(name);
        }
    }
    Ok(())
}

fn in_doc_dir(p: &Path) -> bool {
    p.components()
        .any(|c| matches!(c.as_os_str().to_str(), Some("doc" | "source")))
}

fn import_zip(src: &Path, dir: &Path, report: &mut ImportReport) -> io::Result<()> {
    let mut zip = zip::ZipArchive::new(fs::File::open(src)?).map_err(io::Error::other)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(io::Error::other)?;
        if entry.is_dir() {
            continue;
        }
        let full = entry.name().replace('\\', "/");
        let name = full.rsplit('/').next().unwrap_or_default().to_string();
        let in_docs = full
            .split('/')
            .any(|part| matches!(part, "doc" | "source" | "__MACOSX"));
        if is_importable(&name) && !in_docs {
            copy_into(dir, &name, &mut entry, report)?;
        } else if !name.is_empty() {
            report.skipped.push(name);
        }
    }
    Ok(())
}

/// If `path` is a LibreTeX pack zip, its manifest.
pub fn read_pack_manifest(path: &Path) -> Option<PackManifest> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path).ok()?).ok()?;
    let mut entry = zip.by_name(PACK_MANIFEST).ok()?;
    let mut text = String::new();
    entry.read_to_string(&mut text).ok()?;
    toml::from_str(&text).ok()
}

/// Hex SHA-256 of a file.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut f = fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Files a failed compile could not find, from its log. Used to offer the
/// pack that provides them.
pub fn missing_files(log: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: &str| {
        let s = s.trim().trim_matches(['"', '\'', '`', '.']);
        if !s.is_empty()
            && !s.contains(char::is_whitespace)
            // LaTeX's help text mentions `#1.#2'; skip macro parameters.
            && !s.contains(['#', '\\'])
            && !out.iter().any(|o| o == s)
        {
            out.push(s.to_string());
        }
    };
    // TeX wraps log lines at 79 columns; join them back.
    for line in crate::log::unwrap_lines(log) {
        let line = line.as_str();
        // LaTeX: ! LaTeX Error: File `foo.sty' not found.
        if let Some(name) = between(line, "File `", "' not found") {
            push(name);
        }
        // Plain TeX: ! I can't find file `foo'.
        if let Some(name) = between(line, "I can't find file `", "'") {
            push(name);
        }
        // xdvipdfmx: >> This font is mapped to a physical font "cmmi7.pfb".
        if let Some(name) = between(line, "mapped to a physical font \"", "\"") {
            push(name);
        }
        // XeTeX: Font \TU/lmr/m/n/10=[lmroman10-regular]:mapping=... not loadable
        if line.contains("not loadable")
            && let Some(name) = between(line, "=[", "]")
        {
            push(name);
        }
        // BibTeX: I couldn't open style file foo.bst
        if let Some(rest) = line.split("I couldn't open style file ").nth(1) {
            push(rest.split_whitespace().next().unwrap_or(""));
        }
        // babel: ... or the language definition file foo.ldf was not found
        if let Some(name) = between(line, "language definition file ", " was not found") {
            push(name);
        }
        // polyglossia: The language foo is not known / not defined
        if line.contains("polyglossia")
            && let Some(name) = between(line, "language ", " is not")
        {
            push(&format!("gloss-{name}.ldf"));
        }
        // TikZ: I did not find the tikz library 'foo'.
        if let Some(name) = between(line, "did not find the tikz library '", "'") {
            push(&format!("tikzlibrary{name}.code.tex"));
        }
        if let Some(name) = between(line, "did not find the pgfplots library '", "'") {
            push(&format!("pgfplotslibrary{name}.code.tex"));
        }
    }
    out
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let j = s[i..].find(end)?;
    Some(&s[i..i + j])
}

/// Packs whose files a failed compile asked for, most needed first, plus
/// the files no pack provides.
pub fn suggest_packs<'a>(
    index: &'a PackIndex,
    missing: &[String],
) -> (Vec<&'a PackInfo>, Vec<String>) {
    let mut packs: Vec<&PackInfo> = Vec::new();
    let mut unknown = Vec::new();
    let mut seen = HashSet::new();
    for f in missing {
        match index.provider_of(f) {
            Some(p) => {
                if seen.insert(p.id.clone()) {
                    packs.push(p);
                }
            }
            None => unknown.push(f.clone()),
        }
    }
    (packs, unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> PackIndex {
        let pack = |id: &str, deps: &[&str], files: &[&str]| PackInfo {
            id: id.into(),
            name: id.into(),
            version: "1".into(),
            url: format!("{id}.zip"),
            sha256: "ab".into(),
            depends: deps.iter().map(|s| s.to_string()).collect(),
            files: files.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        PackIndex {
            format: INDEX_FORMAT,
            base_digest: String::new(),
            packs: vec![
                pack("fonts", &[], &["lmroman10-regular.otf", "lmodern.sty"]),
                pack("graphics", &[], &["tikz.sty", "tikzlibrarycalc.code.tex"]),
                pack("slides", &["graphics", "fonts"], &["beamer.cls"]),
            ],
            kits: vec![Kit {
                id: "student".into(),
                name: "Student".into(),
                description: String::new(),
                packs: vec!["slides".into(), "graphics".into()],
            }],
        }
    }

    #[test]
    fn resolves_dependencies_in_order() {
        let i = index();
        let ids: Vec<_> = i
            .resolve(&["slides"])
            .unwrap()
            .iter()
            .map(|p| p.id.as_str())
            .collect();
        assert_eq!(ids, ["graphics", "fonts", "slides"]);
        let kit = i.kit("student").unwrap();
        let ids: Vec<_> = i
            .resolve_kit(kit)
            .unwrap()
            .iter()
            .map(|p| p.id.as_str())
            .collect();
        assert_eq!(ids, ["graphics", "fonts", "slides"]);
        assert!(i.resolve(&["nope"]).is_err());
    }

    #[test]
    fn detects_cycles() {
        let mut i = index();
        i.packs[1].depends = vec!["slides".into()];
        assert!(i.resolve(&["slides"]).unwrap_err().contains("cycle"));
    }

    #[test]
    fn parses_and_checks_format() {
        let i = index();
        assert_eq!(PackIndex::parse(&i.to_json()).unwrap(), i);
        let mut future = i.clone();
        future.format = 99;
        assert!(
            PackIndex::parse(&future.to_json())
                .unwrap_err()
                .contains("update")
        );
    }

    #[test]
    fn finds_providers_and_urls() {
        let i = index();
        assert_eq!(i.provider_of("tikz.sty").unwrap().id, "graphics");
        assert_eq!(i.provider_of("lmroman10-regular").unwrap().id, "fonts");
        assert!(i.provider_of("nothing.sty").is_none());
        let p = i.pack("fonts").unwrap();
        assert_eq!(
            i.pack_url("https://x.org/a/index.json", p),
            "https://x.org/a/fonts.zip"
        );
        assert_eq!(
            i.pack_url("D:\\mirror\\index.json", p),
            "D:\\mirror\\fonts.zip"
        );
    }

    #[test]
    fn finds_missing_files_in_logs() {
        let log = "\
! LaTeX Error: File `tikz.sty' not found.
LaTeX Error: File `#1.#2' not found.
! I can't find file `chapter1'.
>> This font is mapped to a physical font \"cmmi7.pfb\".
! Font \\TU/lmr/m/n/10=[lmroman10-regular]:mapping=tex-text; at 10pt not loadable: metric data not found or bad.
I couldn't open style file ieeetr.bst
! Package babel Error: Unknown option 'ngerman'. Either you misspelled it
(babel) or the language definition file ngerman.ldf was not found.
! Package tikz Error: I did not find the tikz library 'calc'.
";
        assert_eq!(
            missing_files(log),
            [
                "tikz.sty",
                "chapter1",
                "cmmi7.pfb",
                "lmroman10-regular",
                "ieeetr.bst",
                "ngerman.ldf",
                "tikzlibrarycalc.code.tex"
            ]
        );
        let idx = index();
        let (packs, unknown) = suggest_packs(&idx, &missing_files(log));
        let ids: Vec<_> = packs.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["graphics", "fonts"]);
        assert!(unknown.contains(&"cmmi7.pfb".to_string()));
    }

    #[test]
    fn store_install_import_remove() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("packs");
        let mut store = PackStore::open(&root);
        assert!(store.layers().is_empty());

        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("fonts-1.zip"), b"zip").unwrap();
        store
            .record_install(InstalledPack {
                id: "fonts".into(),
                version: "1".into(),
                file: "fonts-1.zip".into(),
                ..Default::default()
            })
            .unwrap();
        // Updating replaces the old file.
        fs::write(root.join("fonts-2.zip"), b"zip2").unwrap();
        store
            .record_install(InstalledPack {
                id: "fonts".into(),
                version: "2".into(),
                file: "fonts-2.zip".into(),
                ..Default::default()
            })
            .unwrap();
        assert!(!root.join("fonts-1.zip").exists());
        let reopened = PackStore::open(&root);
        assert_eq!(reopened.installed.len(), 1);
        assert_eq!(reopened.installed[0].version, "2");

        // Import a CTAN-style folder: docs and sources are skipped.
        let src = dir.path().join("mypkg");
        fs::create_dir_all(src.join("doc")).unwrap();
        fs::write(src.join("mypkg.sty"), "\\ProvidesPackage{mypkg}").unwrap();
        fs::write(src.join("README.md"), "hi").unwrap();
        fs::write(src.join("doc/mypkg.pdf"), "pdf").unwrap();
        let report = store.import(&[src]).unwrap();
        assert_eq!(report.imported, ["mypkg.sty"]);
        assert_eq!(
            store.user_files().map(|f| f.0).collect::<Vec<_>>(),
            ["mypkg.sty"]
        );
        assert_eq!(store.layers()[0], store.user_dir());
        assert_eq!(store.layers()[1], root.join("fonts-2.zip"));
        store.remove_user_file("mypkg.sty").unwrap();
        assert!(store.remove_user_file("../installed.toml").is_err());

        store.remove("fonts").unwrap();
        assert!(!root.join("fonts-2.zip").exists());
        assert!(store.layers().is_empty());
    }
}
