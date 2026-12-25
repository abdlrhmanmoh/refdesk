//! The shared board widget: draws the canvas and hands pointer gestures to the
//! tool in use, which works on a [`BoardSource`].
//!
//! Both shells drive it the same way: the desktop app adapts the engine
//! `Board` (fs saves, undo patches), the web app adapts a plain document
//! with in-memory assets. This crate knows no storage, no files and no
//! windowing library beyond egui; shells hand it the wgpu surface pieces
//! from their frame, pass keyboard commands to [`BoardWidget::command`] and
//! handle drops themselves.

mod area;
mod command;
mod editor;
mod marks;
mod navigation;
mod source;
pub mod tools;

pub use area::Area;
pub use command::{Command, commands};
pub use editor::Draft;
pub use marks::{Colors, Mark};
pub use source::BoardSource;
pub use tools::{Tool, ToolState};

use editor::{End, NoteEditor};
use navigation::Navigation;
use refdesk_canvas::{Canvas, Frame, Options};
use refdesk_core::{Assets, Item, Rect, Shape, View, ZOOM};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, PoisonError},
};
use tools::{Effect, Input, Pointer};

/// Selection outline: line width and distance from the item, in points.
const OUTLINE: f64 = 2.;
const GAP: f64 = 4.;
/// One wheel notch, in egui's scroll points.
const NOTCH: f64 = 40.;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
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
    background: String,
    grid: bool,
    gray: bool,
    /// When given, only these items are drawn, as while erasing.
    solo: Option<HashSet<u64>>,
    /// The note being typed, which the editor draws.
    skip: Option<u64>,
    /// Items as the gesture under way shows them.
    moved: HashMap<u64, Item>,
    crop: Option<refdesk_canvas::Crop>,
    /// Drawn above the board: around the selection, and what a tool draws.
    top: Vec<Item>,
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
            frame.background = Some(&paint.background);
            frame.grid = paint.grid;
            frame.gray = paint.gray;
            frame.solo = paint.solo.as_ref();
            frame.skip = paint.skip;
            frame.moved = Some(&paint.moved);
            frame.top = &paint.top;
            frame.crop = paint.crop;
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

