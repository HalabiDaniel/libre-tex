//! PDF preview rendered with PDFium on a background thread.
//!
//! The UI thread lays out pages from their sizes, asks the render thread for
//! the pages that are visible at the current zoom and shows whatever bitmap
//! it already has meanwhile (an older revision or a different zoom), so
//! recompiles and zooming never flash an empty page.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
#[cfg(any(feature = "pdf-dynamic", feature = "pdf-static"))]
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::{Color32, ColorImage, Rect, Sense, TextureHandle, TextureOptions, Vec2};

/// 1 PDF point is 1/72 inch; egui points are ~1/96 inch at 100% scaling.
const PT_TO_UI: f32 = 96.0 / 72.0;
const PAGE_GAP: f32 = 12.0;

#[allow(dead_code)]
enum Request {
    Load {
        generation: u64,
        bytes: Vec<u8>,
    },
    Render {
        generation: u64,
        page: usize,
        width_px: u32,
    },
}

#[allow(dead_code)]
enum Response {
    Loaded {
        generation: u64,
        sizes: Vec<Vec2>,
    },
    Failed {
        generation: u64,
        error: String,
    },
    Rendered {
        generation: u64,
        page: usize,
        width_px: u32,
        image: ColorImage,
    },
}

struct PageTexture {
    generation: u64,
    width_px: u32,
    texture: TextureHandle,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Empty,
    Loading,
    Ready,
    Error(String),
}

pub struct Preview {
    #[cfg(any(feature = "pdf-dynamic", feature = "pdf-static"))]
    tx: Option<Sender<Request>>,
    #[cfg(any(feature = "pdf-dynamic", feature = "pdf-static"))]
    rx: Option<Receiver<Response>>,
    unavailable: Option<String>,
    generation: u64,
    loaded_generation: u64,
    sizes: Vec<Vec2>,
    textures: HashMap<usize, PageTexture>,
    in_flight: HashSet<(u64, usize, u32)>,
    pub status: Status,
    pub zoom: f32,
    pub fit_width: bool,
    pub pdf_path: Option<PathBuf>,
    current_page: usize,
    scroll_to_page: Option<usize>,
}

impl Preview {
    pub fn new(ctx: &egui::Context, zoom: f32) -> Self {
        let mut p = Preview {
            #[cfg(any(feature = "pdf-dynamic", feature = "pdf-static"))]
            tx: None,
            #[cfg(any(feature = "pdf-dynamic", feature = "pdf-static"))]
            rx: None,
            unavailable: None,
            generation: 0,
            loaded_generation: 0,
            sizes: Vec::new(),
            textures: HashMap::new(),
            in_flight: HashSet::new(),
            status: Status::Empty,
            zoom,
            fit_width: true,
            pdf_path: None,
            current_page: 0,
            scroll_to_page: None,
        };
        p.start(ctx);
        p
    }

    #[cfg(any(feature = "pdf-dynamic", feature = "pdf-static"))]
    fn start(&mut self, ctx: &egui::Context) {
        match backend::spawn(ctx.clone()) {
            Ok((tx, rx)) => {
                self.tx = Some(tx);
                self.rx = Some(rx);
            }
            Err(e) => self.unavailable = Some(e),
        }
    }

    #[cfg(not(any(feature = "pdf-dynamic", feature = "pdf-static")))]
    fn start(&mut self, _ctx: &egui::Context) {
        self.unavailable = Some("This build has no PDF renderer.".into());
    }

    /// Why there is no built-in preview, if there isn't one.
    pub fn unavailable_reason(&self) -> Option<&str> {
        self.unavailable.as_deref()
    }

    pub fn page_count(&self) -> usize {
        self.sizes.len()
    }

    pub fn current_page(&self) -> usize {
        self.current_page
    }

    pub fn clear(&mut self) {
        self.generation += 1;
        self.sizes.clear();
        self.textures.clear();
        self.status = Status::Empty;
        self.pdf_path = None;
    }

