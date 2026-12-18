//! The project file tree: browse, open, create, rename, move (drag & drop),
//! delete and import attachments.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use libretex_core::project::{FileKind, FileNode};
use notify::{RecursiveMode, Watcher};

pub enum TreeAction {
    Open(PathBuf),
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
    Delete(PathBuf),
    SetMain(PathBuf),
    Import(PathBuf),
    Reveal(PathBuf),
    OpenExternal(PathBuf),
    Move { from: PathBuf, to_dir: PathBuf },
}

pub fn icon(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Folder => "📁",
        FileKind::Tex => "📄",
        FileKind::Bib => "📚",
        FileKind::Package => "⚙",
        FileKind::Image => "🖼",
        FileKind::Pdf => "📕",
        FileKind::Text => "📝",
        FileKind::Other => "📎",
    }
}

pub struct TreeView<'a> {
    pub main_file: Option<&'a Path>,
    pub active_file: Option<&'a Path>,
    pub dirty: &'a dyn Fn(&Path) -> bool,
    pub actions: Vec<TreeAction>,
}

impl TreeView<'_> {
    pub fn show(&mut self, ui: &mut egui::Ui, root: &FileNode) {
        // The root itself accepts drops and has the "new..." context menu.
        let resp = ui
            .horizontal(|ui| {
                ui.strong(format!("{} {}", icon(FileKind::Folder), root.name));
            })
            .response
            .interact(egui::Sense::click());
        self.folder_menu(&resp, &root.path, true);
        self.drop_target(ui, &resp, &root.path);

        for child in &root.children {
            self.node(ui, child);
        }
        // Empty space below the tree: drop to the root, right-click menu.
        let rest = ui.allocate_response(
            egui::vec2(ui.available_width(), ui.available_height().max(24.0)),
            egui::Sense::click(),
        );
        self.folder_menu(&rest, &root.path, true);
        self.drop_target(ui, &rest, &root.path);
    }

    fn node(&mut self, ui: &mut egui::Ui, node: &FileNode) {
        if node.is_dir() {
            let id = ui.make_persistent_id(("tree", &node.path));
            let header = egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                id,
                false,
            );
            let (_, header_resp, _) = header
                .show_header(ui, |ui| {
                    let r = ui.add(
                        egui::Label::new(format!("{} {}", icon(FileKind::Folder), node.name))
                            .sense(egui::Sense::click_and_drag())
                            .selectable(false),
                    );
                    self.drag_source(ui, &r, &node.path);
                    self.folder_menu(&r, &node.path, false);
                    self.drop_target(ui, &r, &node.path);
                    if r.double_clicked() {
                        let mut st =
                            egui::collapsing_header::CollapsingState::load_with_default_open(
                                ui.ctx(),
                                id,
                                false,
                            );
                        st.toggle(ui);
                        st.store(ui.ctx());
                    }
                })
                .body(|ui| {
                    if node.children.is_empty() {
                        ui.weak("(empty)");
                    }
                    for c in &node.children {
                        self.node(ui, c);
                    }
                });
            let _ = header_resp;
        } else {
            let is_main = self.main_file == Some(node.path.as_path());
            let is_active = self.active_file == Some(node.path.as_path());
            let mut label = format!("{} {}", icon(node.kind), node.name);
            if (self.dirty)(&node.path) {
                label.push_str(" *");
            }
            let mut text = egui::RichText::new(label);
            if is_main {
                text = text.strong();
            }
            let r = ui
                .add(egui::Button::selectable(is_active, text).sense(egui::Sense::click_and_drag()))
                .on_hover_text(if is_main {
                    "Main document (compiled)"
                } else {
                    ""
                });
            self.drag_source(ui, &r, &node.path);
            if r.clicked() || r.double_clicked() {
                if node.kind.is_editable() || node.kind == FileKind::Image {
                    self.actions.push(TreeAction::Open(node.path.clone()));
                } else if r.double_clicked() {
                    self.actions
                        .push(TreeAction::OpenExternal(node.path.clone()));
                }
            }
            let path = node.path.clone();
            let kind = node.kind;
            r.context_menu(|ui| {
                if (kind.is_editable() || kind == FileKind::Image) && ui.button("Open").clicked() {
                    self.actions.push(TreeAction::Open(path.clone()));
                }
                if kind == FileKind::Tex && !is_main && ui.button("Set as main document").clicked()
                {
                    self.actions.push(TreeAction::SetMain(path.clone()));
                }
                if ui.button("Open with default app").clicked() {
                    self.actions.push(TreeAction::OpenExternal(path.clone()));
                }
                ui.separator();
                self.common_items(ui, &path);
            });
        }
    }

    fn common_items(&mut self, ui: &mut egui::Ui, path: &Path) {
        if ui.button("Rename…").clicked() {
            self.actions.push(TreeAction::Rename(path.to_path_buf()));
        }
        if ui.button("Delete…").clicked() {
            self.actions.push(TreeAction::Delete(path.to_path_buf()));
        }
        ui.separator();
        if ui.button("Show in file explorer").clicked() {
            self.actions.push(TreeAction::Reveal(path.to_path_buf()));
        }
    }

    fn folder_menu(&mut self, resp: &egui::Response, dir: &Path, is_root: bool) {
        let dir = dir.to_path_buf();
        resp.context_menu(|ui| {
            if ui.button("New file…").clicked() {
                self.actions.push(TreeAction::NewFile(dir.clone()));
            }
            if ui.button("New folder…").clicked() {
                self.actions.push(TreeAction::NewFolder(dir.clone()));
            }
            if ui.button("Import files…").clicked() {
                self.actions.push(TreeAction::Import(dir.clone()));
            }
            if is_root {
                ui.separator();
                if ui.button("Show in file explorer").clicked() {
                    self.actions.push(TreeAction::Reveal(dir.clone()));
                }
            } else {
                ui.separator();
                self.common_items(ui, &dir);
            }
        });
    }

    fn drag_source(&mut self, ui: &egui::Ui, resp: &egui::Response, path: &Path) {
        if resp.drag_started() {
            resp.dnd_set_drag_payload(path.to_path_buf());
        }
        if resp.dragged()
            && let Some(pos) = ui.ctx().pointer_interact_pos()
        {
            egui::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                egui::Id::unique("tree-drag"),
                egui::PopupAnchor::Pointer,
            )
            .show(|ui| {
                ui.label(
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
            });
            let _ = pos;
        }
    }

    fn drop_target(&mut self, ui: &egui::Ui, resp: &egui::Response, dir: &Path) {
        if resp.dnd_hover_payload::<PathBuf>().is_some() {
            ui.painter().rect_stroke(
                resp.rect.expand(1.0),
                2.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Outside,
            );
        }
        if let Some(from) = resp.dnd_release_payload::<PathBuf>() {
            let from = (*from).clone();
            if from.parent() != Some(dir) && from != dir {
                self.actions.push(TreeAction::Move {
                    from,
                    to_dir: dir.to_path_buf(),
                });
            }
        }
    }
}