pub struct BoardWidget {
    canvas: Arc<Mutex<Option<Canvas>>>,
    paint: Arc<Mutex<Paint>>,
    assets: Option<Arc<dyn Assets>>,
    pub tools: ToolState,
    /// Set by the shell to what its other controls have.
    pub colors: Colors,
    /// Show the grid of dots behind the board.
    pub grid: bool,
    /// Show the whole board in grayscale.
    pub gray: bool,
    /// Set by the shell while the controls are hidden: no grid, outlines or
    /// handles then, for a clean look at the board.
    pub hidden: bool,
    /// The board among egui's widgets, once it has been drawn.
    id: Option<egui::Id>,
    /// Set by the shell to show this item alone, only to be looked at: the
    /// pointer does nothing then.
    pub solo: Option<u64>,
    /// The button that started the gesture under way.
    button: egui::PointerButton,
    /// Where the board was drawn last.
    area: Area,
    /// See [`hold_still`](Self::hold_still).
    still: bool,
    marks: Vec<Mark>,
    navigation: Navigation,
    /// The note being typed.
    editor: Option<NoteEditor>,
    /// Where a color was asked for, until the shell takes it.
    sample: Option<refdesk_core::Pt>,
    /// Where the person wants to say something, until the shell takes it.
    place: Option<refdesk_core::Pt>,
    /// An address to open, until the shell takes it.
    open: Option<Arc<str>>,
    /// The link under the pointer.
    link: Option<Arc<str>>,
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
                background: String::new(),
                grid: false,
                gray: false,
                solo: None,
                skip: None,
                moved: HashMap::new(),
                crop: None,
                top: Vec::new(),
            })),
            assets: None,
            tools: ToolState::default(),
            colors: Colors::default(),
            grid: false,
            gray: false,
            hidden: false,
            id: None,
            solo: None,
            button: egui::PointerButton::Primary,
            still: false,
            area: Area {
                rect: egui::Rect::ZERO,
                scale: 1.,
            },
            marks: Vec::new(),
            navigation: Navigation::default(),
            editor: None,
            sample: None,
            place: None,
            open: None,
            link: None,
        }
    }

    /// Where the board was drawn last.
    pub fn rect(&self) -> egui::Rect {
        self.area.rect
    }

    /// The same, to go from points of the window to points of the board.
    pub fn area(&self) -> Area {
        self.area
    }

    /// What is behind the items of a board, given the color of its `own` if it
    /// has one, as `#rrggbb`. A picture made of the board has to have it too.
    pub fn background(&self, own: Option<&str>) -> String {
        own.map_or_else(|| marks::hex(self.colors.board), str::to_owned)
    }

    /// What the gesture under way drew over the board last.
    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    /// The board point the picker was clicked on, once. The shell reads the
    /// originals there, which the widget cannot, and answers with
    /// [`BoardWidget::picked`].
    pub fn take_sample(&mut self) -> Option<refdesk_core::Pt> {
        self.sample.take()
    }

    /// The board point that the tool for comments was clicked on, once. It is put
    /// down after each.
    pub fn take_place(&mut self) -> Option<refdesk_core::Pt> {
        self.place.take()
    }

    /// The picked color becomes the drawing color, and the drawing tool used
    /// before the picker comes back.
    pub fn picked(&mut self, color: String) {
        self.tools.color = color;
        if self.tools.tool() == Tool::Picker {
            self.tools.set_tool(self.tools.after_pick());
        }
    }

    /// The address of a link that was clicked, once. It comes from the board
    /// as it is: the shell decides whether it is safe to open.
    pub fn take_link(&mut self) -> Option<Arc<str>> {
        self.open.take()
    }

    /// The address of the link under the pointer while a click would not open
    /// it, for the shell to say what does.
    pub fn link(&self) -> Option<&Arc<str>> {
        self.link.as_ref()
    }

    fn cropping(&self) -> bool {
        self.tools.tool() == Tool::Crop
    }

    /// Drop a crop under way, as anything but looking around does.
    pub fn end_crop(&mut self) {
        if self.cropping() {
            self.tools.set_tool(Tool::Select);
        }
    }

    /// Whether the crop tool waits for a click on a picture.
    pub fn crop_waits(&self) -> bool {
        self.cropping() && self.tools.cropped.is_none()
    }

    /// Start cropping the selected image, if that is all that is selected, or
    /// else the one that is clicked next.
    fn start_crop(&mut self, source: &dyn BoardSource) {
        let picture = match source.selection() {
            &[id] => source.items().iter().find(|i| i.id == id),
            _ => None,
        };
        let picture = picture.filter(|item| tools::croppable(item));
        self.tools.crop(picture.map(|item| item.id));
    }

    /// Frame an item and select it, as when it is found by searching.
    /// Alt+Left goes back, as after a double click.
    pub fn visit(&mut self, source: &mut dyn BoardSource, id: u64) {
        self.tools.set_tool(Tool::Select);
        self.navigation.visit(source, id, None);
    }

    /// Someone else moved the view, so that Alt+Left goes back to where the
    /// person was.
    pub fn moved(&mut self, from: View, selection: Vec<u64>, to: View) {
        self.navigation.moved(from, selection, to);
    }

    /// Leave nothing to go back to, once a shell has moved the view elsewhere.
    pub fn forget_return(&mut self) {
        self.navigation.forget();
    }

    /// Whether pictures or notes are still on their way to the screen.
    pub fn loading(&self) -> bool {
        lock(&self.canvas)
            .as_ref()
            .is_some_and(|canvas| canvas.stats().loading > 0)
    }

    /// Whether a button is down on the board.
    pub fn busy(&self) -> bool {
        self.tools.held().is_some()
    }

    /// Whether a note is being typed, so that keys are not shortcuts.
    pub fn editing(&self) -> bool {
        self.editor.is_some()
    }

    /// The note being typed as it is now, which the board does not have yet.
    pub fn draft(&self) -> Option<Draft> {
        self.editor.as_ref().map(NoteEditor::draft)
    }

    /// Whether no other control has the keyboard.
    pub fn has_keys(&self, ctx: &egui::Context) -> bool {
        let focused = ctx.memory(|m| m.focused());
        // egui forgets the field of a note that is done only a frame later.
        let done = !self.editing() && focused == Some(editor::field());
        focused.is_none() || focused == self.id || done
    }

    /// Whether Space is held to move the view, and not to type or to press a
    /// button.
    fn space(&self, ctx: &egui::Context) -> bool {
        !self.editing() && self.has_keys(ctx) && ctx.input(|i| i.key_down(egui::Key::Space))
    }

    /// Do what of a command is the widget's, and return it if it is the
    /// shell's. During a gesture only Escape counts, and while a note is being
    /// typed nothing does: the keys are the text's.
    pub fn command(&mut self, source: &mut dyn BoardSource, command: Command) -> Option<Command> {
        if self.editing() {
            return None;
        }
        // As in GTK, looking around keeps a crop open and anything else drops it,
        // except that saving does not: Ctrl+S must never cost anyone work.
        let looking = matches!(
            command,
            Command::ZoomIn
                | Command::ZoomOut
                | Command::Actual
                | Command::Fit
                | Command::FocusSelection
                | Command::Grid
                | Command::Gray
                | Command::StepImage(_)
                | Command::Return
                | Command::Save
                | Command::SaveAs
        );
        let about_crop = matches!(command, Command::Enter | Command::Crop | Command::Escape);
        if !looking && !about_crop && !self.busy() {
            self.end_crop();
        }
        match command {
            // Cancels, goes back to selecting and lets go of the selection. The
            // first Escape of a crop only leaves it, and keeps the image.
            Command::Escape => {
                let cropping = self.cropping();
                self.tools.cancel();
                self.tools.set_tool(Tool::Select);
                if !cropping {
                    source.select(&[], false);
                }
            }
            _ if self.busy() => {}
            Command::Enter | Command::Crop if self.cropping() => self.input(source, Input::Enter),
            Command::Crop => self.start_crop(source),
            // Stepping away would leave the crop behind.
            Command::StepImage(_) | Command::Return if self.cropping() => {}
            Command::Tool(tool) => self.tools.choose(tool),
            Command::SelectAll => {
                let all: Vec<u64> = source
                    .items()
                    .iter()
                    .filter(|i| !i.hidden && !i.locked)
                    .map(|i| i.id)
                    .collect();
                source.select(&all, false);
            }
            Command::ZoomIn | Command::ZoomOut => {
                let k = if command == Command::ZoomIn { 1. } else { -1. };
                let size = self.area.size();
                self.zoom(source, [size[0] / 2., size[1] / 2.], 1.16_f64.powf(k));
            }
            Command::Actual => {
                let mut view = source.view();
                view.zoom = 1.;
                source.set_view(view);
            }
            Command::Grid => self.grid = !self.grid,
            Command::Gray => self.gray = !self.gray,
            Command::StepImage(forward) => self.navigation.step(source, forward),
            Command::Return => {
                self.navigation.back(source);
            }
            // Framing the whole board leaves nothing to go back to.
            Command::Fit => {
                self.navigation.forget();
                return Some(command);
            }
            other => return Some(other),
        }
        None
    }

    /// Zoom by `factor`, keeping the board point at `at` (see [`Area::pixel`])
    /// where it is.
    fn zoom(&mut self, source: &mut dyn BoardSource, at: refdesk_core::Pt, factor: f64) {
        let size = self.area.size();
        let mut view = source.view();
        let anchor = view.world(at, size);
        view.zoom = (view.zoom * factor).clamp(ZOOM[0], ZOOM[1]);
        view.center = [
            anchor[0] - (at[0] - size[0] / 2.) / view.zoom,
            anchor[1] - (at[1] - size[1] / 2.) / view.zoom,
        ];
        source.set_view(view);
    }

    /// End what is under way as if the person were done with it, before the
    /// board is left: the gesture where the pointer is, a crop by applying it,
    /// and the typing of a note, which is saved.
    pub fn finish(&mut self, source: &mut dyn BoardSource) {
        self.release(source);
        if self.cropping() {
            self.input(source, Input::Enter);
        }
        self.save_note(source);
    }

    /// End the gesture under way where the pointer is, as if released.
    fn release(&mut self, source: &mut dyn BoardSource) {
        if let Some(p) = self.tools.held() {
            self.input(source, Input::Release(p));
        }
    }

    /// Save the note being typed if a button went down outside it. [`show`]
    /// does this; a shell with controls of its own calls it before them, so
    /// that they act on a board that has the note.
    ///
    /// [`show`]: BoardWidget::show
    pub fn click_out(&mut self, ctx: &egui::Context, source: &mut dyn BoardSource) {
        let Some(editor) = &self.editor else {
            return;
        };
        let view = source.view();
        let outside = ctx.input(|i| {
            i.events.iter().any(|event| {
                matches!(event, egui::Event::PointerButton { pos, pressed: true, .. }
                    if !editor.covers(self.area, view, *pos))
            })
        });
        if outside {
            self.save_note(source);
        }
    }

    fn save_note(&mut self, source: &mut dyn BoardSource) {
        if self.editor.as_ref().is_some_and(|e| e.save(source)) {
            self.editor = None;
        }
    }

    /// Forget the note being typed without saving, for a shell that has
    /// replaced the board: its ids are another board's.
    pub fn drop_note(&mut self) {
        self.editor = None;
    }

    fn input(&mut self, source: &mut dyn BoardSource, input: Input) {
        for effect in self.tools.input(source, self.area, input) {
            match effect {
                Effect::Select(ids, add) => source.select(&ids, add),
                Effect::Toggle(id) => source.toggle(id),
                Effect::View(view) => source.set_view(view),
                Effect::ViewSettled => source.on_view_settled(),
                Effect::Focus(Some(id)) => source.focus_item(id),
                Effect::Focus(None) => source.fit(),
                Effect::Visit(id, prior) => self.navigation.toggle(source, id, prior),
                Effect::Apply(edit) => source.apply(edit),
                Effect::Write(note) => {
                    self.tools.set_tool(Tool::Select);
                    source.select(&[], false);
                    self.editor = Some(NoteEditor::new(*note));
                }
                Effect::Tool(tool) => self.tools.set_tool(tool),
                Effect::Crop(id) => self.tools.crop(Some(id)),
                Effect::Sample(at) => self.sample = Some(at),
                Effect::Place(at) => {
                    self.place = Some(at);
                    self.tools.set_tool(Tool::Select);
                }
                Effect::Open(address) => self.open = Some(address),
            }
        }
    }

    /// The pointer's presses, moves and releases of this frame, in order, so
    /// that nothing is lost when several arrive at once.
    fn gestures(&mut self, ui: &egui::Ui, source: &mut dyn BoardSource, response: &egui::Response) {
        let (events, modifiers) = ui.input(|i| (i.events.clone(), i.modifiers));
        let space = self.space(ui.ctx());
        let area = self.area;
        let pointer =
            |source: &dyn BoardSource, pos: egui::Pos2, m: egui::Modifiers, pan| Pointer {
                screen: area.pixel(pos),
                world: area.world(source.view(), pos),
                shift: m.shift,
                free: m.command,
                pan,
            };
        let mut at = None;
        for event in events {
            match event {
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                } => {
                    use egui::PointerButton::{Middle, Primary, Secondary};
                    at = Some(pos);
                    if !matches!(button, Primary | Middle | Secondary) {
                        continue;
                    }
                    // A press on the note being typed is the text's.
                    let view = source.view();
                    if pressed
                        && self
                            .editor
                            .as_ref()
                            .is_some_and(|e| e.covers(area, view, pos))
                    {
                        continue;
                    }
                    let pan = space || button != Primary;
                    let p = pointer(source, pos, modifiers, pan);
                    if !pressed {
                        if button == self.button {
                            self.input(source, Input::Release(p));
                        }
                    } else if response.contains_pointer() && area.rect.contains(pos) {
                        // The same button again: its release never came.
                        if button == self.button {
                            self.release(source);
                        }
                        if !self.busy() {
                            self.button = button;
                            self.input(source, Input::Press(p));
                        }
                    }
                }
                egui::Event::PointerMoved(pos) => {
                    at = Some(pos);
                    if let Some(held) = self.tools.held() {
                        let p = pointer(source, pos, modifiers, held.pan);
                        self.input(source, Input::Move(p));
                    }
                }
                _ => {}
            }
        }
        if let Some(held) = self.tools.held() {
            if !ui.input(|i| i.pointer.button_down(self.button)) {
                self.release(source);
            } else {
                // A modifier counts at once, also with the pointer at rest.
                let p = Pointer {
                    shift: modifiers.shift,
                    free: modifiers.command,
                    ..held
                };
                self.input(source, Input::Move(p));
            }
        }
        if response.double_clicked()
            && !self.editing()
            && let Some(pos) = at.or_else(|| response.interact_pointer_pos())
        {
            let p = pointer(source, pos, modifiers, space);
            self.input(source, Input::DoubleClick(p));
        }
    }

    /// Something beside the board comes, goes or gets another size in this frame, and
    /// what is on the board stays where it is on the screen. Without this the middle
    /// of the view stays in the middle, as when the window gets another size.
    pub fn hold_still(&mut self) {
        self.still = true;
    }

    /// When the size of the controls changes, the board area does too, by the bars
    /// around it. Every picture stays where it is on the screen.
    fn stay_put(&mut self, source: &mut dyn BoardSource, now: Area) {
        let before = self.area;
        let still = std::mem::take(&mut self.still) || before.scale != now.scale;
        if !still || before.rect == egui::Rect::ZERO {
            return;
        }
        let middle =
            |a: Area| [a.rect.center().x, a.rect.center().y].map(|v| f64::from(v) * a.scale);
        let (from, to) = (middle(before), middle(now));
        let by = [to[0] - from[0], to[1] - from[1]];
        // Less than a pixel is only how points are rounded.
        if by.iter().any(|v| v.abs() >= 1.) {
            let mut view = source.view();
            view.center = [0, 1].map(|n| view.center[n] + by[n] / view.zoom);
            source.set_view(view);
        }
    }

    /// Draw the board into the whole rect `ui` offers and handle its
    /// pointer gestures. Keyboard shortcuts and file drops come through the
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
        let area = Area::new(&ctx, rect);
        // Pixels of the screen in one of the view's.
        let scale = ctx.pixels_per_point() / ctx.zoom_factor();
        source.set_screen_size(area.size());
        self.stay_put(source, area);
        self.area = area;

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
        self.id = Some(response.id);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, "Board"));

        // As in GTK, the wheel does not zoom while a note is typed.
        if let Some(pos) = response.hover_pos()
            && !self.editing()
            && self.solo.is_none()
        {
            let factor = ui.input(|i| {
                let pinch = f64::from(i.zoom_delta());
                if pinch != 1. {
                    return pinch;
                }
                // egui has already smoothed the wheel, so this zooms as it comes.
                1.16_f64.powf((f64::from(i.smooth_scroll_delta.y) / NOTCH).clamp(-4., 4.))
            });
            if factor != 1. {
                self.zoom(source, area.pixel(pos), factor);
            }
        }

        self.click_out(&ctx, source);
        self.input(source, Input::Check);
        if self.solo.is_none() {
            let shown = |w: &Self, source: &dyn BoardSource| {
                (w.tools.tool(), w.tools.cropped, source.selection().to_vec())
            };
            let before = shown(self, source);
            self.gestures(ui, source, &response);
            // The bars that tell of these have been drawn already.
            if shown(self, source) != before {
                ui.ctx().request_repaint();
            }
        }
        if let Some(editor) = &mut self.editor {
            editor.follow(source.items());
            match editor.input(ui, source, area) {
                Some(End::Save) => self.save_note(source),
                Some(End::Cancel) => {
                    let id = editor.id();
                    self.editor = None;
                    source.select(&[id], false);
                }
                None => {}
            }
        }

        // After the gestures, so that this frame already shows what they did.
        if let Some(canvas) = lock(&self.canvas).as_mut() {
            canvas.set_items(source.items());
        }
        let space = self.space(&ctx);
        let modifiers = ui.input(|i| i.modifiers);
        let hover = response.hover_pos().filter(|_| self.solo.is_none());
        let hover = hover.map(|pos| Pointer {
            screen: area.pixel(pos),
            world: area.world(source.view(), pos),
            shift: modifiers.shift,
            free: modifiers.command,
            pan: space,
        });
        let preview = self.tools.preview(source, area, space, hover);
        if self.busy() || response.hovered() && self.solo.is_none() {
            ctx.set_cursor_icon(preview.cursor);
        }
        self.link = preview.link.filter(|_| !self.busy());
        {
            let mut paint = lock(&self.paint);
            paint.view = source.view();
            paint.size = area
                .size()
                .map(|v| (v * f64::from(scale)).round().max(1.) as u32);
            paint.scale = scale;
            paint.background = self.background(source.background().as_deref());
            paint.grid = self.grid && !self.hidden;
            paint.gray = self.gray;
            paint.solo = match self.solo {
                Some(id) => Some(HashSet::from([id])),
                None => (!preview.removed.is_empty()).then(|| {
                    source
                        .items()
                        .iter()
                        .filter(|i| !preview.removed.contains(&i.id))
                        .map(|i| i.id)
                        .collect()
                }),
            };
            paint.skip = self.editor.as_ref().map(NoteEditor::id);
            paint.moved = preview.moved;
            paint.crop = preview.crop;
            let Paint { moved, top, .. } = &mut *paint;
            // A crop has its own frame.
            if !self.hidden && preview.crop.is_none() {
                outlines(source, moved, area, &marks::hex(self.colors.mark), top);
            } else {
                top.clear();
            }
            top.extend(preview.top);
        }
        self.marks = preview.marks;
        if self.hidden {
            self.marks.retain(|m| !matches!(m, Mark::Handle { .. }));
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
        for mark in &self.marks {
            marks::paint(
                &ui.painter_at(rect),
                area,
                source.view(),
                &self.colors,
                mark,
            );
        }
        if let Some(editor) = &mut self.editor {
            editor.paint(ui, area, source.view(), self.colors.mark);
        }
        if let Some(canvas) = lock(&self.canvas).as_ref()
            && (canvas.busy() || canvas.needs_repaint())
        {
            ctx.request_repaint();
        }
    }
}

