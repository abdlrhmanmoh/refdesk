//! The page: the shared board widget over the board in memory.

use crate::memory::{MemoryBoard, lock};
use refdesk_core::{Assets, Edit};
use refdesk_ui::{BoardSource, BoardWidget, Command, Surface, commands};
use std::sync::{Arc, Mutex};

struct WebApp {
    board: MemoryBoard,
    widget: BoardWidget,
    pending: Arc<Mutex<Vec<(String, Vec<u8>)>>>,
    ctx: egui::Context,
    error: Option<String>,
}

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
            for command in commands(ui.ctx(), false) {
                if self.widget.command(&mut self.board, command) == Some(Command::Delete) {
                    let gone = self.board.selection.clone();
                    self.board.apply(Edit::Remove(gone));
                }
            }
            self.widget.show(ui, &mut self.board, surface, assets);
        });
    }
}

/// Trunk's injected loader initializes the module and runs this start
/// function; it finds the canvas trunk's page declares.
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

fn console_error_panic_hook() {
    console_error_panic_hook::set_once();
}