    /// Shows a new PDF (from a fresh compile).
    pub fn load(&mut self, bytes: Vec<u8>, path: Option<PathBuf>) {
        self.pdf_path = path;
        #[cfg(any(feature = "pdf-dynamic", feature = "pdf-static"))]
        if let Some(tx) = &self.tx {
            self.generation += 1;
            if self.sizes.is_empty() {
                self.status = Status::Loading;
            }
            let _ = tx.send(Request::Load {
                generation: self.generation,
                bytes,
            });
        }
        #[cfg(not(any(feature = "pdf-dynamic", feature = "pdf-static")))]
        let _ = bytes;
    }

    pub fn go_to_page(&mut self, page: usize) {
        if page < self.sizes.len() {
            self.scroll_to_page = Some(page);
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        #[cfg(any(feature = "pdf-dynamic", feature = "pdf-static"))]
        {
            let Some(rx) = &self.rx else { return };
            let mut responses = Vec::new();
            while let Ok(r) = rx.try_recv() {
                responses.push(r);
            }
            for r in responses {
                match r {
                    Response::Loaded { generation, sizes } => {
                        if generation == self.generation {
                            self.loaded_generation = generation;
                            self.textures.retain(|&page, _| page < sizes.len());
                            self.sizes = sizes;
                            self.status = Status::Ready;
                            self.in_flight.clear();
                        }
                    }
                    Response::Failed { generation, error } => {
                        if generation == self.generation {
                            self.status = Status::Error(error);
                        }
                    }
                    Response::Rendered {
                        generation,
                        page,
                        width_px,
                        image,
                    } => {
                        self.in_flight.remove(&(generation, page, width_px));
                        if generation != self.loaded_generation {
                            continue;
                        }
                        let texture = ctx.load_texture(
                            format!("pdf-page-{page}"),
                            image,
                            TextureOptions::LINEAR,
                        );
                        self.textures.insert(
                            page,
                            PageTexture {
                                generation,
                                width_px,
                                texture,
                            },
                        );
                    }
                }
            }
        }
        #[cfg(not(any(feature = "pdf-dynamic", feature = "pdf-static")))]
        let _ = ctx;
    }

    fn request(&mut self, page: usize, width_px: u32) {
        #[cfg(any(feature = "pdf-dynamic", feature = "pdf-static"))]
        if let Some(tx) = &self.tx {
            let key = (self.loaded_generation, page, width_px);
            if self.in_flight.insert(key) {
                let _ = tx.send(Request::Render {
                    generation: self.loaded_generation,
                    page,
                    width_px,
                });
            }
        }
        #[cfg(not(any(feature = "pdf-dynamic", feature = "pdf-static")))]
        let _ = (page, width_px);
    }

    /// Draws the pages. Returns a page index if the user double-clicked one
    /// (reserved for SyncTeX inverse search).
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        self.poll(ui.ctx());

        if self.sizes.is_empty() {
            ui.centered_and_justified(|ui| match &self.status {
                Status::Loading => {
                    ui.spinner();
                }
                Status::Error(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, format!("Cannot show PDF: {e}"));
                }
                _ => {
                    ui.weak("Compile the document to see the preview here.");
                }
            });
            return;
        }

        let max_w = self.sizes.iter().map(|s| s.x).fold(1.0, f32::max);
        let avail = ui.available_width() - 2.0 * PAGE_GAP;
        if self.fit_width {
            self.zoom = (avail / (max_w * PT_TO_UI)).clamp(0.1, 8.0);
        }
        // Ctrl + mouse wheel zoom.
        if ui.rect_contains_pointer(ui.max_rect()) {
            let dz = ui.input(|i| i.zoom_delta());
            if (dz - 1.0).abs() > f32::EPSILON {
                self.fit_width = false;
                self.zoom = (self.zoom * dz).clamp(0.1, 8.0);
            }
        }
        let scale = self.zoom * PT_TO_UI;
        let ppp = ui.ctx().pixels_per_point();

        // Vertical layout of all pages.
        let mut tops = Vec::with_capacity(self.sizes.len());
        let mut y = PAGE_GAP;
        for s in &self.sizes {
            tops.push(y);
            y += s.y * scale + PAGE_GAP;
        }
        let total = Vec2::new((max_w * scale + 2.0 * PAGE_GAP).max(avail), y);

