//! Package packs in the app: the Packages window, downloads, imports and
//! the "install the missing pack" offer after a failed compile.
//!
//! Nothing is downloaded unless the user clicks a button. The pack list is
//! cached, so the window and the missing-package offers work offline once
//! it has been fetched.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use egui::RichText;
use libretex_core::packs::{
    ImportReport, InstalledPack, PackIndex, PackInfo, PackStore, read_pack_manifest, sha256_file,
};
use libretex_core::settings::Settings;

const INDEX_CACHE: &str = "packs-index.json";
/// Fetch the list again when the window opens and the copy is older.
const INDEX_MAX_AGE: Duration = Duration::from_secs(24 * 3600);

enum Event {
    Index(Result<(PackIndex, String), String>),
    Installed(InstalledPack),
    Done(Result<String, String>),
}

/// A download in progress.
struct Job {
    progress: Arc<Progress>,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    label: Mutex<String>,
}

pub struct PackManager {
    pub store: PackStore,
    pub index: Option<PackIndex>,
    index_error: Option<String>,
    fetching_index: bool,
    job: Option<Job>,
    /// Last outcome, shown in the window.
    message: Option<(String, bool)>,
    pub open: bool,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    ctx: egui::Context,
    /// Set when packs or imported files changed: the app recompiles.
    pub changed: bool,
}

/// What the app should do after the user interacted with pack UI.
#[derive(Default)]
pub struct Outcome {
    pub import_files: bool,
    pub import_folder: bool,
}

fn store_root() -> PathBuf {
    Settings::data_dir()
        .unwrap_or_else(|| std::env::temp_dir().join("LibreTeX"))
        .join("packs")
}

fn index_cache_path() -> PathBuf {
    Settings::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(INDEX_CACHE)
}

pub fn human_size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 10.0 {
        format!("{mb:.0} MB")
    } else if mb >= 0.1 {
        format!("{mb:.1} MB")
    } else {
        format!("{} KB", (bytes / 1024).max(1))
    }
}

impl PackManager {
    pub fn new(ctx: &egui::Context) -> PackManager {
        let (tx, rx) = channel();
        // The cached list, if any: no network at start-up.
        let index = fs::read_to_string(index_cache_path())
            .ok()
            .and_then(|t| PackIndex::parse(&t).ok());
        PackManager {
            store: PackStore::open(&store_root()),
            index,
            index_error: None,
            fetching_index: false,
            job: None,
            message: None,
            open: false,
            tx,
            rx,
            ctx: ctx.clone(),
            changed: false,
        }
    }

