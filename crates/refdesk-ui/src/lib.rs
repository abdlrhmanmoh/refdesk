//! The shared board widget: draws the canvas and turns pointer gestures
//! into intents on a [`BoardSource`].
//!
//! Both shells drive it the same way: the desktop app adapts the engine
//! `Board` (fs saves, undo patches), the web app adapts a plain document
//! with in-memory assets. This crate knows no storage, no files and no
//! windowing library beyond egui; shells hand it the wgpu surface pieces
//! from their frame and tell it where drops and keyboard shortcuts live.

use refdesk_canvas::{Canvas, Frame, Options};
use refdesk_core::{Assets, CORAL, Item, Pt, Shape, View};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex, PoisonError},
};

/// Selection outline: line width and distance from the item, in logical pixels.
const OUTLINE: f64 = 2.;
const GAP: f64 = 4.;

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
    /// Select only `id`, or with `toggle` add it to the selection or take it
    /// out. None clears the selection.
    fn select(&mut self, id: Option<u64>, toggle: bool);
    /// Start a drag gesture. Pairs with [`end_drag`](Self::end_drag).
    fn begin_drag(&mut self);
    /// Move the selected items, in board units.
    fn drag_items(&mut self, dx: f64, dy: f64);
    /// `commit` false cancels (Escape).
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
    /// Drawn above the board, around the selected items.
    outlines: Vec<Item>,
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
            frame.top = &paint.outlines;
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

/// A drag that never moves is a slow click: egui stops calling it a click
/// when the button is held long enough.
enum Drag {
    Pan {
        last: egui::Pos2,
        click: bool,
    },
    Items {
        id: u64,
        last: egui::Pos2,
        moved: bool,
    },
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
                outlines: Vec::new(),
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

        let shift = ui.input(|i| i.modifiers.shift);
        let under = |source: &dyn BoardSource, pos| hit(source, to_world(source.view(), pos));
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let id = under(source, pos);
            click(source, id, shift);
        }
        if response.drag_started()
            && let Some(pos) = response.interact_pointer_pos()
        {
            // Where the button went down: by now the pointer has moved off it.
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
            let other = response.dragged_by(egui::PointerButton::Middle)
                || response.dragged_by(egui::PointerButton::Secondary);
            self.drag = Some(match (!other).then(|| under(source, origin)).flatten() {
                Some(id) => Drag::Items {
                    id,
                    last: origin,
                    moved: false,
                },
                None => Drag::Pan {
                    last: origin,
                    click: !other,
                },
            });
        }
        if (response.dragged() || response.drag_stopped())
            && let Some(pos) = response.interact_pointer_pos()
        {
            let zoom = source.view().zoom;
            match &mut self.drag {
                Some(Drag::Items { id, last, moved }) if pos != *last => {
                    if !*moved {
                        // A selected item brings the rest of the selection along.
                        if !source.selection().contains(id) {
                            source.select(Some(*id), shift);
                        }
                        source.begin_drag();
                        *moved = true;
                    }
                    source.drag_items(
                        f64::from(pos.x - last.x) / zoom,
                        f64::from(pos.y - last.y) / zoom,
                    );
                    *last = pos;
                }
                Some(Drag::Pan { last, click }) if pos != *last => {
                    let mut view = source.view();
                    view.center[0] -= f64::from(pos.x - last.x) / zoom;
                    view.center[1] -= f64::from(pos.y - last.y) / zoom;
                    source.set_view(view);
                    *last = pos;
                    *click = false;
                }
                _ => {}
            }
        }
        if response.drag_stopped() {
            match self.drag.take() {
                Some(Drag::Items { moved: true, .. }) => source.end_drag(true),
                Some(Drag::Items { id, .. }) => click(source, Some(id), shift),
                Some(Drag::Pan { click: true, .. }) => click(source, None, shift),
                Some(Drag::Pan { .. }) => source.on_view_settled(),
                None => {}
            }
        }
        // With Shift, two quick clicks only toggle twice.
        if response.double_clicked()
            && !shift
            && let Some(pos) = response.interact_pointer_pos()
        {
            match under(source, pos) {
                Some(id) => source.focus_item(id),
                None => source.fit(),
            }
            source.on_view_settled();
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if matches!(self.drag, Some(Drag::Items { moved: true, .. })) {
                source.end_drag(false);
            }
            self.drag = None;
        }

        // After the gestures, so that this frame already shows what they did.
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
            outlines(source, &mut paint.outlines);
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

/// Shift on empty board keeps the selection, so that a near miss while
/// building one does not lose it.
fn click(source: &mut dyn BoardSource, id: Option<u64>, shift: bool) {
    if id.is_some() || !shift {
        source.select(id, shift);
    }
}

/// The topmost item at a board point. Lines and drawn frames are hit on the
/// line, so that what a frame surrounds stays reachable.
fn hit(source: &dyn BoardSource, world: [f64; 2]) -> Option<u64> {
    let near = 5. / source.view().zoom;
    source
        .items()
        .iter()
        .rev()
        .find(|item| !item.hidden && item.hit(world, near))
        .map(|item| item.id)
}

/// A frame around each selected item, turned with it and as thick at any zoom.
fn outlines(source: &dyn BoardSource, out: &mut Vec<Item>) {
    out.clear();
    if source.selection().is_empty() {
        return;
    }
    let zoom = source.view().zoom;
    let selected: HashSet<u64> = source.selection().iter().copied().collect();
    let chosen = source
        .items()
        .iter()
        .filter(|i| !i.hidden && selected.contains(&i.id));
    out.extend(chosen.map(|item| {
        // Lines are painted half their width beyond their bounds.
        let ink = if item.is_path() || matches!(item.shape, Shape::Rect) {
            item.size / 2.
        } else {
            0.
        };
        let pad = GAP / zoom + ink;
        let [x, y, w, h] = item.bounds;
        let around = [x - pad, y - pad, w + 2. * pad, h + 2. * pad];
        let mut outline = Item::new(item.id, Shape::Rect, around, CORAL, OUTLINE / zoom);
        outline.rot = item.rot;
        outline
    }));
}
