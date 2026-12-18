//! The LibreTeX window: menu bar, project tree, editor tabs, PDF preview,
//! diagnostics and status bar, plus the auto-compile loop.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Key, KeyboardShortcut, Modifiers, RichText};
use libretex_core::log::{Diagnostic, Severity, summarize};
use libretex_core::project::{self, FileKind, FileNode};
use libretex_core::settings::{Settings, Theme};
use libretex_core::structure::ProjectSymbols;
use libretex_tex::CompileRequest;

use crate::compiler::Compiler;
use crate::document::Document;
use crate::editor::{EditorSettings, FindState, editor_ui};
use crate::packs::PackManager;
use crate::preview::Preview;
use crate::tree::{self, ProjectWatcher, TreeAction, TreeView};

const SC_OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const SC_NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const SC_SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SC_SAVE_ALL: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
const SC_CLOSE_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::W);
const SC_FIND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
const SC_COMPILE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Enter);
const SC_COMPILE_F5: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F5);
const SC_ZOOM_IN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Plus);
const SC_ZOOM_IN2: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Equals);
const SC_ZOOM_OUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Minus);
const SC_NEXT_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::CTRL, Key::Tab);

struct Project {
    root: PathBuf,
    tree: FileNode,
    main_file: Option<PathBuf>,
}

enum Tab {
    Text(Box<Document>),
    Image(PathBuf),
}

impl Tab {
    fn path(&self) -> &Path {
        match self {
            Tab::Text(d) => &d.path,
            Tab::Image(p) => p,
        }
    }
    fn is_dirty(&self) -> bool {
        matches!(self, Tab::Text(d) if d.is_dirty())
    }
}

enum Dialog {
    NewFile {
        dir: PathBuf,
        name: String,
        error: Option<String>,
    },
    NewFolder {
        dir: PathBuf,
        name: String,
        error: Option<String>,
    },
    Rename {
        path: PathBuf,
        name: String,
        error: Option<String>,
    },
    ConfirmDelete {
        path: PathBuf,
    },
    UnsavedTab {
        index: usize,
    },
    UnsavedExit,
    Preferences,
    About,
}

struct CompileSummary {
    success: bool,
    elapsed: Duration,
    errors: usize,
    warnings: usize,
}

pub struct LibreTexApp {
    settings: Settings,
    project: Option<Project>,
    tabs: Vec<Tab>,
    active: Option<usize>,
    compiler: Compiler,
    preview: Preview,
    diagnostics: Vec<Diagnostic>,
    last_log: String,
    last_compile: Option<CompileSummary>,
    /// Main file of the compile in flight / last finished (for resolving
    /// relative diagnostic paths).
    compiled_main: Option<PathBuf>,
    /// An edit happened; compile once the user pauses typing.
    autocompile_due: Option<Instant>,
    /// Something changed while a compile was running; compile again after.
    recompile_after: bool,
    dialog: Option<Dialog>,
    find: FindState,
    watcher: Option<ProjectWatcher>,
    tree_dirty: bool,
    symbols: ProjectSymbols,
    symbols_stale: bool,
    status: Option<(String, bool, Instant)>,
    show_log: bool,
    exit_confirmed: bool,
    packs: PackManager,
    /// Files the last failed compile could not find.
    missing: Vec<String>,
}