        let mut scroll = egui::ScrollArea::both()
            .id_salt("pdf-scroll")
            .auto_shrink([false, false]);
        if let Some(p) = self.scroll_to_page.take() {
            scroll = scroll.vertical_scroll_offset(tops[p] - PAGE_GAP);
        }
        let mut wanted: Vec<(usize, u32)> = Vec::new();
        let mut current = self.current_page;
        scroll.show_viewport(ui, |ui, viewport| {
            let (rect, _resp) = ui.allocate_exact_size(total, Sense::hover());
            let painter = ui.painter_at(rect);
            let mut best_overlap = 0.0;
            for (i, size) in self.sizes.iter().enumerate() {
                let w = size.x * scale;
                let h = size.y * scale;
                let x = rect.left() + (total.x - w) / 2.0;
                let page_rect =
                    Rect::from_min_size(egui::pos2(x, rect.top() + tops[i]), Vec2::new(w, h));
                let local = page_rect.translate(-rect.min.to_vec2());
                let overlap = local.intersect(viewport).height().max(0.0);
                if overlap > best_overlap {
                    best_overlap = overlap;
                    current = i;
                }
                // Render pages in or near the viewport.
                let near = viewport.expand2(Vec2::new(0.0, viewport.height()));
                if !local.intersects(near) {
                    continue;
                }
                painter.rect_filled(
                    page_rect.translate(Vec2::new(2.0, 3.0)),
                    0.0,
                    Color32::from_black_alpha(60),
                );
                painter.rect_filled(page_rect, 0.0, Color32::WHITE);
                // Bucket widths so tiny resizes don't trigger re-renders.
                let target = ((w * ppp) / 32.0).round().max(1.0) as u32 * 32;
                match self.textures.get(&i) {
                    Some(t) => {
                        painter.image(
                            t.texture.id(),
                            page_rect,
                            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        if t.width_px != target || t.generation != self.loaded_generation {
                            wanted.push((i, target));
                        }
                    }
                    None => wanted.push((i, target)),
                }
            }
        });
        self.current_page = current;
        for (page, w) in wanted {
            self.request(page, w);
        }
        // Free textures far away from the viewport.
        let keep = current.saturating_sub(8)..=current + 8;
        self.textures.retain(|p, _| keep.contains(p));
    }
}

#[cfg(any(feature = "pdf-dynamic", feature = "pdf-static"))]
mod backend {
    use super::*;
    use pdfium_render::prelude::*;

    fn bind() -> Result<Pdfium, String> {
        #[cfg(feature = "pdf-static")]
        {
            Pdfium::bind_to_statically_linked_library()
                .map(Pdfium::new)
                .map_err(|e| format!("PDFium: {e}"))
        }
        #[cfg(not(feature = "pdf-static"))]
        {
            let mut tried = Vec::new();
            let mut dirs = Vec::new();
            #[cfg(libretex_embedded_pdfium)]
            match embedded::extract() {
                Ok(d) => dirs.push(d),
                Err(e) => tried.push(format!("embedded copy ({e})")),
            }
            if let Some(d) = std::env::current_exe()
                .ok()
                .and_then(|e| e.parent().map(|p| p.to_path_buf()))
            {
                dirs.push(d);
            }
            dirs.push(PathBuf::from("."));
            for d in dirs {
                let lib = Pdfium::pdfium_platform_library_name_at_path(&d);
                match Pdfium::bind_to_library(&lib) {
                    Ok(b) => return Ok(Pdfium::new(b)),
                    Err(_) => tried.push(lib.display().to_string()),
                }
            }
            Pdfium::bind_to_system_library()
                .map(Pdfium::new)
                .map_err(|_| {
                    format!(
                        "PDFium library not found (looked for {}). Place the PDFium \
                         library next to the executable, or build with the `pdf-static` feature.",
                        tried.join(", ")
                    )
                })
        }
    }