/// Watches the project folder for changes made outside LibreTeX.
pub struct ProjectWatcher {
    _watcher: notify::RecommendedWatcher,
    rx: Receiver<notify::Result<notify::Event>>,
}

#[derive(Default)]
pub struct WatchSummary {
    /// Files or folders were created, removed or renamed.
    pub structure_changed: bool,
    /// Files whose contents changed.
    pub modified: Vec<PathBuf>,
}

impl ProjectWatcher {
    pub fn new(root: &Path, ctx: egui::Context) -> notify::Result<Self> {
        let (tx, rx) = channel();
        let mut watcher = notify::recommended_watcher(move |ev| {
            let _ = tx.send(ev);
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        })?;
        watcher.watch(root, RecursiveMode::Recursive)?;
        Ok(ProjectWatcher {
            _watcher: watcher,
            rx,
        })
    }

    pub fn poll(&self) -> WatchSummary {
        use notify::EventKind;
        let mut s = WatchSummary::default();
        while let Ok(ev) = self.rx.try_recv() {
            let Ok(ev) = ev else {
                s.structure_changed = true;
                continue;
            };
            let relevant: Vec<PathBuf> = ev.paths.into_iter().filter(|p| !is_ignored(p)).collect();
            if relevant.is_empty() {
                continue;
            }
            match ev.kind {
                EventKind::Create(_) | EventKind::Remove(_) => s.structure_changed = true,
                EventKind::Modify(notify::event::ModifyKind::Name(_)) => {
                    s.structure_changed = true;
                    s.modified.extend(relevant);
                }
                EventKind::Modify(_) | EventKind::Any | EventKind::Other => {
                    s.modified.extend(relevant)
                }
                EventKind::Access(_) => {}
            }
        }
        s.modified.sort();
        s.modified.dedup();
        s
    }
}

fn is_ignored(p: &Path) -> bool {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    name.ends_with(".libretex-tmp")
        || p.components().any(|c| {
            let s = c.as_os_str().to_string_lossy();
            s == ".git" || s == ".svn"
        })
}

/// Opens a file or folder with the system's default application.
pub fn open_external(path: &Path) {
    #[cfg(windows)]
    let r = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(path).spawn();
    let _ = r;
}

/// Shows a file in the system file manager (selected, on Windows).
pub fn reveal(path: &Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let dir = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        open_external(dir);
    }
}