impl LibreTexApp {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        crate::highlight::warm_up();
        let settings = Settings::load();
        let ctx = cc.egui_ctx.clone();
        let mut app = LibreTexApp {
            preview: Preview::new(&ctx, settings.pdf_zoom),
            compiler: Compiler::new(ctx.clone()),
            settings,
            project: None,
            tabs: Vec::new(),
            active: None,
            diagnostics: Vec::new(),
            last_log: String::new(),
            last_compile: None,
            compiled_main: None,
            autocompile_due: None,
            recompile_after: false,
            dialog: None,
            find: FindState::default(),
            watcher: None,
            tree_dirty: false,
            symbols: ProjectSymbols::default(),
            symbols_stale: true,
            status: None,
            show_log: false,
            exit_confirmed: false,
            packs: PackManager::new(&ctx),
            missing: Vec::new(),
        };
        app.apply_style(&ctx);
        // Canonical paths, so the file opened here matches the one the
        // project scan opens as the main document.
        let open = open.map(|p| strip_verbatim(&p.canonicalize().unwrap_or(p)));
        match open {
            Some(p) if p.is_dir() => app.open_project(&ctx, &p),
            Some(p) if p.is_file() => {
                if let Some(dir) = p.parent() {
                    app.open_project(&ctx, dir);
                    app.open_file(&p);
                }
            }
            _ => {}
        }
        app
    }

    fn apply_style(&self, ctx: &egui::Context) {
        ctx.set_theme(match self.settings.theme {
            Theme::System => egui::ThemePreference::System,
            Theme::Light => egui::ThemePreference::Light,
            Theme::Dark => egui::ThemePreference::Dark,
        });
        ctx.set_zoom_factor(self.settings.ui_scale);
    }

    fn notify(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status = Some((msg.into(), is_error, Instant::now()));
    }

    fn save_settings(&mut self) {
        self.settings.pdf_zoom = self.preview.zoom;
        if let Err(e) = self.settings.save() {
            self.notify(format!("Could not save settings: {e}"), true);
        }
    }

    // ----------------------------------------------------------------- project

    fn open_project(&mut self, ctx: &egui::Context, root: &Path) {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let root = strip_verbatim(&root);
        let tree = match project::scan(&root) {
            Ok(t) => t,
            Err(e) => {
                self.notify(format!("Cannot open {}: {e}", root.display()), true);
                self.settings.forget_recent(&root);
                return;
            }
        };
        self.close_all_tabs_unchecked();
        let main_file = self
            .settings
            .main_files
            .get(&root)
            .filter(|p| p.is_file())
            .cloned()
            .or_else(|| project::detect_main_file(&tree));
        self.watcher = ProjectWatcher::new(&root, ctx.clone()).ok();
        self.settings.touch_recent(&root);
        self.project = Some(Project {
            root: root.clone(),
            tree,
            main_file: main_file.clone(),
        });
        self.diagnostics.clear();
        self.last_compile = None;
        self.last_log.clear();
        self.preview.clear();
        self.symbols_stale = true;
        if let Some(main) = &main_file {
            self.open_file(main);
            // Show the existing PDF right away, then refresh it.
            let pdf = main.with_extension("pdf");
            if let Ok(bytes) = std::fs::read(&pdf) {
                self.preview.load(bytes, Some(pdf));
            }
            self.compile();
        }
        self.save_settings();
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!(
            "{} — LibreTeX",
            root.file_name().unwrap_or_default().to_string_lossy()
        )));
    }

    fn pick_project_folder(&mut self, ctx: &egui::Context) {
        if let Some(dir) = rfd::FileDialog::new()
            .set_title("Open a LaTeX project folder")
            .pick_folder()
        {
            self.open_project(ctx, &dir);
        }
    }

    /// Creates a project in an (ideally empty) folder with a main.tex.
    fn new_project(&mut self, ctx: &egui::Context) {
        let Some(dir) = rfd::FileDialog::new()
            .set_title("Choose an empty folder for the new project")
            .pick_folder()
        else {
            return;
        };
        let main = dir.join("main.tex");
        if !main.exists()
            && let Err(e) = std::fs::write(&main, project::NEW_DOCUMENT_TEMPLATE)
        {
            self.notify(format!("Cannot create main.tex: {e}"), true);
            return;
        }
        self.open_project(ctx, &dir);
    }

    fn rescan(&mut self) {
        if let Some(p) = &mut self.project {
            if let Ok(t) = project::scan(&p.root) {
                p.tree = t;
            }
            if p.main_file.as_ref().is_some_and(|m| !m.exists()) {
                p.main_file = project::detect_main_file(&p.tree);
            }
        }
        // Tabs whose files vanished keep their buffers (marked dirty) so no
        // work is lost; images are simply closed.
        self.tabs
            .retain(|t| !matches!(t, Tab::Image(p) if !p.exists()));
        self.clamp_active();
        self.symbols_stale = true;
    }

    fn refresh_symbols(&mut self) {
        let Some(p) = &self.project else { return };
        let open: Vec<(PathBuf, String)> = self
            .tabs
            .iter()
            .filter_map(|t| match t {
                Tab::Text(d) => Some((d.path.clone(), d.text.clone())),
                _ => None,
            })
            .collect();
        self.symbols = ProjectSymbols::collect(&p.tree, |path| {
            open.iter()
                .find(|(op, _)| op == path)
                .map(|(_, t)| t.clone())
                .or_else(|| std::fs::read_to_string(path).ok())
        });
        self.symbols_stale = false;
    }

    // -------------------------------------------------------------------- tabs

    fn open_file(&mut self, path: &Path) {
        if let Some(i) = self.tabs.iter().position(|t| t.path() == path) {
            self.active = Some(i);
            return;
        }
        let kind = FileKind::from_path(path);
        let tab = if kind == FileKind::Image {
            Tab::Image(path.to_path_buf())
        } else {
            match Document::open(path) {
                Ok(d) => {
                    if d.lossy {
                        self.notify(
                            format!(
                                "{} is not valid UTF-8; invalid bytes were replaced",
                                d.title()
                            ),
                            true,
                        );
                    }
                    Tab::Text(Box::new(d))
                }
                Err(e) => {
                    self.notify(format!("Cannot open {}: {e}", path.display()), true);
                    return;
                }
            }
        };
        self.tabs.push(tab);
        self.active = Some(self.tabs.len() - 1);
    }

    fn active_doc(&mut self) -> Option<&mut Document> {
        match self.active.and_then(|i| self.tabs.get_mut(i)) {
            Some(Tab::Text(d)) => Some(d),
            _ => None,
        }
    }

    fn clamp_active(&mut self) {
        if self.tabs.is_empty() {
            self.active = None;
        } else if let Some(a) = self.active {
            self.active = Some(a.min(self.tabs.len() - 1));
        } else {
            self.active = Some(0);
        }
    }

    fn request_close_tab(&mut self, index: usize) {
        if self.tabs.get(index).is_some_and(Tab::is_dirty) {
            self.dialog = Some(Dialog::UnsavedTab { index });
        } else {
            self.close_tab(index);
        }
    }

    fn close_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.tabs.remove(index);
            if let Some(a) = self.active
                && (a > index || a == self.tabs.len())
            {
                self.active = Some(a.saturating_sub(1));
            }
            self.clamp_active();
        }
    }

    fn close_all_tabs_unchecked(&mut self) {
        self.tabs.clear();
        self.active = None;
    }

    fn save_tab(&mut self, index: usize) -> bool {
        if let Some(Tab::Text(d)) = self.tabs.get_mut(index) {
            if let Err(e) = d.save() {
                let msg = format!("Could not save {}: {e}", d.title());
                self.notify(msg, true);
                return false;
            }
            self.symbols_stale = true;
        }
        true
    }

    fn save_all(&mut self) -> bool {
        let mut ok = true;
        for i in 0..self.tabs.len() {
            if self.tabs[i].is_dirty() {
                ok &= self.save_tab(i);
            }
        }
        ok
    }

    fn any_dirty(&self) -> bool {
        self.tabs.iter().any(Tab::is_dirty)
    }

    // ----------------------------------------------------------------- compile

    fn main_file(&self) -> Option<PathBuf> {
        let p = self.project.as_ref()?;
        p.main_file.clone()
    }

    /// Asks for package files (or a folder) and imports them for every
    /// project.
    fn import_packages(&mut self, folder: bool) {
        let dialog = rfd::FileDialog::new().set_title("Import LaTeX packages");
        let picked: Vec<PathBuf> = if folder {
            dialog.pick_folder().into_iter().collect()
        } else {
            dialog
                .add_filter(
                    "LaTeX packages",
                    &[
                        "sty", "cls", "zip", "bst", "tex", "def", "cfg", "fd", "ldf", "otf", "ttf",
                        "pfb", "tfm",
                    ],
                )
                .add_filter("All files", &["*"])
                .pick_files()
                .unwrap_or_default()
        };
        if !picked.is_empty() {
            self.packs.import(&picked);
        }
    }

    fn compile(&mut self) {
        self.autocompile_due = None;
        let Some(main) = self.main_file() else {
            self.notify(
                "No main document: right-click a .tex file → Set as main document",
                true,
            );
            return;
        };
        if self.compiler.is_busy() {
            self.recompile_after = true;
            return;
        }
        if self.settings.autosave && !self.save_all() {
            return;
        }
        let cache = Settings::cache_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("formats");
        self.compiled_main = Some(main.clone());
        self.compiler.submit(CompileRequest {
            main_file: main,
            output_dir: None,
            write_outputs: true,
            synctex: self.settings.synctex,
            format_cache_dir: cache,
            extra_layers: self.packs.layers(),
        });
    }

    fn poll_compiler(&mut self) {
        let Some(done) = self.compiler.poll() else {
            return;
        };
        let (errors, warnings, _) = summarize(&done.diagnostics);
        self.last_compile = Some(CompileSummary {
            success: done.output.success,
            elapsed: done.output.elapsed,
            errors,
            warnings,
        });
        self.diagnostics = done.diagnostics;
        self.missing = if done.output.success {
            Vec::new()
        } else {
            libretex_core::packs::missing_files(&done.output.log)
        };
        self.last_log = done.output.log;
        self.compiled_main = Some(done.main_file);
        if let Some(pdf) = done.output.pdf {
            self.preview.load(pdf, done.output.pdf_path);
        }
        if self.recompile_after {
            self.recompile_after = false;
            self.compile();
        }
    }

    fn jump_to(&mut self, d: &Diagnostic) {
        let Some(line) = d.line else { return };
        let base = self
            .compiled_main
            .as_ref()
            .and_then(|m| m.parent())
            .map(Path::to_path_buf)
            .or_else(|| self.project.as_ref().map(|p| p.root.clone()));
        let path = match (
            d.resolved_path(base.as_deref().unwrap_or(Path::new("."))),
            &self.compiled_main,
        ) {
            (Some(p), _) if p.is_file() => p,
            (_, Some(main)) => main.clone(),
            _ => return,
        };
        self.open_file(&path);
        if let Some(doc) = self.active_doc() {
            doc.pending_goto = Some(line.saturating_sub(1));
        }
    }

    // --------------------------------------------------------------- tree ops

    fn handle_tree_action(&mut self, action: TreeAction) {
        match action {
            TreeAction::Open(p) => self.open_file(&p),
            TreeAction::NewFile(dir) => {
                self.dialog = Some(Dialog::NewFile {
                    dir,
                    name: "untitled.tex".into(),
                    error: None,
                })
            }
            TreeAction::NewFolder(dir) => {
                self.dialog = Some(Dialog::NewFolder {
                    dir,
                    name: "figures".into(),
                    error: None,
                })
            }
            TreeAction::Rename(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.dialog = Some(Dialog::Rename {
                    path,
                    name,
                    error: None,
                });
            }
            TreeAction::Delete(path) => self.dialog = Some(Dialog::ConfirmDelete { path }),
            TreeAction::SetMain(path) => {
                if let Some(p) = &mut self.project {
                    p.main_file = Some(path.clone());
                    self.settings.main_files.insert(p.root.clone(), path);
                }
                self.save_settings();
                self.compile();
            }
            TreeAction::Import(dir) => {
                if let Some(files) = rfd::FileDialog::new()
                    .set_title("Import files into the project")
                    .pick_files()
                {
                    match project::import_files(&files, &dir) {
                        Ok(v) => self.notify(format!("Imported {} file(s)", v.len()), false),
                        Err(e) => self.notify(format!("Import failed: {e}"), true),
                    }
                    self.rescan();
                }
            }
            TreeAction::Reveal(p) => tree::reveal(&p),
            TreeAction::OpenExternal(p) => tree::open_external(&p),
            TreeAction::Move { from, to_dir } => match project::move_into(&from, &to_dir) {
                Ok(new) => {
                    self.path_moved(&from, &new);
                    self.rescan();
                }
                Err(e) => self.notify(format!("Cannot move: {e}"), true),
            },
        }
    }

    /// Keeps open tabs and the main file pointing at a renamed/moved path.
    fn path_moved(&mut self, from: &Path, to: &Path) {
        for t in &mut self.tabs {
            match t {
                Tab::Text(d) => {
                    if let Ok(rest) = d.path.strip_prefix(from) {
                        let np = to.join(rest);
                        d.rename_to(&np);
                    }
                }
                Tab::Image(p) => {
                    if let Ok(rest) = p.strip_prefix(from) {
                        *p = to.join(rest);
                    }
                }
            }
        }
        if let Some(pr) = &mut self.project
            && let Some(m) = &pr.main_file
            && let Ok(rest) = m.strip_prefix(from)
        {
            let nm = to.join(rest);
            pr.main_file = Some(nm.clone());
            self.settings.main_files.insert(pr.root.clone(), nm);
        }
    }

    // --------------------------------------------------------------------- UI

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let sc = |s: &KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(s));
        if sc(&SC_SAVE_ALL) {
            self.save_all();
        }
        if sc(&SC_SAVE)
            && let Some(i) = self.active
            && self.save_tab(i)
            && self.settings.auto_compile
        {
            self.compile();
        }
        if sc(&SC_OPEN) {
            self.pick_project_folder(ctx);
        }
        if sc(&SC_NEW)
            && let Some(p) = &self.project
        {
            let dir = self
                .active
                .and_then(|i| self.tabs.get(i))
                .and_then(|t| t.path().parent().map(Path::to_path_buf))
                .unwrap_or_else(|| p.root.clone());
            self.handle_tree_action(TreeAction::NewFile(dir));
        }
        if sc(&SC_CLOSE_TAB)
            && let Some(i) = self.active
        {
            self.request_close_tab(i);
        }
        if sc(&SC_FIND) {
            let selected = self.selected_text(ctx);
            self.find.open(selected);
        }
        if sc(&SC_COMPILE) || sc(&SC_COMPILE_F5) {
            self.compile();
        }
        if sc(&SC_ZOOM_IN) || sc(&SC_ZOOM_IN2) {
            self.settings.editor_font_size = (self.settings.editor_font_size + 1.0).min(40.0);
        }
        if sc(&SC_ZOOM_OUT) {
            self.settings.editor_font_size = (self.settings.editor_font_size - 1.0).max(8.0);
        }
        if sc(&SC_NEXT_TAB) && !self.tabs.is_empty() {
            self.active = Some((self.active.unwrap_or(0) + 1) % self.tabs.len());
        }
    }

    fn selected_text(&mut self, ctx: &egui::Context) -> Option<String> {
        let doc = self.active_doc()?;
        let st = egui::TextEdit::load_state(ctx, doc.id)?;
        let r = st.cursor.char_range()?;
        let (a, b) = (
            r.primary.index.0.min(r.secondary.index.0),
            r.primary.index.0.max(r.secondary.index.0),
        );
        let s = libretex_core::text::byte_of_char(&doc.text, a);
        let e = libretex_core::text::byte_of_char(&doc.text, b);
        Some(doc.text[s..e].to_string())
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.add(egui::Button::new("New project…")).clicked() {
                    self.new_project(&ctx);
                }
                if ui
                    .add(
                        egui::Button::new("Open project folder…")
                            .shortcut_text(ctx.format_shortcut(&SC_OPEN)),
                    )
                    .clicked()
                {
                    self.pick_project_folder(&ctx);
                }
                ui.menu_button("Open recent", |ui| {
                    let recents = self.settings.recent_projects.clone();
                    if recents.is_empty() {
                        ui.weak("Nothing yet");
                    }
                    for r in recents {
                        if ui.button(r.display().to_string()).clicked() {
                            self.open_project(&ctx, &r);
                        }
                    }
                });
                ui.separator();
                let has_project = self.project.is_some();
                if ui
                    .add_enabled(
                        has_project,
                        egui::Button::new("New file…").shortcut_text(ctx.format_shortcut(&SC_NEW)),
                    )
                    .clicked()
                    && let Some(p) = &self.project
                {
                    let root = p.root.clone();
                    self.handle_tree_action(TreeAction::NewFile(root));
                }
                if ui
                    .add_enabled(has_project, egui::Button::new("Import files…"))
                    .clicked()
                    && let Some(p) = &self.project
                {
                    let root = p.root.clone();
                    self.handle_tree_action(TreeAction::Import(root));
                }
                if ui
                    .add_enabled(
                        self.active.is_some(),
                        egui::Button::new("Save").shortcut_text(ctx.format_shortcut(&SC_SAVE)),
                    )
                    .clicked()
                    && let Some(i) = self.active
                {
                    self.save_tab(i);
                }
                if ui
                    .add_enabled(
                        self.any_dirty(),
                        egui::Button::new("Save all")
                            .shortcut_text(ctx.format_shortcut(&SC_SAVE_ALL)),
                    )
                    .clicked()
                {
                    self.save_all();
                }
                if ui
                    .add_enabled(
                        self.active.is_some(),
                        egui::Button::new("Close tab")
                            .shortcut_text(ctx.format_shortcut(&SC_CLOSE_TAB)),
                    )
                    .clicked()
                    && let Some(i) = self.active
                {
                    self.request_close_tab(i);
                }
                ui.separator();
                if ui.button("Preferences…").clicked() {
                    self.dialog = Some(Dialog::Preferences);
                }
                ui.separator();
                if ui.button("Exit").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Edit", |ui| {
                if ui
                    .add(
                        egui::Button::new("Find / replace")
                            .shortcut_text(ctx.format_shortcut(&SC_FIND)),
                    )
                    .clicked()
                {
                    let sel = self.selected_text(&ctx);
                    self.find.open(sel);
                }
                ui.separator();
                ui.weak("In the editor:");
                ui.label("Ctrl+/   toggle comment");
                ui.label("Ctrl+B   bold   ·   Ctrl+I   italic");
                ui.label("Tab / Shift+Tab   indent / outdent");
            });
            ui.menu_button("Build", |ui| {
                if ui
                    .add(egui::Button::new("Compile").shortcut_text("F5 / Ctrl+Enter"))
                    .clicked()
                {
                    self.compile();
                }
                ui.checkbox(&mut self.settings.auto_compile, "Compile while typing");
                ui.checkbox(
                    &mut self.settings.autosave,
                    "Save automatically before compiling",
                );
                ui.separator();
                let active_tex = self
                    .active
                    .and_then(|i| self.tabs.get(i))
                    .map(|t| t.path().to_path_buf())
                    .filter(|p| FileKind::from_path(p) == FileKind::Tex);
                if ui
                    .add_enabled(
                        active_tex.is_some(),
                        egui::Button::new("Set current file as main document"),
                    )
                    .clicked()
                    && let Some(p) = active_tex
                {
                    self.handle_tree_action(TreeAction::SetMain(p));
                }
                if ui
                    .add_enabled(
                        self.preview.pdf_path.is_some(),
                        egui::Button::new("Open PDF in external viewer"),
                    )
                    .clicked()
                    && let Some(p) = &self.preview.pdf_path
                {
                    tree::open_external(p);
                }
                ui.checkbox(&mut self.show_log, "Show raw log");
            });
            ui.menu_button("View", |ui| {
                ui.label("Theme");
                let mut changed = false;
                changed |= ui
                    .radio_value(&mut self.settings.theme, Theme::System, "Follow system")
                    .changed();
                changed |= ui
                    .radio_value(&mut self.settings.theme, Theme::Light, "Light")
                    .changed();
                changed |= ui
                    .radio_value(&mut self.settings.theme, Theme::Dark, "Dark")
                    .changed();
                ui.separator();
                ui.checkbox(&mut self.settings.word_wrap, "Word wrap");
                ui.checkbox(&mut self.settings.line_numbers, "Line numbers");
                ui.checkbox(
                    &mut self.settings.show_bad_boxes,
                    "Show over/underfull boxes",
                );
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Editor font");
                    if ui.small_button("−").clicked() {
                        self.settings.editor_font_size =
                            (self.settings.editor_font_size - 1.0).max(8.0);
                    }
                    ui.label(format!("{:.0}", self.settings.editor_font_size));
                    if ui.small_button("+").clicked() {
                        self.settings.editor_font_size =
                            (self.settings.editor_font_size + 1.0).min(40.0);
                    }
                });
                if changed {
                    self.apply_style(&ctx);
                }
            });
            ui.menu_button("Packages", |ui| {
                if ui.button("Manage packages…").clicked() {
                    self.packs.show_window(&self.settings.packs_index_url);
                }
                ui.separator();
                if ui.button("Import package files or .zip…").clicked() {
                    self.import_packages(false);
                }
                if ui.button("Import package folder…").clicked() {
                    self.import_packages(true);
                }
            });
            ui.menu_button("Help", |ui| {
                if ui.button("About LibreTeX").clicked() {
                    self.dialog = Some(Dialog::About);
                }
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.compile_controls(ui);
            });
        });
    }

    fn compile_controls(&mut self, ui: &mut egui::Ui) {
        let busy = self.compiler.is_busy();
        let enabled = self.project.as_ref().is_some_and(|p| p.main_file.is_some());
        if ui
            .add_enabled(enabled && !busy, egui::Button::new("▶ Compile"))
            .on_hover_text("F5 / Ctrl+Enter")
            .clicked()
        {
            self.compile();
        }
        if busy {
            ui.spinner();
            ui.weak("Compiling…");
        } else if let Some(s) = &self.last_compile {
            let (icon, color) = if s.success && s.errors == 0 {
                ("✔", egui::Color32::from_rgb(80, 170, 90))
            } else if s.success {
                ("⚠", ui.visuals().warn_fg_color)
            } else {
                ("✖", ui.visuals().error_fg_color)
            };
            ui.colored_label(color, format!("{icon} {:.1}s", s.elapsed.as_secs_f32()))
                .on_hover_text(format!("{} error(s), {} warning(s)", s.errors, s.warnings));
        }
        if let Some(p) = &self.project
            && let Some(m) = &p.main_file
        {
            let rel = m.strip_prefix(&p.root).unwrap_or(m);
            ui.weak(format!("main: {}", rel.display()));
        }
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        let Some(project) = &self.project else { return };
        let mut actions = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt("tree-scroll")
            .auto_shrink([false, false])
            .max_height(ui.available_height() * 0.62)
            .show(ui, |ui| {
                let dirty_paths: Vec<PathBuf> = self
                    .tabs
                    .iter()
                    .filter(|t| t.is_dirty())
                    .map(|t| t.path().to_path_buf())
                    .collect();
                let is_dirty = |p: &Path| dirty_paths.iter().any(|d| d == p);
                let active = self
                    .active
                    .and_then(|i| self.tabs.get(i))
                    .map(|t| t.path().to_path_buf());
                let mut view = TreeView {
                    main_file: project.main_file.as_deref(),
                    active_file: active.as_deref(),
                    dirty: &is_dirty,
                    actions: Vec::new(),
                };
                view.show(ui, &project.tree);
                actions = view.actions;
            });
        for a in actions {
            self.handle_tree_action(a);
        }

        ui.separator();
        ui.strong("Outline");
        let mut goto = None;
        egui::ScrollArea::vertical()
            .id_salt("outline-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(doc) = self.active_doc() {
                    let items = doc.outline().to_vec();
                    if items.is_empty() {
                        ui.weak("No sections in this file");
                    }
                    let min_level = items.iter().map(|i| i.level).min().unwrap_or(0);
                    for item in items {
                        ui.horizontal(|ui| {
                            ui.add_space(f32::from(item.level - min_level) * 12.0);
                            if ui
                                .add(
                                    egui::Label::new(&item.title)
                                        .sense(egui::Sense::click())
                                        .truncate(),
                                )
                                .clicked()
                            {
                                goto = Some(item.line);
                            }
                        });
                    }
                }
            });
        if let (Some(line), Some(doc)) = (goto, self.active_doc()) {
            doc.pending_goto = Some(line);
        }
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let mut close = None;
        let mut activate = None;
        egui::ScrollArea::horizontal()
            .id_salt("tabs")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, t) in self.tabs.iter().enumerate() {
                        let name = t
                            .path()
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let label = if t.is_dirty() {
                            format!("{name} *")
                        } else {
                            name
                        };
                        let selected = Some(i) == self.active;
                        let r = ui.add(egui::Button::selectable(selected, label));
                        if r.clicked() {
                            activate = Some(i);
                        }
                        if r.middle_clicked() {
                            close = Some(i);
                        }
                        r.on_hover_text(t.path().display().to_string());
                        if ui.small_button("×").clicked() {
                            close = Some(i);
                        }
                        ui.add_space(6.0);
                    }
                });
            });
        if let Some(i) = activate {
            self.active = Some(i);
        }
        if let Some(i) = close {
            self.request_close_tab(i);
        }
    }

    fn editor_area(&mut self, ui: &mut egui::Ui) {
        if self.tabs.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.weak("Open a file from the project tree.");
            });
            return;
        }
        self.tab_bar(ui);
        ui.separator();
        let Some(i) = self.active else { return };
        let settings = EditorSettings {
            font_size: self.settings.editor_font_size,
            word_wrap: self.settings.word_wrap,
            line_numbers: self.settings.line_numbers,
        };
        let mut reload = false;
        let mut keep_mine = false;
        let changed = match &mut self.tabs[i] {
            Tab::Text(doc) => {
                if doc.external_change {
                    ui.horizontal(|ui| {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            "This file was changed outside LibreTeX.",
                        );
                        reload = ui.button("Load theirs").clicked();
                        keep_mine = ui.button("Keep mine").clicked();
                    });
                }
                editor_ui(ui, doc, &self.symbols, &settings, &mut self.find)
            }
            Tab::Image(path) => {
                let uri = format!("file://{}", path.display());
                egui::ScrollArea::both().show(ui, |ui| {
                    ui.add(
                        egui::Image::new(uri)
                            .max_width(ui.available_width())
                            .shrink_to_fit(),
                    );
                });
                false
            }
        };
        if let Tab::Text(doc) = &mut self.tabs[i] {
            if reload {
                let _ = doc.reload();
            }
            if keep_mine {
                doc.external_change = false;
            }
        }
        if changed && self.settings.auto_compile {
            self.autocompile_due =
                Some(Instant::now() + Duration::from_millis(self.settings.auto_compile_delay_ms));
        }
        if changed {
            self.symbols_stale = true;
        }
    }

    fn preview_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.strong("Preview");
            ui.separator();
            if ui.small_button("−").on_hover_text("Zoom out").clicked() {
                self.preview.fit_width = false;
                self.preview.zoom = (self.preview.zoom / 1.2).max(0.1);
            }
            ui.weak(format!("{:.0}%", self.preview.zoom * 100.0));
            if ui.small_button("+").on_hover_text("Zoom in").clicked() {
                self.preview.fit_width = false;
                self.preview.zoom = (self.preview.zoom * 1.2).min(8.0);
            }
            ui.toggle_value(&mut self.preview.fit_width, "Fit width");
            let n = self.preview.page_count();
            if n > 0 {
                ui.separator();
                let cur = self.preview.current_page();
                if ui.small_button("◀").clicked() && cur > 0 {
                    self.preview.go_to_page(cur - 1);
                }
                ui.weak(format!("{}/{}", cur + 1, n));
                if ui.small_button("▶").clicked() {
                    self.preview.go_to_page(cur + 1);
                }
            }
            if let Some(p) = &self.preview.pdf_path
                && ui
                    .small_button("⮫")
                    .on_hover_text("Open in external PDF viewer")
                    .clicked()
            {
                tree::open_external(p);
            }
        });
        ui.separator();
        if let Some(reason) = self.preview.unavailable_reason() {
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);
                ui.weak("Built-in preview unavailable");
                ui.small(reason);
                if let Some(p) = &self.preview.pdf_path
                    && ui.button("Open PDF externally").clicked()
                {
                    tree::open_external(p);
                }
            });
            return;
        }
        self.preview.ui(ui);
    }

    fn diagnostics_panel(&mut self, ui: &mut egui::Ui) {
        let (e, w, b) = summarize(&self.diagnostics);
        ui.horizontal(|ui| {
            ui.strong("Problems");
            ui.colored_label(ui.visuals().error_fg_color, format!("✖ {e}"));
            ui.colored_label(ui.visuals().warn_fg_color, format!("⚠ {w}"));
            ui.weak(format!("{b} bad boxes"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.checkbox(&mut self.show_log, "Raw log");
                ui.checkbox(&mut self.settings.show_bad_boxes, "Bad boxes");
            });
        });
        ui.separator();
        if self.show_log {
            egui::ScrollArea::both()
                .id_salt("log-scroll")
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&self.last_log).monospace().small())
                            .selectable(true),
                    );
                });
            return;
        }
        if !self.missing.is_empty() {
            let missing = self.missing.clone();
            let mut import = false;
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                import = self
                    .packs
                    .missing_ui(ui, &missing, &self.settings.packs_index_url);
            });
            if import {
                self.import_packages(false);
            }
        }
        let mut jump = None;
        let base = self.project.as_ref().map(|p| p.root.clone());
        egui::ScrollArea::vertical()
            .id_salt("diag-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.diagnostics.is_empty() {
                    ui.weak(if self.last_compile.is_some() {
                        "No problems found."
                    } else {
                        "Compile to check the document."
                    });
                }
                for d in &self.diagnostics {
                    if d.severity == Severity::BadBox && !self.settings.show_bad_boxes {
                        continue;
                    }
                    let (icon, color) = match d.severity {
                        Severity::Error => ("✖", ui.visuals().error_fg_color),
                        Severity::Warning => ("⚠", ui.visuals().warn_fg_color),
                        Severity::BadBox => ("☐", ui.visuals().weak_text_color()),
                    };
                    let loc = match (&d.file, d.line) {
                        (Some(f), Some(l)) => {
                            let f = f.trim_start_matches("./");
                            let f = base
                                .as_ref()
                                .and_then(|b| {
                                    Path::new(f)
                                        .strip_prefix(b)
                                        .ok()
                                        .map(|p| p.display().to_string())
                                })
                                .unwrap_or_else(|| f.to_string());
                            format!("{f}:{l}")
                        }
                        (None, Some(l)) => format!("line {l}"),
                        (Some(f), None) => f.clone(),
                        (None, None) => String::new(),
                    };
                    let r = ui
                        .horizontal(|ui| {
                            ui.colored_label(color, icon);
                            if !loc.is_empty() {
                                ui.monospace(RichText::new(loc).weak());
                            }
                            ui.add(
                                egui::Label::new(&d.message)
                                    .wrap()
                                    .sense(egui::Sense::click()),
                            )
                        })
                        .inner;
                    if r.clicked() {
                        jump = Some(d.clone());
                    }
                    if d.line.is_some() {
                        r.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                }
            });
        if let Some(d) = jump {
            self.jump_to(&d);
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some((msg, is_err, when)) = &self.status
                && when.elapsed() < Duration::from_secs(8)
            {
                if *is_err {
                    ui.colored_label(ui.visuals().error_fg_color, msg);
                } else {
                    ui.label(msg);
                }
            }
            if let Some(s) = self.packs.status_line() {
                ui.spinner();
                ui.label(s);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let installed = self.packs.store.installed.len();
                let packs = if installed == 0 {
                    String::new()
                } else {
                    format!(
                        " + {installed} pack{}",
                        if installed == 1 { "" } else { "s" }
                    )
                };
                if ui
                    .add(
                        egui::Label::new(
                            RichText::new(format!("{}{packs}", libretex_tex::bundle_description()))
                                .weak(),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_text("Manage packages")
                    .clicked()
                {
                    self.packs.show_window(&self.settings.packs_index_url);
                }
                ui.separator();
                if let Some(doc) = self.active_doc() {
                    let (l, c) = doc.cursor_line_col;
                    ui.weak(format!("Ln {}, Col {}", l + 1, c + 1));
                }
            });
        });
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.18);
            ui.heading(RichText::new("LibreTeX").size(34.0));
            ui.weak("A lightweight, offline LaTeX editor");
            ui.add_space(24.0);
            if ui
                .button(RichText::new("📂  Open project folder…").size(16.0))
                .clicked()
            {
                self.pick_project_folder(&ctx);
            }
            ui.add_space(6.0);
            if ui
                .button(RichText::new("✚  New project…").size(16.0))
                .clicked()
            {
                self.new_project(&ctx);
            }
            ui.add_space(6.0);
            if ui
                .button(RichText::new("📦  Get more packages…").size(16.0))
                .on_hover_text("Kits for students and researchers, beamer, TikZ, fonts, languages")
                .clicked()
            {
                self.packs.show_window(&self.settings.packs_index_url);
            }
            ui.add_space(24.0);
            let recents = self.settings.recent_projects.clone();
            if !recents.is_empty() {
                ui.strong("Recent projects");
                for r in recents {
                    if ui.link(r.display().to_string()).clicked() {
                        self.open_project(&ctx, &r);
                    }
                }
            }
        });
    }

    // ---------------------------------------------------------------- dialogs

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let mut keep = true;
        let new_title = if matches!(dialog, Dialog::NewFolder { .. }) {
            "New folder"
        } else {
            "New file"
        };
        let modal = egui::Modal::new(egui::Id::unique("dialog"));
        modal.show(ctx, |ui| {
            ui.set_min_width(340.0);
            match &mut dialog {
                Dialog::NewFile { dir, name, error } | Dialog::NewFolder { dir, name, error } => {
                    ui.heading(new_title);
                    ui.label(format!("in {}", dir.display()));
                    let r = ui.text_edit_singleline(name);
                    r.request_focus();
                    if let Some(e) = error {
                        ui.colored_label(ui.visuals().error_fg_color, e.as_str());
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.button("Create").clicked() || enter {
                            keep = false;
                        }
                        if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape))
                        {
                            keep = false;
                            *name = String::new();
                        }
                    });
                }
                Dialog::Rename { path, name, error } => {
                    ui.heading("Rename");
                    ui.label(path.display().to_string());
                    let r = ui.text_edit_singleline(name);
                    r.request_focus();
                    if let Some(e) = error {
                        ui.colored_label(ui.visuals().error_fg_color, e.as_str());
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.button("Rename").clicked() || enter {
                            keep = false;
                        }
                        if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape))
                        {
                            keep = false;
                            *name = String::new();
                        }
                    });
                }
                Dialog::ConfirmDelete { path } => {
                    ui.heading("Delete permanently?");
                    ui.label(path.display().to_string());
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "This cannot be undone. LibreTeX keeps no backups.",
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Delete").clicked() {
                            match project::delete(path) {
                                Ok(()) => {
                                    let p = path.clone();
                                    self.tabs.retain(|t| !t.path().starts_with(&p));
                                    self.clamp_active();
                                    self.rescan();
                                }
                                Err(e) => self.notify(format!("Cannot delete: {e}"), true),
                            }
                            keep = false;
                        }
                        if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape))
                        {
                            keep = false;
                        }
                    });
                }
                Dialog::UnsavedTab { index } => {
                    let idx = *index;
                    let name = self
                        .tabs
                        .get(idx)
                        .map(|t| {
                            t.path()
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned()
                        })
                        .unwrap_or_default();
                    ui.heading("Unsaved changes");
                    ui.label(format!("Save changes to {name} before closing?"));
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            if self.save_tab(idx) {
                                self.close_tab(idx);
                            }
                            keep = false;
                        }
                        if ui.button("Don't save").clicked() {
                            self.close_tab(idx);
                            keep = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::UnsavedExit => {
                    ui.heading("Unsaved changes");
                    ui.label("Some files have unsaved changes.");
                    ui.horizontal(|ui| {
                        if ui.button("Save all and exit").clicked() {
                            if self.save_all() {
                                self.exit_confirmed = true;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            keep = false;
                        }
                        if ui.button("Exit without saving").clicked() {
                            self.exit_confirmed = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            keep = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::Preferences => {
                    ui.heading("Preferences");
                    egui::Grid::new("prefs")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("Editor font size");
                            ui.add(egui::Slider::new(
                                &mut self.settings.editor_font_size,
                                8.0..=40.0,
                            ));
                            ui.end_row();
                            ui.label("Interface scale");
                            ui.add(egui::Slider::new(&mut self.settings.ui_scale, 0.75..=2.5));
                            ui.end_row();
                            ui.label("Compile while typing");
                            ui.checkbox(&mut self.settings.auto_compile, "");
                            ui.end_row();
                            ui.label("Delay after typing");
                            ui.add(
                                egui::Slider::new(
                                    &mut self.settings.auto_compile_delay_ms,
                                    150..=5000,
                                )
                                .suffix(" ms"),
                            );
                            ui.end_row();
                            ui.label("Save before compiling");
                            ui.checkbox(&mut self.settings.autosave, "");
                            ui.end_row();
                            ui.label("Generate SyncTeX");
                            ui.checkbox(&mut self.settings.synctex, "");
                            ui.end_row();
                            ui.label("Word wrap");
                            ui.checkbox(&mut self.settings.word_wrap, "");
                            ui.end_row();
                            ui.label("Line numbers");
                            ui.checkbox(&mut self.settings.line_numbers, "");
                            ui.end_row();
                            ui.label("Pack list address")
                                .on_hover_text("Where Packages are downloaded from: a URL, or the path of an index.json on a local or network drive.");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.settings.packs_index_url)
                                    .desired_width(320.0),
                            );
                            ui.end_row();
                        });
                    if let Some(p) = Settings::location() {
                        ui.small(format!("Stored in {}", p.display()));
                    }
                    if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        keep = false;
                        self.apply_style(ctx);
                        self.save_settings();
                    }
                }
                Dialog::About => {
                    ui.heading("LibreTeX");
                    ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                    ui.label("Free and open source LaTeX editor. No accounts, no cloud, no AI.");
                    ui.add_space(6.0);
                    ui.small(format!(
                        "TeX engine: Tectonic (XeTeX) — {}",
                        libretex_tex::bundle_description()
                    ));
                    ui.small("PDF rendering: PDFium · UI: egui");
                    if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        keep = false;
                    }
                }
            }
        });

        if keep {
            self.dialog = Some(dialog);
            return;
        }
        // Dialogs that act on close (empty name = cancelled).
        match dialog {
            Dialog::NewFile { dir, name, .. } if !name.is_empty() => {
                let contents = if name.ends_with(".tex") && !self.has_root_document() {
                    project::NEW_DOCUMENT_TEMPLATE
                } else {
                    ""
                };
                match project::create_file(&dir, &name, contents) {
                    Ok(p) => {
                        self.rescan();
                        self.open_file(&p);
                    }
                    Err(e) => {
                        self.dialog = Some(Dialog::NewFile {
                            dir,
                            name,
                            error: Some(e.to_string()),
                        })
                    }
                }
            }
            Dialog::NewFolder { dir, name, .. } if !name.is_empty() => {
                match project::create_folder(&dir, &name) {
                    Ok(_) => self.rescan(),
                    Err(e) => {
                        self.dialog = Some(Dialog::NewFolder {
                            dir,
                            name,
                            error: Some(e.to_string()),
                        })
                    }
                }
            }
            Dialog::Rename { path, name, .. } if !name.is_empty() => {
                if path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy() == name)
                {
                    return;
                }
                match project::rename(&path, &name) {
                    Ok(new) => {
                        self.path_moved(&path, &new);
                        self.rescan();
                        self.save_settings();
                    }
                    Err(e) => {
                        self.dialog = Some(Dialog::Rename {
                            path,
                            name,
                            error: Some(e.to_string()),
                        })
                    }
                }
            }
            _ => {}
        }
    }

    fn has_root_document(&self) -> bool {
        self.project.as_ref().is_some_and(|p| p.main_file.is_some())
    }

    fn poll_watcher(&mut self) {
        let Some(w) = &self.watcher else { return };
        let summary = w.poll();
        if summary.structure_changed {
            self.tree_dirty = true;
        }
        for path in &summary.modified {
            for t in &mut self.tabs {
                if let Tab::Text(d) = t
                    && &d.path == path
                {
                    d.on_disk_changed();
                }
            }
        }
        if self.tree_dirty {
            self.tree_dirty = false;
            self.rescan();
        }
    }
}

