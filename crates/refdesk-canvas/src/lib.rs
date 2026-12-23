//! The window's board renderer: a retained wgpu scene and streamed textures.
//!
//! [`Canvas::set_items`] takes the document's shared list and updates only what
//! changed. [`Canvas::prepare`] uploads finished pictures and lays out the
//! frame; [`Canvas::paint`] records it into any single-sampled color pass of
//! the format given to [`Canvas::new`], inside whatever viewport and scissor
//! the caller has set. Moving the camera only changes a uniform.
//!
//! Nothing here decodes or reads files on the calling thread: workers do, and
//! wake the window through the callback when there is something new to show.
mod atlas;
mod gpu;
mod instance;
mod loader;
mod scene;
mod store;

use anyhow::{Result, ensure};
use gpu::{Globals, Gpu};
use image::RgbaImage;
use instance::Instance;
use loader::Loader;
use refdesk_core::{Assets, Item, Rect, View, rotate};
use scene::{Encoder, Entry, LiveTexture, Patch, Scene};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};
use store::Store;

/// Notes are redrawn sharply once the zoom has been still this long.
const SETTLE: Duration = Duration::from_millis(150);

/// Draws one note at a scale in pixels per board unit, without rotation or
/// opacity. Called on workers.
pub type NoteRenderer = Arc<dyn Fn(&Item, f64) -> Result<RgbaImage> + Send + Sync>;

#[derive(Clone)]
pub struct Options {
    /// Video memory for pictures and notes, in bytes.
    pub budget: usize,
    /// Roughly how many bytes of pictures one frame may upload.
    pub upload_per_frame: usize,
    /// Decoding threads.
    pub workers: usize,
    pub notes: NoteRenderer,
}
impl Default for Options {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        Self {
            budget: 512 << 20,
            upload_per_frame: 16 << 20,
            workers: cores.saturating_sub(2).clamp(1, 8),
            notes: Arc::new(refdesk_render::note),
        }
    }
}

/// The image being cropped: all of it is shown, dimmed outside `keep`.
#[derive(Clone, Copy, Debug)]
pub struct Crop {
    pub id: u64,
    /// In board units, before the item's `rot`.
    pub keep: Rect,
}

/// What one frame shows. Everything but the first three fields is off in
/// [`Frame::new`].
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    /// `zoom` is in logical pixels per board unit.
    pub view: View,
    /// Physical pixels of the viewport being drawn into.
    pub size: [u32; 2],
    /// Physical pixels per logical pixel.
    pub scale: f32,
    /// `#rrggbb`, or None to leave what the pass already holds.
    pub background: Option<&'a str>,
    pub grid: bool,
    /// Show the whole board in grayscale.
    pub gray: bool,
    /// When given, no other items are drawn.
    pub solo: Option<&'a HashSet<u64>>,
    /// An item left out, such as the note being edited.
    pub skip: Option<u64>,
    /// Shown instead of the items with these ids, in their places. For drags.
    pub moved: Option<&'a HashMap<u64, Item>>,
    /// Drawn above the board: a stroke in progress, animations.
    pub top: &'a [Item],
    pub crop: Option<Crop>,
}
impl<'a> Frame<'a> {
    pub fn new(view: View, size: [u32; 2], scale: f32) -> Self {
        Self {
            view,
            size,
            scale,
            background: None,
            grid: false,
            gray: false,
            solo: None,
            skip: None,
            moved: None,
            top: &[],
            crop: None,
        }
    }
}

