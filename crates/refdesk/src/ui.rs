//! The board window: the engine board drawn by `refdesk-canvas`, with
//! pan, zoom, selection, dragging, drops and the live MCP server attached.
//!
//! Deliberately small for now: no pen tool, note editing, comments panel or
//! figure posing in the window yet (all reachable through MCP ops).

use crate::host::BoardHost;
use crate::open_board;
use anyhow::Result;
use refdesk_canvas::{Canvas, Frame, Options};
use refdesk_core::View;
use refdesk_engine::{assets, board::Board, data_dir};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Paint {
    view: View,
    size: [u32; 2],
    scale: f32,
    background: Option<String>,
}

struct BoardCallback {
    canvas: Arc<Mutex<Option<Canvas>>>,
    paint: Arc<Mutex<Paint>>,
}

impl egui_wgpu::CallbackTrait for BoardCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        _callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let paint = lock(&self.paint);
        if let Some(canvas) = lock(&self.canvas).as_mut() {
            let mut frame = Frame::new(paint.view, paint.size, paint.scale);
            frame.background = paint.background.as_deref();
            canvas.prepare(encoder, &frame);
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _callback_resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(canvas) = lock(&self.canvas).as_mut() {
            canvas.paint(pass);
        }
    }
}

enum Drag {
    Pan { last: egui::Pos2 },
    Items { last: egui::Pos2, moved: bool },
}

pub struct BoardApp {
    board: Arc<Mutex<Board>>,
    say: Arc<Mutex<String>>,
    canvas: Arc<Mutex<Option<Canvas>>>,
    paint: Arc<Mutex<Paint>>,
    drag: Option<Drag>,
    error: Option<String>,
    _server: Option<refdesk_mcp::Server>,
}

impl BoardApp {
    pub fn new(board: Board) -> Self {
        let say = Arc::new(Mutex::new(String::new()));
        let shared = Arc::new(Mutex::new(board));
        let host = Arc::new(BoardHost {
            board: shared.clone(),
            say: say.clone(),
        });
        let mut server = refdesk_mcp::Server::new(host);
        let socket = data_dir().join("ipc").join("live.sock");
        if let Err(e) = server.listen_socket(&socket) {
            eprintln!("MCP socket: {e:#}");
        }
        let mut server = Some(server);
        Self {
            board: shared,
            say,
            canvas: Arc::new(Mutex::new(None)),
            paint: Arc::new(Mutex::new(Paint {
                view: View::new(),
                size: [1, 1],
                scale: 1.,
                background: None,
            })),
            drag: None,
            error: None,
            _server: server.take(),
        }
    }

    fn fail(&mut self, e: anyhow::Error) {
        self.error = Some(format!("{e:#}"));
    }

    fn reopen(&mut self, path: PathBuf) {
        match open_board(&path) {
            Ok(fresh) => {
                let assets: Arc<dyn refdesk_core::Assets> = Arc::new(fresh.storage.clone());
                *lock(&self.board) = fresh;
                if let Some(canvas) = lock(&self.canvas).as_mut() {
                    canvas.set_assets(assets);
                }
                self.error = None;
            }
            Err(e) => self.fail(e),
        }
    }
}

fn hit(board: &Board, world: [f64; 2]) -> Option<u64> {
    board.doc.items.iter().rev().find_map(|item| {
        if item.hidden {
            return None;
        }
        let [cx, cy] = item.center();
        let (sin, cos) = item.rot.to_radians().sin_cos();
        let dx = world[0] - cx;
        let dy = world[1] - cy;
        let local = [dx * cos + dy * sin, -dx * sin + dy * cos];
        let [_, _, w, h] = item.bounds;
        (local[0].abs() <= w / 2. && local[1].abs() <= h / 2.).then_some(item.id)
    })
}

