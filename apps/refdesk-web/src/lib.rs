//! The web shell: the shared board widget over a memory document.
//!
//! `?store=memory` in effect: dropped pictures live in RAM only, nothing
//! persists yet. Importing files by handle (IndexedDB) and OPFS thumbnails
//! come next; this shell exists to prove core/canvas/ui run in a browser.

use refdesk_core::document::Document;
use refdesk_core::{AssetKind, Assets, Item, Picture, Pt, Shape, View, bounds};
use refdesk_ui::BoardSource;
#[cfg(target_arch = "wasm32")]
use refdesk_ui::{BoardWidget, Surface};
use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
    sync::{Arc, Mutex, PoisonError},
};

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Picture bytes by asset key, in memory only.
#[derive(Default)]
struct MemoryAssets {
    files: Mutex<HashMap<String, Vec<u8>>>,
}

impl Assets for MemoryAssets {
    fn bytes(&self, _kind: AssetKind, key: &str) -> anyhow::Result<Vec<u8>> {
        lock(&self.files)
            .get(key)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("no such picture: {key}"))
    }
}

struct MemoryBoard {
    doc: Document,
    assets: Arc<MemoryAssets>,
    selection: Vec<u64>,
    /// Items before the current drag, restored on cancel.
    drag_snapshot: Option<Arc<Vec<Item>>>,
    counter: u64,
    screen: Pt,
}

impl MemoryBoard {
    fn new() -> Self {
        Self {
            doc: Document::empty(),
            assets: Arc::new(MemoryAssets::default()),
            selection: vec![],
            drag_snapshot: None,
            counter: 0,
            screen: [1100., 740.],
        }
    }

    fn add_image(&mut self, name: &str, bytes: Vec<u8>) -> anyhow::Result<u64> {
        let dims = image::ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|e| anyhow::anyhow!("not a picture: {e}"))?
            .into_dimensions()
            .map_err(|e| anyhow::anyhow!("not a picture: {e}"))?;
        let ext = safe_ext(name).unwrap_or_else(|| sniff_ext(&bytes).to_string());
        self.counter += 1;
        let key = format!("img-{}.{}", self.counter, ext);
        lock(&self.assets.files).insert(key.clone(), bytes);
        let dims: [u32; 2] = [dims.0, dims.1];
        let [w, h] = dims.map(f64::from);
        let scale: f64 = (480. / w.max(1.)).min(1.);
        let [cx, cy] = self.doc.view.center;
        let bounds = [
            cx - w * scale / 2.,
            cy - h * scale / 2.,
            w * scale,
            h * scale,
        ];
        let id = self.doc.next;
        self.doc.next += 1;
        let item = Item::new(
            id,
            Shape::Image(Picture {
                asset: key,
                name: name.to_string(),
                pixels: Some(dims),
                ..Picture::default()
            }),
            bounds,
            "#ffffff",
            1.,
        );
        self.doc.items_mut().push(item);
        self.selection = vec![id];
        Ok(id)
    }
}

fn safe_ext(name: &str) -> Option<String> {
    let ext = name.rsplit('.').next()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" => Some(ext),
        _ => None,
    }
}

fn sniff_ext(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if bytes.starts_with(b"RIFF") {
        "webp"
    } else if bytes.starts_with(b"BM") {
        "bmp"
    } else {
        "jpg"
    }
}

impl BoardSource for MemoryBoard {
    fn items(&self) -> &Arc<Vec<Item>> {
        &self.doc.items
    }
    fn view(&self) -> View {
        self.doc.view
    }
    fn set_view(&mut self, view: View) {
        self.doc.view = view;
    }
    fn background(&self) -> Option<String> {
        self.doc.background.clone()
    }
    fn selection(&self) -> &[u64] {
        &self.selection
    }
    fn select(&mut self, id: Option<u64>, toggle: bool) {
        match id {
            None => self.selection.clear(),
            Some(id) if toggle => {
                if let Some(n) = self.selection.iter().position(|&i| i == id) {
                    self.selection.remove(n);
                } else {
                    self.selection.push(id);
                }
            }
            Some(id) => self.selection = vec![id],
        }
    }
    fn begin_drag(&mut self) {
        if self.drag_snapshot.is_none() {
            self.drag_snapshot = Some(self.doc.items.clone());
        }
    }
    fn drag_items(&mut self, dx: f64, dy: f64) {
        let selected: HashSet<u64> = self.selection.iter().copied().collect();
        for item in self.doc.items_mut() {
            if selected.contains(&item.id) {
                item.move_by(dx, dy);
            }
        }
    }
    fn end_drag(&mut self, commit: bool) {
        if !commit && let Some(before) = self.drag_snapshot.take() {
            self.doc.items = before;
        }
        self.drag_snapshot = None;
    }
    fn fit(&mut self) {
        if let Some(region) = self.area() {
            self.doc.view = View::fit(region, self.screen, 48.);
        }
    }
    fn focus_item(&mut self, id: u64) {
        if let Some(item) = self.doc.items.iter().find(|i| i.id == id) {
            self.doc.view = View::fit(item.outline(), self.screen, 48.);
            self.selection = vec![id];
        }
    }
    fn set_screen_size(&mut self, size: Pt) {
        self.screen = size;
    }
}