/// A picture the caller supplies for a video, GIF or model item.
pub enum Live<'a> {
    /// Sampled as it is: premultiplied alpha and a format that is not sRGB.
    Texture(wgpu::TextureView),
    /// Straight-alpha RGBA, row by row.
    Rgba { size: [u32; 2], pixels: &'a [u8] },
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    /// Video memory held for pictures and notes; what `Options::budget` limits.
    pub texture_bytes: usize,
    pub atlas_layers: u32,
    /// Pictures and notes on the GPU, and how many have their own texture.
    pub resident: usize,
    pub large: usize,
    pub failed: usize,
    /// Jobs queued, running or waiting for upload.
    pub loading: usize,
    /// Instances in the retained scene.
    pub instances: usize,
    /// Retained instances written to the GPU by the last `prepare`.
    pub written: usize,
    /// Draw calls of the last `prepare`, and translucent strokes it masked.
    pub draws: usize,
    pub masks: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Buffer {
    Chunk(usize),
    Dynamic,
}
#[derive(Clone, Copy, PartialEq)]
enum Picture {
    /// Only the atlas is needed; the other binding holds a stand-in.
    Atlas,
    Source(u32),
    Live(u64),
    Mask,
}
struct Draw {
    buffer: Buffer,
    picture: Picture,
    range: Range<u32>,
}
struct Mask {
    buffer: Buffer,
    range: Range<u32>,
    /// x, y, width, height in the mask texture.
    region: [u32; 4],
    /// Where the region's corner is on screen.
    screen: [u32; 2],
}
struct MaskTexture {
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
    size: [u32; 2],
}

/// The pixel mapping of one frame.
#[derive(Clone, Copy, PartialEq)]
struct Camera {
    center: [f64; 2],
    /// Physical pixels per board unit.
    zoom: f64,
    size: [u32; 2],
    scale: f32,
}
impl Camera {
    fn pixel(&self, p: [f64; 2]) -> [f64; 2] {
        [0, 1].map(|n| (p[n] - self.center[n]) * self.zoom + f64::from(self.size[n]) / 2.)
    }
    /// The visible board region, with a little room for minimum line widths.
    fn region(&self) -> [f64; 4] {
        let pad = 2. / self.zoom;
        let half = self.size.map(|v| f64::from(v) / 2. / self.zoom + pad);
        [
            self.center[0] - half[0],
            self.center[1] - half[1],
            self.center[0] + half[0],
            self.center[1] + half[1],
        ]
    }
}
fn seen([x, y, w, h]: Rect, [l, t, r, b]: [f64; 4]) -> bool {
    x <= r && y <= b && x + w >= l && y + h >= t
}

pub struct Canvas {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    assets: Arc<dyn Assets>,
    wake: Arc<dyn Fn() + Send + Sync>,
    options: Options,

    gpu: Gpu,
    store: Store,
    loader: Loader,
    scene: Scene,
    live: HashMap<u64, LiveTexture>,
    live_changed: HashSet<u64>,
    stand_in: wgpu::BindGroup,

    /// Instances rebuilt every frame: background, overlays, `top`, mask quads.
    dynamic: Vec<Instance>,
    dynamic_buffer: Option<wgpu::Buffer>,
    draws: Vec<Draw>,
    masks: Vec<Mask>,
    mask: Option<MaskTexture>,

    camera: Option<Camera>,
    zooming: Option<Instant>,
    /// What is on screen may have changed since the last scan.
    rescan: bool,
    /// Something was set since the last `prepare`.
    stale: bool,
    notes_visible: bool,
    written: usize,
    scratch: Vec<refdesk_core::Pt>,
    bytes: Vec<u8>,
}

impl Canvas {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        assets: Arc<dyn Assets>,
        wake: Arc<dyn Fn() + Send + Sync>,
        options: Options,
    ) -> Self {
        let gpu = Gpu::new(device, format);
        let store = Store::new(
            device.clone(),
            queue.clone(),
            gpu.external_layout.clone(),
            options.budget,
        );
        let loader = Loader::new(
            options.workers,
            device.limits().max_texture_dimension_2d.min(4096),
            assets.clone(),
            options.notes.clone(),
            wake.clone(),
        );
        let stand_in = picture(device, [1, 1], wgpu::TextureFormat::Rgba8Unorm);
        let stand_in = store::external_bind(
            device,
            &gpu.external_layout,
            &stand_in.create_view(&Default::default()),
        );
        Self {
            device: device.clone(),
            queue: queue.clone(),
            format,
            assets,
            wake,
            options,
            gpu,
            store,
            loader,
            scene: Scene::default(),
            live: HashMap::new(),
            live_changed: HashSet::new(),
            stand_in,
            dynamic: vec![],
            dynamic_buffer: None,
            draws: vec![],
            masks: vec![],
            mask: None,
            camera: None,
            zooming: None,
            rescan: true,
            stale: false,
            notes_visible: false,
            written: 0,
            scratch: vec![],
            bytes: vec![],
        }
    }

    /// Start over with other GPU objects or files, keeping the items.
    fn reset(&mut self) {
        let items = self.scene.items.clone();
        *self = Self::new(
            &self.device,
            &self.queue,
            self.format,
            self.assets.clone(),
            self.wake.clone(),
            self.options.clone(),
        );
        self.set_items(&items);
    }
    /// After device loss: rebuild everything on the new device. Live pictures
    /// belonged to the old one and have to be set again.
    pub fn restore(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) {
        (self.device, self.queue, self.format) = (device.clone(), queue.clone(), format);
        self.reset();
    }
    /// Another project: nothing loaded so far is valid for it.
    pub fn set_assets(&mut self, assets: Arc<dyn Assets>) {
        self.assets = assets;
        self.reset();
    }
    pub fn set_budget(&mut self, bytes: usize) {
        if bytes != self.options.budget {
            self.options.budget = bytes;
            let live = std::mem::take(&mut self.live);
            self.reset();
            self.live_changed = live.keys().copied().collect();
            self.live = live;
        }
    }
    /// Try failed files and missing posters again.
    pub fn reload(&mut self) {
        self.store.retry();
        (self.rescan, self.stale) = (true, true);
    }

    /// Cheap when the list is the one already shown.
    pub fn set_items(&mut self, items: &Arc<Vec<Item>>) {
        if Arc::ptr_eq(&self.scene.items, items) {
            return;
        }
        let mut encoder = Encoder {
            store: &mut self.store,
            live: &self.live,
            scratch: &mut self.scratch,
        };
        self.scene.set_items(items, &mut encoder);
        let used = self.scene.sources().collect();
        self.store.sweep(&used);
        (self.rescan, self.stale) = (true, true);
    }

    pub fn set_live(&mut self, id: u64, live: Live) -> Result<()> {
        let entry = match live {
            Live::Texture(view) => {
                let texture = view.texture();
                LiveTexture {
                    size: [texture.width(), texture.height()],
                    levels: texture.mip_level_count(),
                    bind: store::external_bind(&self.device, &self.gpu.external_layout, &view),
                    texture: None,
                }
            }
            Live::Rgba {
                size: size @ [w, h],
                pixels,
            } => {
                let max = self.device.limits().max_texture_dimension_2d;
                ensure!(
                    w > 0 && h > 0 && w <= max && h <= max,
                    "invalid picture size {w}x{h}"
                );
                ensure!(
                    pixels.len() == w as usize * h as usize * 4,
                    "expected {w}x{h} RGBA pixels"
                );
                self.bytes.clear();
                self.bytes.extend_from_slice(pixels);
                for p in self.bytes.chunks_exact_mut(4) {
                    if p[3] != 255 {
                        let a = u32::from(p[3]);
                        for v in &mut p[..3] {
                            *v = ((u32::from(*v) * a + 127) / 255) as u8;
                        }
                    }
                }
                // The next frame of a video only replaces the pixels.
                if let Some(old) = self.live.get(&id)
                    && old.size == size
                    && let Some(texture) = &old.texture
                {
                    store::write(&self.queue, texture, 0, [0; 3], size, &self.bytes);
                    self.stale = true;
                    return Ok(());
                }
                let texture = picture(&self.device, size, wgpu::TextureFormat::Rgba8Unorm);
                store::write(&self.queue, &texture, 0, [0; 3], size, &self.bytes);
                LiveTexture {
                    size,
                    levels: 1,
                    bind: store::external_bind(
                        &self.device,
                        &self.gpu.external_layout,
                        &texture.create_view(&Default::default()),
                    ),
                    texture: Some(texture),
                }
            }
        };
        self.live.insert(id, entry);
        self.live_changed.insert(id);
        self.stale = true;
        Ok(())
    }
    pub fn clear_live(&mut self, id: u64) {
        if self.live.remove(&id).is_some() {
            self.live_changed.insert(id);
            self.stale = true;
        }
    }

    /// Pictures or notes are still on their way.
    pub fn busy(&self) -> bool {
        self.loader.working() > 0 || self.loader.waiting() > 0 || self.settling()
    }
    /// Whether another frame would differ from the last one. While this is
    /// false and nothing is set, the window can sleep.
    pub fn needs_repaint(&self) -> bool {
        self.stale || self.store.changed || self.loader.waiting() > 0 || self.settling()
    }
    fn settling(&self) -> bool {
        self.zooming.is_some() && self.notes_visible
    }

    pub fn stats(&self) -> Stats {
        let (resident, large, failed) = self.store.counts();
        Stats {
            texture_bytes: self.store.bytes(),
            atlas_layers: self.store.atlas_layers(),
            resident,
            large,
            failed,
            loading: self.loader.working() + self.loader.waiting(),
            instances: self.scene.instances(),
            written: self.written,
            draws: self.draws.len(),
            masks: self.masks.len(),
        }
    }

    /// Upload, update and lay out. `encoder` receives the coverage passes of
    /// translucent strokes and must be submitted before the pass `paint` uses.
    pub fn prepare(&mut self, encoder: &mut wgpu::CommandEncoder, frame: &Frame) {
        self.draws.clear();
        self.masks.clear();
        self.dynamic.clear();
        self.written = 0;
        self.stale = false;
        let scale = f64::from(frame.scale);
        let camera = Camera {
            center: frame.view.center,
            zoom: frame.view.zoom * scale,
            size: frame.size,
            scale: frame.scale,
        };
        if frame.size.contains(&0) || !(camera.zoom > 0. && camera.zoom.is_finite()) {
            return;
        }
        if self.camera != Some(camera) {
            if self.camera.is_some_and(|c| c.zoom != camera.zoom) {
                self.zooming = Some(Instant::now());
            }
            self.camera = Some(camera);
            self.rescan = true;
        }
        if self.zooming.is_some_and(|t| t.elapsed() >= SETTLE) {
            self.zooming = None;
            self.rescan = true;
        }
        let settled = self.zooming.is_none();

        self.receive(settled);
        self.update_scene(frame);
        let overlay = self.encode_overlays(frame);
        if self.rescan || overlay.media {
            self.scan(&camera, &overlay, settled);
        }
        self.written = self.scene.flush(&self.device, &self.queue);
        self.lay_out(frame, &camera, &overlay);
        scene::upload(
            &self.device,
            &self.queue,
            &mut self.dynamic_buffer,
            &self.dynamic,
            0..self.dynamic.len(),
        );
        if !self.masks.is_empty() {
            self.fit_mask(frame.size);
        }
        self.cameras(frame, &camera);
        self.draw_masks(encoder);
    }

    /// Copy finished pictures to the GPU, a few per frame.
    fn receive(&mut self, settled: bool) {
        let mut uploaded = 0;
        while uploaded < self.options.upload_per_frame {
            let Some(done) = self.loader.take() else {
                break;
            };
            let (bytes, next) = self.store.arrived(done, settled);
            uploaded += bytes;
            self.loader.push(next);
        }
    }

    fn update_scene(&mut self, frame: &Frame) {
        let mut encoder = Encoder {
            store: &mut self.store,
            live: &self.live,
            scratch: &mut self.scratch,
        };
        let moved = frame.moved;
        self.rescan |= self
            .scene
            .restore(|id| moved.is_some_and(|m| m.contains_key(&id)), &mut encoder);
        if encoder.store.changed || !self.live_changed.is_empty() {
            self.rescan |= !self.live_changed.is_empty();
            encoder.store.changed = false;
            self.scene.sync(&self.live_changed, &mut encoder);
            self.live_changed.clear();
        }
    }

    /// Patch dragged items into the scene and encode what is drawn above it.
    fn encode_overlays(&mut self, frame: &Frame) -> Overlay {
        let mut out = Overlay::default();
        let mut encoder = Encoder {
            store: &mut self.store,
            live: &self.live,
            scratch: &mut self.scratch,
        };
        for (&id, item) in frame.moved.into_iter().flatten() {
            // The replacement stands for the item with this id, whatever its own says.
            debug_assert_eq!(id, item.id);
            match self.scene.patch(item, &mut encoder) {
                Patch::Unchanged => {}
                Patch::Written => self.rescan = true,
                // Draw it from the frame's own buffer, in the same place.
                Patch::Resized => {
                    let entry = encoder.entry(item, &mut self.dynamic);
                    out.replaced.insert(id, entry);
                }
            }
        }
        for item in frame.top {
            out.top.push(encoder.entry(item, &mut self.dynamic));
        }
        if let Some(crop) = frame.crop
            && let Some(item) = frame
                .moved
                .and_then(|m| m.get(&crop.id))
                .or_else(|| {
                    let (c, e) = self.scene.find(crop.id)?;
                    Some(self.scene.item(c, e))
                })
            && let Some([x, y, w, h]) = item.full()
        {
            let pivot = item.center();
            let turn = |p| rotate(p, pivot, item.rot);
            let [cx, cy] = turn([x + w / 2., y + h / 2.]);
            let mut whole = item.clone();
            whole.bounds = [cx - w / 2., cy - h / 2., w, h];
            whole.hidden = false;
            if let Some(p) = whole.picture_mut() {
                p.crop = None;
            }
            out.top.push(encoder.entry(&whole, &mut self.dynamic));

            let [kx, ky, kw, kh] = crop.keep;
            let center = turn([kx + kw / 2., ky + kh / 2.]);
            let mut dim = Instance::at(center, instance::DIM, [15, 17, 20, 184]);
            let (sin, cos) = item.rot.to_radians().sin_cos();
            dim.a = [kw as f32 / 2., kh as f32 / 2., cos as f32, sin as f32];
            out.dim = Some(dim);
        }
        out.media = out
            .top
            .iter()
            .chain(out.replaced.values())
            .any(|e| e.media.is_some());
        out
    }

    /// Find what is on screen and ask for the pictures it lacks.
    fn scan(&mut self, camera: &Camera, overlay: &Overlay, settled: bool) {
        self.rescan = false;
        self.notes_visible = false;
        let region = camera.region();
        self.store.begin_scan();
        let mut want = |e: &Entry, store: &mut Store| {
            if let Some(m) = e.media
                && seen(e.bounds, region)
            {
                store.want(m.source, m.full * camera.zoom);
                // Notes are the media whose size is the zoom itself.
                self.notes_visible |= m.full == 1.;
            }
        };
        for chunk in &self.scene.chunks {
            if seen(chunk.bounds, region) {
                for e in &chunk.entries {
                    want(e, &mut self.store);
                }
            }
        }
        for e in overlay.top.iter().chain(overlay.replaced.values()) {
            want(e, &mut self.store);
        }
        let jobs = self.store.plan(self.loader.cancel(), settled);
        self.loader.push(jobs);
    }

    /// The frame's draw calls, back to front.
    fn lay_out(&mut self, frame: &Frame, camera: &Camera, overlay: &Overlay) {
        let region = camera.region();
        let mut layout = Layout {
            camera: *camera,
            region,
            draws: &mut self.draws,
            masks: &mut self.masks,
            dynamic: &mut self.dynamic,
            mask_size: mask_size(&self.device, frame.size),
            shelf: [0, 0, 0],
        };
        if let Some(color) = frame.background {
            let [r, g, b] = instance::rgb(color);
            layout.screen(Instance::at(
                camera.center,
                instance::BACKGROUND,
                [r, g, b, 255],
            ));
        }
        if frame.grid {
            layout.screen(Instance::at(camera.center, instance::GRID, [0; 4]));
        }
        let hidden = |id: u64| {
            frame.skip == Some(id)
                || frame.crop.is_some_and(|c| c.id == id)
                || frame.solo.is_some_and(|s| !s.contains(&id))
        };
        for (c, chunk) in self.scene.chunks.iter().enumerate() {
            // A replaced item may have been dragged into view.
            if frame.moved.is_none() && !seen(chunk.bounds, region) {
                continue;
            }
            for entry in &chunk.entries {
                if hidden(entry.id) {
                    continue;
                }
                match overlay.replaced.get(&entry.id) {
                    Some(e) => layout.entry(Buffer::Dynamic, e, None),
                    None => {
                        layout.entry(Buffer::Chunk(c), entry, Some(&chunk.data[entry.range()]))
                    }
                }
            }
        }
        for entry in &overlay.top {
            layout.entry(Buffer::Dynamic, entry, None);
        }
        if let Some(dim) = overlay.dim {
            layout.screen(dim);
        }
    }

    fn cameras(&mut self, frame: &Frame, camera: &Camera) {
        let size = camera.size.map(|v| v as f32);
        let (cam_cell, cam_frac) = instance::anchor(camera.center);
        let mut flags = 0;
        if frame.gray {
            flags |= gpu::WHOLE_GRAY;
        }
        if self.gpu.linear_target {
            flags |= gpu::LINEAR_TARGET;
        }
        let mut board = Globals {
            cam_cell,
            cam_frac,
            size,
            target_size: size,
            zoom: camera.zoom as f32,
            scale: camera.scale,
            flags,
            ..Globals::default()
        };
        if frame.grid {
            // The spacing of the web painter: between 26 and 52 logical pixels.
            let zoom = frame.view.zoom;
            let step = 26. * 2f64.powf(zoom.log2() - zoom.log2().floor());
            let phase = [0, 1].map(|n| {
                let origin = f64::from(camera.size[n]) / f64::from(camera.scale) / 2.
                    - camera.center[n] * zoom;
                origin.rem_euclid(step) as f32
            });
            board.grid_step = step as f32;
            board.grid_phase = phase;
            board.grid_color = if frame.background.is_some_and(instance::light) {
                [0., 0., 0., 0.2]
            } else {
                [0.13, 0.13, 0.13, 0.13]
            };
        }
        let mut sets = vec![board];
        if let Some(mask) = &self.mask {
            sets.extend(self.masks.iter().map(|m| Globals {
                offset: [0, 1].map(|n| m.region[n] as f32 - m.screen[n] as f32),
                target_size: mask.size.map(|v| v as f32),
                ..board
            }));
        }
        let changed = std::mem::take(&mut self.store.atlas_changed);
        self.gpu.set_globals(
            &self.device,
            &self.queue,
            &sets,
            self.store.atlas_view(),
            changed,
            &mut self.bytes,
        );
    }

    fn fit_mask(&mut self, frame: [u32; 2]) {
        let size = mask_size(&self.device, frame);
        if self.mask.as_ref().is_none_or(|m| m.size != size) {
            let view =
                picture(&self.device, size, gpu::MASK_FORMAT).create_view(&Default::default());
            let bind = store::external_bind(&self.device, &self.gpu.external_layout, &view);
            self.mask = Some(MaskTexture { view, bind, size });
        }
    }

    fn draw_masks(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if self.masks.is_empty() {
            return;
        }
        let Some(mask) = &self.mask else { return };
        let Some(globals) = self.gpu.globals() else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("refdesk stroke coverage"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &mask.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.gpu.mask);
        pass.set_bind_group(1, &self.stand_in, &[]);
        for (n, m) in self.masks.iter().enumerate() {
            let Some(buffer) = self.buffer(m.buffer) else {
                continue;
            };
            pass.set_bind_group(0, globals, &[self.gpu.offset(n + 1)]);
            let [x, y, w, h] = m.region;
            pass.set_scissor_rect(x, y, w, h);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..4, m.range.clone());
        }
    }

    fn buffer(&self, buffer: Buffer) -> Option<&wgpu::Buffer> {
        match buffer {
            Buffer::Chunk(n) => self.scene.chunks[n].buffer.as_ref(),
            Buffer::Dynamic => self.dynamic_buffer.as_ref(),
        }
    }

    /// Record the frame laid out by `prepare`.
    pub fn paint(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(globals) = self.gpu.globals() else {
            return;
        };
        if self.draws.is_empty() {
            return;
        }
        pass.set_pipeline(&self.gpu.board);
        pass.set_bind_group(0, globals, &[0]);
        let (mut buffer, mut bound) = (None, None);
        for draw in &self.draws {
            if buffer != Some(draw.buffer) {
                let Some(b) = self.buffer(draw.buffer) else {
                    continue;
                };
                pass.set_vertex_buffer(0, b.slice(..));
                buffer = Some(draw.buffer);
            }
            if bound != Some(draw.picture) {
                let group = match draw.picture {
                    Picture::Atlas => Some(&self.stand_in),
                    Picture::Source(id) => self.store.bind(id),
                    Picture::Live(id) => self.live.get(&id).map(|l| &l.bind),
                    Picture::Mask => self.mask.as_ref().map(|m| &m.bind),
                };
                pass.set_bind_group(1, group.unwrap_or(&self.stand_in), &[]);
                bound = Some(draw.picture);
            }
            pass.draw(0..4, draw.range.clone());
        }
    }

    /// `prepare` and `paint` into a view of the canvas's format, cleared to
    /// transparent first.
    pub fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &Frame,
    ) {
        self.prepare(encoder, frame);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("refdesk board"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        self.paint(&mut pass);
    }
}