impl eframe::App for BoardApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let mut rect = egui::Rect::ZERO;

        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Open…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Boards", &["refdesk", "pur"])
                        .pick_file()
                {
                    self.reopen(path);
                }
                let mut board = lock(&self.board);
                if ui
                    .add_enabled(board.can_undo(), egui::Button::new("Undo"))
                    .clicked()
                {
                    if let Err(e) = board.history(false) {
                        drop(board);
                        self.fail(e);
                        return;
                    }
                }
                if ui
                    .add_enabled(board.can_redo(), egui::Button::new("Redo"))
                    .clicked()
                {
                    if let Err(e) = board.history(true) {
                        drop(board);
                        self.fail(e);
                        return;
                    }
                }
                if ui.button("Fit").clicked() {
                    let _ = board.focus(None);
                    let _ = board.save();
                }
                ui.label(
                    board
                        .root
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
            });
        });

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                let board = lock(&self.board);
                ui.label(format!(
                    "{} items · rev {} · zoom {:.0}%",
                    board.doc.items.len(),
                    board.doc.revision,
                    board.doc.view.zoom * 100.
                ));
                drop(board);
                let said = lock(&self.say).clone();
                if !said.is_empty() {
                    ui.separator();
                    ui.label(said);
                }
                if let Some(error) = &self.error {
                    ui.separator();
                    ui.label(egui::RichText::new(error).color(egui::Color32::LIGHT_RED));
                }
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            rect = ui.available_rect_before_wrap();
            let size = [rect.width() as f64, rect.height() as f64];
            let scale = ctx.pixels_per_point() as f32;

            let mut board = lock(&self.board);
            board.screen = size;

            // Create the canvas on first frame, when the wgpu device exists.
            if lock(&self.canvas).is_none()
                && let Some(state) = frame.wgpu_render_state()
            {
                let wake_ctx = ctx.clone();
                let wake: Arc<dyn Fn() + Send + Sync> =
                    Arc::new(move || wake_ctx.request_repaint());
                let assets: Arc<dyn refdesk_core::Assets> = Arc::new(board.storage.clone());
                *lock(&self.canvas) = Some(Canvas::new(
                    &state.device,
                    &state.queue,
                    state.target_format,
                    assets,
                    wake,
                    Options::default(),
                ));
            }
            if let Some(canvas) = lock(&self.canvas).as_mut() {
                canvas.set_items(&board.doc.items);
            }
            {
                let mut paint = lock(&self.paint);
                paint.view = board.doc.view;
                paint.size = [
                    (size[0] as f32 * scale).round().max(1.) as u32,
                    (size[1] as f32 * scale).round().max(1.) as u32,
                ];
                paint.scale = scale;
                paint.background = board.doc.background.clone();
            }

            // Pointer handling in board coordinates.
            let response = ui.allocate_response(rect.size(), egui::Sense::click_and_drag());
            let to_world = |view: View, pos: egui::Pos2| {
                view.world(
                    [(pos.x - rect.min.x) as f64, (pos.y - rect.min.y) as f64],
                    size,
                )
            };
            let zoom_at = |board: &mut Board, cursor: egui::Pos2, factor: f64| {
                if !(factor > 0. && factor.is_finite()) {
                    return;
                }
                let local = [
                    (cursor.x - rect.min.x) as f64,
                    (cursor.y - rect.min.y) as f64,
                ];
                let anchor = board.doc.view.world(local, size);
                let zoom = (board.doc.view.zoom * factor).clamp(1e-4, 1e4);
                board.doc.view.zoom = zoom;
                board.doc.view.center = [
                    anchor[0] - (local[0] - size[0] / 2.) / zoom,
                    anchor[1] - (local[1] - size[1] / 2.) / zoom,
                ];
            };

            if let Some(pos) = response.hover_pos()
                && let Some(factor) = ui
                    .input(|i| (i.zoom_delta() != 1.).then_some(f64::from(i.zoom_delta())))
                    .or_else(|| {
                        let y = f64::from(ui.input(|i| i.smooth_scroll_delta.y));
                        (y != 0.).then(|| (y * 0.002).exp())
                    })
            {
                zoom_at(&mut board, pos, factor);
            }

            if response.drag_started() {
                let pos = response.interact_pointer_pos().unwrap_or_default();
                let middle = response.dragged_by(egui::PointerButton::Middle)
                    || response.dragged_by(egui::PointerButton::Secondary);
                match (!middle)
                    .then(|| hit(&board, to_world(board.doc.view, pos)))
                    .flatten()
                {
                    Some(id) => {
                        if !ui.input(|i| i.modifiers.shift) {
                            board.selection = vec![id];
                        } else if !board.selection.contains(&id) {
                            board.selection.push(id);
                        }
                        board.begin();
                        self.drag = Some(Drag::Items {
                            last: pos,
                            moved: false,
                        });
                    }
                    None => {
                        self.drag = Some(Drag::Pan { last: pos });
                    }
                }
            }
            if response.dragged() {
                let pos = response.interact_pointer_pos().unwrap_or_default();
                match &mut self.drag {
                    Some(Drag::Items { last, moved }) => {
                        let d = [
                            (pos.x - last.x) as f64 / board.doc.view.zoom,
                            (pos.y - last.y) as f64 / board.doc.view.zoom,
                        ];
                        if d != [0., 0.] {
                            *moved = true;
                            let selected: HashSet<u64> = board.selection.iter().copied().collect();
                            for item in board.doc.items_mut() {
                                if selected.contains(&item.id) {
                                    item.bounds[0] += d[0];
                                    item.bounds[1] += d[1];
                                }
                            }
                            *last = pos;
                        }
                    }
                    Some(Drag::Pan { last }) => {
                        board.doc.view.center[0] -= (pos.x - last.x) as f64 / board.doc.view.zoom;
                        board.doc.view.center[1] -= (pos.y - last.y) as f64 / board.doc.view.zoom;
                        *last = pos;
                    }
                    None => {}
                }
            }
            if response.drag_stopped() {
                match self.drag.take() {
                    Some(Drag::Items { moved, .. }) => {
                        let result = if moved {
                            board.commit().map(|_| ())
                        } else {
                            board.cancel();
                            Ok(())
                        };
                        if let Err(e) = result {
                            self.error = Some(format!("{e:#}"));
                        }
                    }
                    Some(Drag::Pan { .. }) => {
                        if let Err(e) = board.save() {
                            self.error = Some(format!("{e:#}"));
                        }
                    }
                    None => {}
                }
            }
            if response.double_clicked() {
                if let Some(pos) = response.interact_pointer_pos() {
                    match hit(&board, to_world(board.doc.view, pos)) {
                        Some(id) => {
                            let _ = board.focus(Some(id));
                        }
                        None => {
                            let _ = board.focus(None);
                        }
                    }
                    let _ = board.save();
                }
            }

            // Keyboard shortcuts.
            let keys = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::Z) && i.modifiers.command,
                    i.key_pressed(egui::Key::Y) && i.modifiers.command,
                    i.key_pressed(egui::Key::Z) && i.modifiers.command && i.modifiers.shift,
                    i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace),
                    i.key_pressed(egui::Key::S) && i.modifiers.command,
                    i.key_pressed(egui::Key::F),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            let result: Result<()> = (|| {
                if keys.6 {
                    board.cancel();
                    self.drag = None;
                } else if keys.0 && !keys.2 {
                    board.history(false)?;
                } else if keys.1 || keys.2 {
                    board.history(true)?;
                } else if keys.3 && !board.selection.is_empty() {
                    let selected: HashSet<u64> = board.selection.iter().copied().collect();
                    board.change(|items| {
                        items.retain(|it| !selected.contains(&it.id));
                        Ok(())
                    })?;
                    board.selection.clear();
                } else if keys.4 {
                    board.save()?;
                } else if keys.5 {
                    board.focus(None)?;
                }
                Ok(())
            })();
            if let Err(e) = result {
                drop(board);
                self.fail(e);
                return;
            }

            // Import dropped files at the view centre.
            let dropped: Vec<PathBuf> = ui.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .filter_map(|f| {
                        (!f.path().as_os_str().is_empty()).then(|| f.path().to_path_buf())
                    })
                    .collect()
            });
            for path in dropped {
                let at = board.doc.view.center;
                match assets::import(&board.storage, &path, None)
                    .and_then(|items| board.add_new(items, Some(at)))
                {
                    Ok(_) => {}
                    Err(e) => {
                        drop(board);
                        self.fail(e);
                        return;
                    }
                }
            }
            drop(board);

            ui.painter().add(egui::epaint::Shape::Callback(
                egui_wgpu::Callback::new_paint_callback(
                    rect,
                    BoardCallback {
                        canvas: self.canvas.clone(),
                        paint: self.paint.clone(),
                    },
                ),
            ));
            if let Some(canvas) = lock(&self.canvas).as_ref()
                && (canvas.busy() || canvas.needs_repaint())
            {
                ctx.request_repaint();
            }
        });
        let _ = rect;
    }
}