/// `canonicalize` on Windows returns `\\?\C:\...` paths, which TeX and
/// users don't like; strip the prefix when it is a plain drive path.
fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

impl eframe::App for LibreTexApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // Background events.
        self.poll_compiler();
        self.packs.poll();
        if self.packs.changed && !self.packs.busy() {
            // New packs or imported files: try the document again.
            self.packs.changed = false;
            if self.project.is_some() {
                self.compile();
            }
        }
        self.poll_watcher();
        if self.symbols_stale && self.project.is_some() {
            self.refresh_symbols();
        }
        if let Some(due) = self.autocompile_due {
            let now = Instant::now();
            if now >= due {
                self.compile();
            } else {
                ctx.request_repaint_after(due - now);
            }
        }

        // Files dropped onto the window are imported into the project root.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !dropped.is_empty() {
            if let Some(p) = &self.project {
                let root = p.root.clone();
                match project::import_files(&dropped, &root) {
                    Ok(v) => self.notify(format!("Imported {} file(s)", v.len()), false),
                    Err(e) => self.notify(format!("Import failed: {e}"), true),
                }
                self.rescan();
            } else if let Some(first) = dropped.first() {
                let dir = if first.is_dir() {
                    first.clone()
                } else {
                    first.parent().unwrap_or(first).to_path_buf()
                };
                self.open_project(&ctx, &dir);
            }
        }

        // Closing with unsaved work asks first.
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.any_dirty() && !self.exit_confirmed {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.dialog = Some(Dialog::UnsavedExit);
            } else {
                self.save_settings();
            }
        }

        if self.dialog.is_none() {
            self.shortcuts(&ctx);
        }

        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));

        let outcome = self.packs.window(&ctx, &self.settings.packs_index_url);
        if outcome.import_files || outcome.import_folder {
            self.import_packages(outcome.import_folder);
        }

        if self.project.is_none() {
            egui::CentralPanel::default().show(ui, |ui| self.welcome(ui));
            self.dialogs(&ctx);
            return;
        }

        egui::Panel::left("project")
            .resizable(true)
            .default_size(230.0)
            .min_size(150.0)
            .show(ui, |ui| self.side_panel(ui));
        egui::Panel::bottom("problems")
            .resizable(true)
            .default_size(140.0)
            .min_size(60.0)
            .show(ui, |ui| self.diagnostics_panel(ui));
        let half = (ui.available_width() / 2.0).max(300.0);
        egui::Panel::right("preview")
            .resizable(true)
            .default_size(half)
            .min_size(220.0)
            .show(ui, |ui| self.preview_panel(ui));
        egui::CentralPanel::default().show(ui, |ui| self.editor_area(ui));

        self.dialogs(&ctx);
    }

    fn on_exit(&mut self) {
        self.save_settings();
    }
}