impl MemoryBoard {
    fn area(&self) -> Option<refdesk_core::Rect> {
        bounds(
            self.doc
                .items
                .iter()
                .filter(|i| !i.hidden)
                .map(Item::ink_bounds),
        )
    }
}

#[cfg(target_arch = "wasm32")]
struct WebApp {
    board: MemoryBoard,
    widget: BoardWidget,
    pending: Arc<Mutex<Vec<(String, Vec<u8>)>>>,
    ctx: egui::Context,
    error: Option<String>,
}

#[cfg(target_arch = "wasm32")]
impl WebApp {
    fn new(ctx: egui::Context) -> Self {
        Self {
            board: MemoryBoard::new(),
            widget: BoardWidget::new(),
            pending: Arc::new(Mutex::new(vec![])),
            ctx,
            error: None,
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl eframe::App for WebApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Drain imports finished by drop handlers.
        let pending: Vec<_> = std::mem::take(&mut *lock(&self.pending));
        for (name, bytes) in pending {
            let was_empty = self.board.doc.items.is_empty();
            match self.board.add_image(&name, bytes) {
                Ok(_) => {
                    if was_empty {
                        self.board.fit();
                    }
                }
                Err(e) => self.error = Some(format!("{e:#}")),
            }
        }

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "{} items · zoom {:.0}% · drop pictures anywhere",
                    self.board.doc.items.len(),
                    self.board.doc.view.zoom * 100.
                ));
                if let Some(error) = &self.error {
                    ui.separator();
                    ui.label(egui::RichText::new(error).color(egui::Color32::LIGHT_RED));
                }
            });
        });

        #[cfg(target_arch = "wasm32")]
        {
            let dropped: Vec<_> = ui.input(|i| i.raw.dropped_files.clone());
            for file in dropped {
                let pending = self.pending.clone();
                let ctx = self.ctx.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    let name = file
                        .path()
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "image".into());
                    if let Ok(bytes) = file.bytes_async().await {
                        lock(&pending).push((name, bytes));
                        ctx.request_repaint();
                    }
                });
            }
        }

        egui::CentralPanel::default().show(ui, |ui| {
            let surface = frame.wgpu_render_state().map(|state| Surface {
                device: state.device.clone(),
                queue: state.queue.clone(),
                format: state.target_format,
            });
            let assets: Arc<dyn Assets> = self.board.assets.clone();
            self.widget.show(ui, &mut self.board, surface, assets);
        });
    }
}

/// Trunk's injected loader initializes the module and runs this start
/// function; it finds the canvas trunk's page declares.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
async fn start() {
    use wasm_bindgen::JsCast;
    eframe::WebLogger::init(log::LevelFilter::Info).ok();
    console_error_panic_hook();
    let document = web_sys::window()
        .and_then(|w| w.document())
        .expect("page has a document");
    let canvas = document
        .get_element_by_id("refdesk_canvas")
        .and_then(|el| el.dyn_into::<web_sys::HtmlCanvasElement>().ok())
        .expect("page has a #refdesk_canvas");
    let runner = eframe::WebRunner::new();
    if let Err(e) = runner
        .start(
            canvas,
            eframe::WebOptions::default(),
            Box::new(|cc| Ok(Box::new(WebApp::new(cc.egui_ctx.clone())))),
        )
        .await
    {
        log::error!("failed to start refdesk-web: {e:?}");
    }
    // The runner owns the canvas from here; forgetting it leaks the runner
    // handle but keeps the app alive for the page's lifetime, which is the
    // whole session. Dropping it would stop the app.
    std::mem::forget(runner);
}

#[cfg(target_arch = "wasm32")]
fn console_error_panic_hook() {
    console_error_panic_hook::set_once();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(4, 3, image::Rgba([255, 0, 0, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn dropped_picture_becomes_an_item_and_drag_cancel_reverts() {
        let mut board = MemoryBoard::new();
        let bytes = png_bytes();
        let id = board.add_image("red.png", bytes.clone()).unwrap();
        assert_eq!(board.doc.items.len(), 1);
        let stored = board
            .assets
            .bytes(AssetKind::Image, &board.doc.items[0].asset().unwrap().1)
            .unwrap();
        assert_eq!(stored, bytes);

        let before = board.doc.items[0].bounds;
        board.select(Some(id), false);
        board.begin_drag();
        board.drag_items(10., 20.);
        assert_ne!(board.doc.items[0].bounds, before);
        board.end_drag(false);
        assert_eq!(board.doc.items[0].bounds, before);
    }
}