/// A frame around each selected item, turned with it and as thick at any zoom,
/// and a thinner one around all of several.
fn outlines(
    source: &dyn BoardSource,
    moved: &HashMap<u64, Item>,
    area: Area,
    ink: &str,
    out: &mut Vec<Item>,
) {
    out.clear();
    if source.selection().is_empty() {
        return;
    }
    let zoom = area.zoom(source.view());
    let selected: HashSet<u64> = source.selection().iter().copied().collect();
    let chosen: Vec<&Item> = source
        .items()
        .iter()
        .filter(|i| !i.hidden && selected.contains(&i.id))
        .map(|i| moved.get(&i.id).unwrap_or(i))
        .collect();
    let around = |[x, y, w, h]: Rect, pad: f64| [x - pad, y - pad, w + 2. * pad, h + 2. * pad];
    out.extend(chosen.iter().map(|item| {
        let bounds = around(item.bounds, GAP / zoom + item.half_line());
        let mut outline = Item::new(item.id, Shape::Rect, bounds, ink, OUTLINE / zoom);
        outline.rot = item.rot;
        outline
    }));
    if chosen.len() > 1
        && let Some(all) = refdesk_core::bounds(chosen.iter().map(|i| i.framed()))
    {
        let all = around(all, 2. * GAP / zoom);
        out.push(Item::new(0, Shape::Rect, all, ink, OUTLINE / 2. / zoom));
    }
}