/// Encoded for this frame only.
#[derive(Default)]
struct Overlay {
    top: Vec<Entry>,
    replaced: HashMap<u64, Entry>,
    dim: Option<Instance>,
    media: bool,
}

struct Layout<'a> {
    camera: Camera,
    region: [f64; 4],
    draws: &'a mut Vec<Draw>,
    masks: &'a mut Vec<Mask>,
    dynamic: &'a mut Vec<Instance>,
    mask_size: [u32; 2],
    /// Where the next mask region goes, and the height of the current row.
    shelf: [u32; 3],
}
impl Layout<'_> {
    /// Extend the last draw call when the instances follow on.
    fn push(&mut self, buffer: Buffer, picture: Picture, range: Range<u32>) {
        match self.draws.last_mut() {
            Some(d) if d.buffer == buffer && d.range.end == range.start && d.picture == picture => {
                d.range.end = range.end
            }
            _ => self.draws.push(Draw {
                buffer,
                picture,
                range,
            }),
        }
    }
    fn screen(&mut self, instance: Instance) {
        let n = self.dynamic.len() as u32;
        self.dynamic.push(instance);
        self.push(Buffer::Dynamic, Picture::Atlas, n..n + 1);
    }
    /// `data` is the entry's instances, or None when they are in `dynamic`.
    fn entry(&mut self, buffer: Buffer, entry: &Entry, data: Option<&[Instance]>) {
        if entry.len == 0 {
            return;
        }
        let range = entry.start..entry.start + entry.len;
        let first = match data {
            Some(data) => data[0],
            None => self.dynamic[entry.start as usize],
        };
        if first.kind & 15 == instance::EXTERNAL {
            // Off screen it would only break the batch.
            if seen(entry.bounds, self.region) {
                let picture = match entry.media {
                    Some(m) => Picture::Source(m.source),
                    None => Picture::Live(entry.id),
                };
                self.push(buffer, picture, range);
            }
            return;
        }
        if entry.masked {
            if !seen(entry.bounds, self.region) {
                return;
            }
            if let Some(quad) = self.mask(buffer, entry, first, range.clone()) {
                let n = self.dynamic.len() as u32;
                self.dynamic.push(quad);
                self.push(Buffer::Dynamic, Picture::Mask, n..n + 1);
                return;
            }
        }
        self.push(buffer, Picture::Atlas, range);
    }
    /// Give a translucent stroke a region of the coverage mask. None draws it
    /// directly: it is too small for overlaps to show, or the mask is full.
    fn mask(
        &mut self,
        buffer: Buffer,
        entry: &Entry,
        first: Instance,
        range: Range<u32>,
    ) -> Option<Instance> {
        let [x, y, w, h] = entry.bounds;
        let a = self.camera.pixel([x, y]);
        let b = self.camera.pixel([x + w, y + h]);
        let clip = |v: f64, n: usize| v.clamp(0., f64::from(self.camera.size[n])) as u32;
        let low = [0, 1].map(|n| clip((a[n] - 2.).floor(), n));
        let high = [0, 1].map(|n| clip((b[n] + 2.).ceil(), n));
        let [w, h] = [high[0] - low[0], high[1] - low[1]];
        if w.max(h) <= 8 || w == 0 || h == 0 {
            return None;
        }
        let [mut x, mut y, mut row] = self.shelf;
        if x + w > self.mask_size[0] {
            (x, y, row) = (0, y + row, 0);
        }
        if w > self.mask_size[0] || y + h > self.mask_size[1] {
            return None;
        }
        self.shelf = [x + w, y, row.max(h)];
        self.masks.push(Mask {
            buffer,
            range,
            region: [x, y, w, h],
            screen: low,
        });
        let mut quad = Instance::at([0., 0.], instance::MASKED, first.color);
        quad.kind |= first.kind & instance::GRAY;
        quad.a = [low[0], low[1], high[0], high[1]].map(|v| v as f32);
        quad.b = [x as f32, y as f32, 0., 0.];
        Some(quad)
    }
}

/// Room for a screenful of translucent strokes twice over.
fn mask_size(device: &wgpu::Device, [w, h]: [u32; 2]) -> [u32; 2] {
    let max = device.limits().max_texture_dimension_2d;
    [w.max(512).min(max), (h.max(512) * 2).min(max)]
}
/// A single-level texture that can be sampled and, for masks, drawn into.
fn picture(device: &wgpu::Device, [w, h]: [u32; 2], format: wgpu::TextureFormat) -> wgpu::Texture {
    let mut usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
    if format == gpu::MASK_FORMAT {
        usage |= wgpu::TextureUsages::RENDER_ATTACHMENT;
    }
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("refdesk picture"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}
