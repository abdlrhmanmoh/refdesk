//! The shared board widget: draws the canvas and turns pointer gestures
//! into intents on a [`BoardSource`].
//!
//! Both shells drive it the same way: the desktop app adapts the engine
//! `Board` (fs saves, undo patches), the web app adapts a plain document
//! with in-memory assets. This crate knows no storage, no files and no
//! windowing library beyond egui; shells hand it the wgpu surface pieces
//! from their frame and tell it where drops and keyboard shortcuts live.

use refdesk_canvas::{Canvas, Frame, Options};
use refdesk_core::{Assets, Item, Pt, View};
use std::sync::{Arc, Mutex, PoisonError};

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the widget needs from a board to draw and gesture.
pub trait BoardSource {
    fn items(&self) -> &Arc<Vec<Item>>;
    fn view(&self) -> View;
    fn set_view(&mut self, view: View);
    fn background(&self) -> Option<String>;
    fn selection(&self) -> &[u64];
    fn select(&mut self, id: Option<u64>, extend: bool);
    /// Start a drag gesture. Pairs with [`end_drag`](Self::end_drag).
    fn begin_drag(&mut self);
    fn drag_items(&mut self, dx: f64, dy: f64);
    /// `commit` false cancels (Escape, or a click that never moved).
    fn end_drag(&mut self, commit: bool);
    fn fit(&mut self);
    fn focus_item(&mut self, id: u64);
    /// The board area's size in logical pixels, for fit/framing math.
    fn set_screen_size(&mut self, size: Pt);
    /// The view settled after a pan or double-click; persist it if wanted.
    fn on_view_settled(&mut self) {}
}

/// The wgpu pieces a shell extracts from its frame each frame.
pub struct Surface {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub format: wgpu::TextureFormat,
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

pub struct BoardWidget {
    canvas: Arc<Mutex<Option<Canvas>>>,
    paint: Arc<Mutex<Paint>>,
    assets: Option<Arc<dyn Assets>>,
    drag: Option<Drag>,
}

impl Default for BoardWidget {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardWidget {
    pub fn new() -> Self {
        Self {
            canvas: Arc::new(Mutex::new(None)),
            paint: Arc::new(Mutex::new(Paint {
                view: View::new(),
                size: [1, 1],
                scale: 1.,
                background: None,
            })),
            assets: None,
            drag: None,
        }
    }

    /// Draw the board into the whole rect `ui` offers and handle its
    /// pointer gestures. Keyboard shortcuts and file drops stay with the
    /// shell, which knows its board's undo and import paths.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        source: &mut dyn BoardSource,
        surface: Option<Surface>,
        assets: Arc<dyn Assets>,
    ) {
        let ctx = ui.ctx().clone();
        let rect = ui.available_rect_before_wrap();
        let size = [f64::from(rect.width()), f64::from(rect.height())];
        let scale = ctx.pixels_per_point();
        source.set_screen_size(size);

        let assets_changed = !self
            .assets
            .as_ref()
            .is_some_and(|a| Arc::ptr_eq(a, &assets));
        if assets_changed {
            self.assets = Some(assets.clone());
            if let Some(canvas) = lock(&self.canvas).as_mut() {
                canvas.set_assets(assets.clone());
            }
        }
        if lock(&self.canvas).is_none()
            && let Some(surface) = surface
        {
            let wake_ctx = ctx.clone();
            let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || wake_ctx.request_repaint());
            *lock(&self.canvas) = Some(Canvas::new(
                &surface.device,
                &surface.queue,
                surface.format,
                assets,
                wake,
                Options::default(),
            ));
        }
        if let Some(canvas) = lock(&self.canvas).as_mut() {
            canvas.set_items(source.items());
        }
        {
            let mut paint = lock(&self.paint);
            paint.view = source.view();
            paint.size = [
                (size[0] as f32 * scale).round().max(1.) as u32,
                (size[1] as f32 * scale).round().max(1.) as u32,
            ];
            paint.scale = scale;
            paint.background = source.background();
        }

        let response = ui.allocate_response(rect.size(), egui::Sense::click_and_drag());
        let to_world = |view: View, pos: egui::Pos2| {
            view.world(
                [f64::from(pos.x - rect.min.x), f64::from(pos.y - rect.min.y)],
                size,
            )
        };

        if let Some(pos) = response.hover_pos()
            && let Some(factor) = ui
                .input(|i| (i.zoom_delta() != 1.).then_some(f64::from(i.zoom_delta())))
                .or_else(|| {
                    let y = f64::from(ui.input(|i| i.smooth_scroll_delta.y));
                    (y != 0.).then(|| (y * 0.002).exp())
                })
        {
            let local = [f64::from(pos.x - rect.min.x), f64::from(pos.y - rect.min.y)];
            let mut view = source.view();
            let anchor = view.world(local, size);
            view.zoom = (view.zoom * factor).clamp(1e-4, 1e4);
            view.center = [
                anchor[0] - (local[0] - size[0] / 2.) / view.zoom,
                anchor[1] - (local[1] - size[1] / 2.) / view.zoom,
            ];
            source.set_view(view);
        }

        if response.drag_started() {
            let pos = response.interact_pointer_pos().unwrap_or_default();
            let middle = response.dragged_by(egui::PointerButton::Middle)
                || response.dragged_by(egui::PointerButton::Secondary);
            let hit_id = (!middle)
                .then(|| hit(source, to_world(source.view(), pos)))
                .flatten();
            match hit_id {
                Some(id) => {
                    source.select(Some(id), ui.input(|i| i.modifiers.shift));
                    source.begin_drag();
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
                    let zoom = source.view().zoom;
                    let d = [
                        f64::from(pos.x - last.x) / zoom,
                        f64::from(pos.y - last.y) / zoom,
                    ];
                    if d != [0., 0.] {
                        *moved = true;
                        source.drag_items(d[0], d[1]);
                        *last = pos;
                    }
                }
                Some(Drag::Pan { last }) => {
                    let zoom = source.view().zoom;
                    let mut view = source.view();
                    view.center[0] -= f64::from(pos.x - last.x) / zoom;
                    view.center[1] -= f64::from(pos.y - last.y) / zoom;
                    source.set_view(view);
                    *last = pos;
                }
                None => {}
            }
        }
        if response.drag_stopped() {
            match self.drag.take() {
                Some(Drag::Items { moved, .. }) => source.end_drag(moved),
                Some(Drag::Pan { .. }) => source.on_view_settled(),
                None => {}
            }
        }
        if response.double_clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            match hit(source, to_world(source.view(), pos)) {
                Some(id) => source.focus_item(id),
                None => source.fit(),
            }
            source.on_view_settled();
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if matches!(self.drag, Some(Drag::Items { .. })) {
                source.end_drag(false);
            }
            self.drag = None;
        }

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
    }
}

fn hit(source: &dyn BoardSource, world: [f64; 2]) -> Option<u64> {
    source.items().iter().rev().find_map(|item| {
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