    pub fn layers(&self) -> Vec<PathBuf> {
        self.store.layers()
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Opens the window, fetching the pack list if it is missing or old.
    pub fn show_window(&mut self, index_url: &str) {
        self.open = true;
        let stale = fs::metadata(index_cache_path())
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_none_or(|age| age > INDEX_MAX_AGE);
        if self.index.is_none() || stale {
            self.refresh_index(index_url);
        }
    }

    pub fn refresh_index(&mut self, index_url: &str) {
        if self.fetching_index {
            return;
        }
        self.fetching_index = true;
        self.index_error = None;
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let url = index_url.to_string();
        std::thread::spawn(move || {
            let result = fetch_bytes(&url, 8 << 20).and_then(|bytes| {
                let text =
                    String::from_utf8(bytes).map_err(|_| "pack list is not text".to_string())?;
                let index = PackIndex::parse(&text)?;
                Ok((index, text))
            });
            let _ = tx.send(Event::Index(result));
            ctx.request_repaint();
        });
    }

    /// Handles finished background work. Call every frame.
    pub fn poll(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::Index(Ok((index, text))) => {
                    self.fetching_index = false;
                    let path = index_cache_path();
                    if let Some(dir) = path.parent() {
                        let _ = fs::create_dir_all(dir);
                    }
                    let _ = fs::write(path, text);
                    self.index = Some(index);
                }
                Event::Index(Err(e)) => {
                    self.fetching_index = false;
                    self.index_error = Some(e);
                }
                Event::Installed(pack) => {
                    if let Err(e) = self.store.record_install(pack) {
                        self.message = Some((format!("Could not record the pack: {e}"), true));
                    }
                    self.changed = true;
                }
                Event::Done(r) => {
                    self.job = None;
                    self.message = Some(match r {
                        Ok(m) => (m, false),
                        Err(m) => (m, true),
                    });
                }
            }
        }
        if let Some(job) = &self.job {
            // Keep the progress bar moving.
            let _ = job;
            self.ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Packs (with dependencies) that `ids` still need downloaded.
    fn to_download<'a>(
        &self,
        index: &'a PackIndex,
        ids: &[&str],
    ) -> Result<Vec<&'a PackInfo>, String> {
        Ok(index
            .resolve(ids)?
            .into_iter()
            .filter(|p| !self.store.is_installed(&p.id) || self.store.has_update(p))
            .collect())
    }

    /// Downloads and installs `ids` and their dependencies.
    pub fn install(&mut self, ids: &[&str], index_url: &str) {
        if self.job.is_some() {
            return;
        }
        let Some(index) = &self.index else { return };
        let packs: Vec<(PackInfo, String)> = match self.to_download(index, ids) {
            Ok(v) => v
                .into_iter()
                .map(|p| (p.clone(), index.pack_url(index_url, p)))
                .collect(),
            Err(e) => {
                self.message = Some((e, true));
                return;
            }
        };
        if packs.is_empty() {
            self.message = Some(("Already installed.".into(), false));
            return;
        }
        let progress = Arc::new(Progress::default());
        let cancel = Arc::new(AtomicBool::new(false));
        progress
            .total
            .store(packs.iter().map(|(p, _)| p.size).sum(), Ordering::Relaxed);
        self.job = Some(Job {
            progress: progress.clone(),
            cancel: cancel.clone(),
        });
        self.message = None;
        let root = self.store.root().to_path_buf();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let n = packs.len();
            let mut result = Ok(if n == 1 {
                format!("Installed {}.", packs[0].0.name)
            } else {
                format!("Installed {n} packs.")
            });
            for (pack, url) in packs {
                *progress.label.lock().unwrap() = pack.name.clone();
                match download_pack(&pack, &url, &root, &progress, &cancel) {
                    Ok(installed) => {
                        let _ = tx.send(Event::Installed(installed));
                    }
                    Err(e) => {
                        result = Err(format!("{}: {e}", pack.name));
                        break;
                    }
                }
                ctx.request_repaint();
            }
            let _ = tx.send(Event::Done(result));
            ctx.request_repaint();
        });
    }

    pub fn remove(&mut self, id: &str) {
        match self.store.remove(id) {
            Ok(()) => self.changed = true,
            Err(e) => self.message = Some((format!("Could not remove: {e}"), true)),
        }
    }

    /// Imports files, folders or zips. LibreTeX pack zips are installed as
    /// packs (for computers without internet: copy the zip over).
    pub fn import(&mut self, paths: &[PathBuf]) {
        let mut plain = Vec::new();
        let mut packs = Vec::new();
        for p in paths {
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))
                && let Some(m) = read_pack_manifest(p)
            {
                match install_local_pack(p, &m, self.store.root()) {
                    Ok(installed) => {
                        packs.push(m.name.clone());
                        if let Err(e) = self.store.record_install(installed) {
                            self.message = Some((format!("Could not record the pack: {e}"), true));
                        }
                    }
                    Err(e) => {
                        self.message = Some((format!("{}: {e}", p.display()), true));
                        return;
                    }
                }
            } else {
                plain.push(p.clone());
            }
        }
        let report = if plain.is_empty() {
            Ok(ImportReport::default())
        } else {
            self.store.import(&plain)
        };
        match report {
            Ok(r) => {
                let mut parts = Vec::new();
                if !packs.is_empty() {
                    parts.push(format!("installed {}", packs.join(", ")));
                }
                if !r.imported.is_empty() {
                    parts.push(format!("imported {} file(s)", r.imported.len()));
                }
                if parts.is_empty() {
                    self.message = Some((
                        "Nothing to import: no TeX files (.sty, .cls, .bst, fonts, ...) found."
                            .into(),
                        true,
                    ));
                } else {
                    let mut m = parts.join(", ");
                    if let Some(first) = m.get_mut(0..1) {
                        first.make_ascii_uppercase();
                    }
                    if !r.skipped.is_empty() {
                        m.push_str(&format!(" ({} other files skipped)", r.skipped.len()));
                    }
                    self.message = Some((format!("{m}."), false));
                    self.changed = true;
                }
            }
            Err(e) => self.message = Some((format!("Import failed: {e}"), true)),
        }
        self.open = true;
    }

    pub fn status_line(&self) -> Option<String> {
        let job = self.job.as_ref()?;
        let done = job.progress.done.load(Ordering::Relaxed);
        let total = job.progress.total.load(Ordering::Relaxed).max(1);
        Some(format!(
            "Downloading {} … {}%",
            job.progress.label.lock().unwrap(),
            done * 100 / total
        ))
    }

    fn progress_ui(&mut self, ui: &mut egui::Ui) {
        if let Some(job) = &self.job {
            let done = job.progress.done.load(Ordering::Relaxed);
            let total = job.progress.total.load(Ordering::Relaxed).max(1);
            let label = job.progress.label.lock().unwrap().clone();
            ui.horizontal(|ui| {
                ui.add(
                    egui::ProgressBar::new(done as f32 / total as f32)
                        .desired_width(ui.available_width() - 80.0)
                        .text(format!(
                            "{label}: {} of {}",
                            human_size(done),
                            human_size(total)
                        )),
                );
                if ui.button("Cancel").clicked() {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            });
        }
        if let Some((m, err)) = &self.message {
            if *err {
                ui.colored_label(ui.visuals().error_fg_color, m);
            } else {
                ui.colored_label(egui::Color32::from_rgb(80, 170, 90), format!("✔ {m}"));
            }
        }
    }

    /// The Packages window.
    pub fn window(&mut self, ctx: &egui::Context, index_url: &str) -> Outcome {
        let mut outcome = Outcome::default();
        if !self.open {
            return outcome;
        }
        let mut open = true;
        egui::Window::new("Packages")
            .open(&mut open)
            .default_size([620.0, 600.0])
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(
                    "LibreTeX comes with the essentials. Add more LaTeX packages with one \
                     click: they are downloaded once and then work offline.",
                );
                ui.add_space(4.0);
                self.progress_ui(ui);
                ui.separator();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.index_ui(ui, index_url);
                        ui.add_space(10.0);
                        self.imported_ui(ui, &mut outcome);
                        ui.add_space(10.0);
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.weak(format!("Stored in {}", self.store.root().display()));
                            if ui.small_button("Open folder").clicked() {
                                let _ = fs::create_dir_all(self.store.root());
                                crate::tree::open_external(self.store.root());
                            }
                        });
                    });
            });
        self.open = open;
        outcome
    }

    fn index_ui(&mut self, ui: &mut egui::Ui, index_url: &str) {
        ui.horizontal(|ui| {
            ui.heading("Kits");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.fetching_index {
                    ui.spinner();
                    ui.weak("Checking for packs…");
                } else if ui.small_button("Check for updates").clicked() {
                    self.refresh_index(index_url);
                }
            });
        });
        if let Some(e) = &self.index_error {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("Could not load the pack list: {e}"),
            );
        }
        let Some(index) = self.index.clone() else {
            if !self.fetching_index {
                ui.weak("The pack list has not been downloaded yet.");
                if ui.button("Load pack list").clicked() {
                    self.refresh_index(index_url);
                }
            }
            return;
        };
        let busy = self.busy();
        let mut install: Option<Vec<String>> = None;
        let mut remove: Option<String> = None;

        for kit in &index.kits {
            let ids: Vec<&str> = kit.packs.iter().map(String::as_str).collect();
            let todo = self.to_download(&index, &ids).unwrap_or_default();
            let size: u64 = todo.iter().map(|p| p.size).sum();
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let text_w = (ui.available_width() - 150.0).max(120.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(text_w);
                        ui.strong(&kit.name);
                        ui.add(egui::Label::new(RichText::new(&kit.description).weak()).wrap());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if todo.is_empty() {
                            ui.colored_label(egui::Color32::from_rgb(80, 170, 90), "✔ Installed");
                        } else if ui
                            .add_enabled(
                                !busy,
                                egui::Button::new(format!("Install ({})", human_size(size))),
                            )
                            .clicked()
                        {
                            install = Some(kit.packs.clone());
                        }
                    });
                });
            });
        }

        ui.add_space(10.0);
        ui.heading("Packs");
        for pack in &index.packs {
            let installed = self.store.is_installed(&pack.id);
            let update = self.store.has_update(pack);
            let needed_by: Vec<&str> = index
                .packs
                .iter()
                .filter(|p| p.depends.contains(&pack.id) && self.store.is_installed(&p.id))
                .map(|p| p.name.as_str())
                .collect();
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let text_w = (ui.available_width() - 150.0).max(120.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(text_w);
                        ui.horizontal(|ui| {
                            ui.strong(&pack.name);
                            ui.weak(human_size(pack.size));
                        });
                        ui.add(egui::Label::new(RichText::new(&pack.description).weak()).wrap());
                        if !pack.depends.is_empty() {
                            let names: Vec<&str> = pack
                                .depends
                                .iter()
                                .filter_map(|d| index.pack(d).map(|p| p.name.as_str()))
                                .collect();
                            ui.weak(format!("Also installs: {}", names.join(", ")));
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if installed {
                            let r = ui.add_enabled(
                                !busy && needed_by.is_empty(),
                                egui::Button::new("Remove"),
                            );
                            let r = if needed_by.is_empty() {
                                r
                            } else {
                                r.on_disabled_hover_text(format!(
                                    "Needed by {}",
                                    needed_by.join(", ")
                                ))
                            };
                            if r.clicked() {
                                remove = Some(pack.id.clone());
                            }
                            if update {
                                if ui.add_enabled(!busy, egui::Button::new("Update")).clicked() {
                                    install = Some(vec![pack.id.clone()]);
                                }
                            } else {
                                ui.colored_label(egui::Color32::from_rgb(80, 170, 90), "✔");
                            }
                        } else if ui
                            .add_enabled(!busy, egui::Button::new("Install"))
                            .clicked()
                        {
                            install = Some(vec![pack.id.clone()]);
                        }
                    });
                });
            });
        }

        // Packs installed from a file that the index does not list.
        let others: Vec<InstalledPack> = self
            .store
            .installed
            .iter()
            .filter(|p| index.pack(&p.id).is_none())
            .cloned()
            .collect();
        for p in others {
            ui.horizontal(|ui| {
                ui.strong(&p.name);
                ui.weak(format!("{} · installed from a file", human_size(p.size)));
                if ui.add_enabled(!busy, egui::Button::new("Remove")).clicked() {
                    remove = Some(p.id.clone());
                }
            });
        }

        if let Some(ids) = install {
            let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
            self.install(&ids, index_url);
        }
        if let Some(id) = remove {
            self.remove(&id);
        }
    }

    fn imported_ui(&mut self, ui: &mut egui::Ui, outcome: &mut Outcome) {
        ui.heading("Your own packages");
        ui.weak(
            "Import .sty, .cls, .bst or font files, a package folder or a CTAN .zip, and every \
             project can use them. (For a single project, simply put the files next to its \
             .tex file.)",
        );
        ui.horizontal(|ui| {
            if ui.button("Import files or .zip…").clicked() {
                outcome.import_files = true;
            }
            if ui.button("Import folder…").clicked() {
                outcome.import_folder = true;
            }
        });
        let files: Vec<(String, u64)> = self.store.user_files().collect();
        let mut remove = None;
        for (name, size) in &files {
            ui.horizontal(|ui| {
                ui.monospace(name);
                ui.weak(human_size(*size));
                if ui.small_button("×").on_hover_text("Remove").clicked() {
                    remove = Some(name.clone());
                }
            });
        }
        if let Some(name) = remove {
            match self.store.remove_user_file(&name) {
                Ok(()) => self.changed = true,
                Err(e) => self.message = Some((format!("Could not remove {name}: {e}"), true)),
            }
        }
    }

    /// Offers the packs a failed compile needs. Returns true if the user
    /// asked to import their own package instead.
    pub fn missing_ui(&mut self, ui: &mut egui::Ui, missing: &[String], index_url: &str) -> bool {
        let mut import = false;
        let Some(index) = self.index.clone() else {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Missing: {}", missing.join(", ")));
                if self.fetching_index {
                    ui.spinner();
                } else if ui.button("Find a pack for it").clicked() {
                    self.refresh_index(index_url);
                }
                if let Some(e) = &self.index_error {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
            });
            return false;
        };
        let (packs, unknown) = libretex_core::packs::suggest_packs(&index, missing);
        let busy = self.busy();
        for pack in packs {
            if self.store.is_installed(&pack.id) && !self.store.has_update(pack) {
                continue;
            }
            let needs: Vec<&str> = missing
                .iter()
                .filter(|m| index.provider_of(m).is_some_and(|p| p.id == pack.id))
                .map(String::as_str)
                .collect();
            let size: u64 = self
                .to_download(&index, &[&pack.id])
                .unwrap_or_default()
                .iter()
                .map(|p| p.size)
                .sum();
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} is in the", needs.join(", ")));
                ui.strong(&pack.name);
                ui.label("pack.");
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new(format!("Install ({})", human_size(size))),
                    )
                    .clicked()
                {
                    self.install(&[&pack.id], index_url);
                }
            });
        }
        if !unknown.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!(
                    "{} is not in any LibreTeX pack.",
                    unknown.join(", ")
                ));
                if ui.button("Import package…").clicked() {
                    import = true;
                }
            });
        }
        self.progress_ui(ui);
        import
    }
}