    /// A PDFium library compiled into the executable (see build.rs). It is
    /// written once to the cache folder and loaded from there, so the
    /// program stays a single file without needing a static PDFium build.
    #[cfg(libretex_embedded_pdfium)]
    mod embedded {
        use std::hash::{Hash, Hasher};
        use std::path::PathBuf;

        static BYTES: &[u8] = include_bytes!(env!("LIBRETEX_PDFIUM_PATH"));

        pub fn extract() -> std::io::Result<PathBuf> {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            BYTES.hash(&mut h);
            let dir = libretex_core::settings::Settings::cache_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("pdfium")
                .join(format!("{:016x}", h.finish()));
            let target = pdfium_render::prelude::Pdfium::pdfium_platform_library_name_at_path(&dir);
            let up_to_date =
                std::fs::metadata(&target).is_ok_and(|m| m.len() == BYTES.len() as u64);
            if !up_to_date {
                std::fs::create_dir_all(&dir)?;
                let tmp = dir.join(format!("pdfium.{}.tmp", std::process::id()));
                std::fs::write(&tmp, BYTES)?;
                if let Err(e) = std::fs::rename(&tmp, &target) {
                    let _ = std::fs::remove_file(&tmp);
                    // Another instance may have won the race.
                    if !target.exists() {
                        return Err(e);
                    }
                }
            }
            Ok(dir)
        }
    }

    pub(super) fn spawn(
        ctx: egui::Context,
    ) -> Result<(Sender<Request>, Receiver<Response>), String> {
        let (req_tx, req_rx) = channel::<Request>();
        let (resp_tx, resp_rx) = channel::<Response>();
        let (ready_tx, ready_rx) = channel::<Result<(), String>>();
        std::thread::Builder::new()
            .name("pdf-render".into())
            .spawn(move || {
                let pdfium: &'static Pdfium = match bind() {
                    Ok(p) => {
                        let _ = ready_tx.send(Ok(()));
                        Box::leak(Box::new(p))
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let mut doc: Option<(u64, PdfDocument<'static>)> = None;
                while let Ok(first) = req_rx.recv() {
                    // Drain: keep only the newest Load and the renders after it.
                    let mut batch = vec![first];
                    while let Ok(r) = req_rx.try_recv() {
                        batch.push(r);
                    }
                    if let Some(last_load) = batch
                        .iter()
                        .rposition(|r| matches!(r, Request::Load { .. }))
                    {
                        batch.drain(..last_load);
                    }
                    for r in batch {
                        match r {
                            Request::Load { generation, bytes } => {
                                doc = None;
                                match pdfium.load_pdf_from_byte_vec(bytes, None) {
                                    Ok(d) => {
                                        let sizes = d
                                            .pages()
                                            .iter()
                                            .map(|p| Vec2::new(p.width().value, p.height().value))
                                            .collect();
                                        doc = Some((generation, d));
                                        let _ =
                                            resp_tx.send(Response::Loaded { generation, sizes });
                                    }
                                    Err(e) => {
                                        let _ = resp_tx.send(Response::Failed {
                                            generation,
                                            error: e.to_string(),
                                        });
                                    }
                                }
                            }
                            Request::Render {
                                generation,
                                page,
                                width_px,
                            } => {
                                let Some((g, d)) = &doc else { continue };
                                if *g != generation {
                                    continue;
                                }
                                let Ok(p) = d.pages().get(page as PdfPageIndex) else {
                                    continue;
                                };
                                let config = PdfRenderConfig::new()
                                    .set_target_width(width_px as Pixels)
                                    .render_form_data(true)
                                    .render_annotations(true);
                                if let Ok(bitmap) = p.render_with_config(&config) {
                                    let w = bitmap.width() as usize;
                                    let h = bitmap.height() as usize;
                                    let rgba = bitmap.as_rgba_bytes();
                                    let image = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                                    let _ = resp_tx.send(Response::Rendered {
                                        generation,
                                        page,
                                        width_px,
                                        image,
                                    });
                                }
                            }
                        }
                        ctx.request_repaint();
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok((req_tx, resp_rx)),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("PDF renderer failed to start".into()),
        }
    }
}