/// Reads a URL (`http(s)://`), a `file://` URL or a local path.
fn fetch_bytes(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut reader = open_url(url)?.0;
    reader
        .by_ref()
        .take(limit + 1)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    if out.len() as u64 > limit {
        return Err("response is too large".into());
    }
    Ok(out)
}

/// A reader for `url` and its length if known.
fn open_url(url: &str) -> Result<(Box<dyn Read + Send>, Option<u64>), String> {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        let agent = ureq::Agent::config_builder()
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_connect(Some(Duration::from_secs(20)))
            .user_agent(concat!("LibreTeX/", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        let resp = agent.get(url).call().map_err(|e| match e {
            ureq::Error::StatusCode(code) => format!("the server answered {code} for {url}"),
            other => format!("cannot download {url}: {other}"),
        })?;
        let len = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok());
        let reader = resp.into_body().into_reader();
        Ok((Box::new(reader), len))
    } else {
        let path = url.strip_prefix("file://").unwrap_or(url);
        let f = fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let len = f.metadata().ok().map(|m| m.len());
        Ok((Box::new(f), len))
    }
}

/// Downloads one pack into `root`, checking size and SHA-256.
fn download_pack(
    pack: &PackInfo,
    url: &str,
    root: &Path,
    progress: &Progress,
    cancel: &AtomicBool,
) -> Result<InstalledPack, String> {
    fs::create_dir_all(root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
    let file = PackStore::file_name_for(pack);
    let part = root.join(format!(".{file}.part"));
    let result = (|| {
        let (mut reader, _) = open_url(url)?;
        let mut out = fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 1 << 16];
        let mut written = 0u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".to_string());
            }
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("download interrupted: {e}"))?;
            if n == 0 {
                break;
            }
            written += n as u64;
            if written > pack.size.saturating_add(1 << 20) {
                return Err("the download is larger than expected".into());
            }
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            progress.done.fetch_add(n as u64, Ordering::Relaxed);
        }
        out.sync_all().map_err(|e| e.to_string())?;
        drop(out);
        let sha = sha256_file(&part).map_err(|e| e.to_string())?;
        if !sha.eq_ignore_ascii_case(&pack.sha256) {
            return Err("the download is damaged (checksum mismatch); please try again".into());
        }
        fs::rename(&part, root.join(&file)).map_err(|e| e.to_string())?;
        Ok(InstalledPack {
            id: pack.id.clone(),
            name: pack.name.clone(),
            version: pack.version.clone(),
            sha256: sha,
            size: written,
            file,
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// Copies a pack zip the user picked into the store.
fn install_local_pack(
    path: &Path,
    m: &libretex_core::packs::PackManifest,
    root: &Path,
) -> Result<InstalledPack, String> {
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let info = PackInfo {
        id: m.id.clone(),
        version: m.version.clone(),
        ..Default::default()
    };
    let file = PackStore::file_name_for(&info);
    let tmp = root.join(format!(".{file}.part"));
    fs::copy(path, &tmp).map_err(|e| e.to_string())?;
    fs::rename(&tmp, root.join(&file)).map_err(|e| e.to_string())?;
    let target = root.join(&file);
    Ok(InstalledPack {
        id: m.id.clone(),
        name: m.name.clone(),
        version: m.version.clone(),
        sha256: sha256_file(&target).map_err(|e| e.to_string())?,
        size: fs::metadata(&target).map(|m| m.len()).unwrap_or(0),
        file,
    })
}
