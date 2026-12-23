//! The on-screen board as GTK render nodes, so the GPU places, scales and
//! filters the images. Cairo still draws notes and ink, but into textures that
//! are reused until the drawing or the zoom changes. Exports, headless mode and
//! the color picker keep using `scene`; both must show the same board.
use super::*;
use gtk::{gdk, graphene, gsk, prelude::*};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

/// Limit for drawn layers, in addition to the image cache.
const BUDGET: f64 = 192. * 1024. * 1024.;
/// Extra drawing kept on each side of the window, so that panning can reuse it.
const MARGIN: f64 = 0.25;
/// Ink close together in board units shares a layer.
const NEARBY: f64 = 1e6;
/// Beyond this many images on screen, each is a small thumbnail, but some OpenGL
/// drivers need milliseconds just to switch textures. Draw them as one picture.
const CROWD: usize = 1000;
/// Scale the old layers while zooming, then redraw them sharply.
const SETTLE: Duration = Duration::from_millis(120);

enum Step {
    Image(usize),
    /// Consecutive items without an image between them, and what they cover.
    Ink(Range<usize>, Rect),
}
struct Layer {
    /// To notice edits. The picture of a whole crowd compares the document instead.
    items: Vec<Item>,
    /// Device pixels per board unit when it was drawn.
    scale: f64,
    /// Where the board origin fell within a device pixel. Drawing with the same
    /// offset makes the layer exact at rest; panning moves it by whole pixels.
    phase: Pt,
    /// In those pixels, measured from the board origin.
    area: Rect,
    texture: gdk::Texture,
}
impl Layer {
    fn covers(&self, r: Rect) -> bool {
        let [x, y, w, h] = world(self.area, self.scale, self.phase);
        let e = 0.01 / self.scale;
        r[0] >= x - e
            && r[1] >= y - e
            && r[0] + r[2] <= x + w + e
            && r[1] + r[3] <= y + h + e
    }
    fn bytes(&self) -> f64 {
        4. * self.area[2] * self.area[3]
    }
    /// Good enough to show: exact, or briefly scaled while a zoom is running.
    fn usable(&self, scale: f64, zooming: bool) -> bool {
        self.scale == scale || (zooming && (0.4..2.5).contains(&(scale / self.scale)))
    }
    fn show(&self, snap: &gtk::Snapshot, view: View, screen: Pt, frame: &Frame) {
        let scale = frame.overlays.scale;
        let k = view.zoom * scale;
        let r = if self.scale == k {
            // Land on whole device pixels, so text stays as sharp as it was drawn.
            let at = frame.board_origin(view, screen);
            let [x, y, w, h] = self.area;
            let place = |n: usize, v: f64| {
                ((at[n] - self.phase[n]).round() + v - frame.origin[n]) / scale
            };
            [place(0, x), place(1, y), w / scale, h / scale]
        } else {
            let [x, y, w, h] = world(self.area, self.scale, self.phase);
            let [x, y] = view.screen([x, y], screen);
            [x, y, w * view.zoom, h * view.zoom]
        };
        snap.append_texture(&self.texture, &rect(r));
    }
}
fn world([x, y, w, h]: Rect, scale: f64, phase: Pt) -> Rect {
    [
        (x - phase[0]) / scale,
        (y - phase[1]) / scale,
        w / scale,
        h / scale,
    ]
}
/// The part of `area` to draw for this window, in whole device pixels.
fn place(area: Rect, window: Rect, scale: f64, phase: Pt, margin: f64) -> Option<Rect> {
    let near = grow(window, window[2] * margin, window[3] * margin);
    let [x, y, w, h] = overlap(area, near)?;
    let [dx, dy] = phase;
    let (l, t) = ((x * scale + dx).floor(), (y * scale + dy).floor());
    let (r, e) = (
        ((x + w) * scale + dx).ceil(),
        ((y + h) * scale + dy).ceil(),
    );
    Some([l, t, (r - l).max(1.), (e - t).max(1.)])
}
struct Grid {
    key: (f64, Pt, f64),
    texture: gdk::Texture,
}
#[derive(Default)]
pub struct Layers {
    steps: Vec<Step>,
    planned: Option<(Weak<Vec<Item>>, Vec<usize>)>,
    /// Keyed by the first item: an item belongs to one layer at a time.
    drawn: HashMap<u64, Layer>,
    crowd: Option<(Weak<Vec<Item>>, Layer)>,
    grid: Option<Grid>,
    zoom: f64,
    zoomed: Option<Instant>,
    stale: bool,
}
pub struct Frame<'a> {
    pub overlays: Overlays,
    /// Position of the canvas in the window, in device pixels.
    pub origin: Pt,
    /// Items being drawn or dragged. They get layers of their own.
    pub busy: &'a [usize],
}
impl Frame<'_> {
    /// Where the board's origin lands in the window, in device pixels.
    fn board_origin(&self, view: View, screen: Pt) -> Pt {
        let [x, y] = view.screen([0., 0.], screen);
        let k = self.overlays.scale;
        [self.origin[0] + x * k, self.origin[1] + y * k]
    }
    fn phase(&self, view: View, screen: Pt) -> Pt {
        self.board_origin(view, screen).map(|v| v - v.floor())
    }
}

fn rgba(color: &str, alpha: f32) -> gdk::RGBA {
    let v = u32::from_str_radix(&color[1..], 16).unwrap_or_default();
    let part = |shift: u32| ((v >> shift) & 255) as f32 / 255.;
    gdk::RGBA::new(part(16), part(8), part(0), alpha)
}
fn rect([x, y, w, h]: Rect) -> graphene::Rect {
    graphene::Rect::new(x as f32, y as f32, w as f32, h as f32)
}
fn paint(snap: &gtk::Snapshot, r: Rect, radius: f64, color: &gdk::RGBA) {
    if radius > 0. {
        let radius = radius.min(r[2] / 2.).min(r[3] / 2.) as f32;
        snap.push_rounded_clip(&gsk::RoundedRect::from_rect(rect(r), radius));
    }
    snap.append_color(color, &rect(r));
    if radius > 0. {
        snap.pop();
    }
}
/// Same pixels as stroking the rectangle in Cairo.
pub fn outline(snap: &gtk::Snapshot, [x, y, w, h]: Rect, width: f64, color: &str) {
    let d = width / 2.;
    let outer = rect([x - d, y - d, w + width, h + width]);
    snap.append_border(
        &gsk::RoundedRect::from_rect(outer, 0.),
        &[width as f32; 4],
        &[rgba(color, 1.); 4],
    );
}
pub fn marquee(snap: &gtk::Snapshot, [a, b]: Pt, [x, y]: Pt) {
    let r = [a.min(x), b.min(y), (x - a).abs(), (y - b).abs()];
    paint(snap, r, 0., &gdk::RGBA::new(1., 0.52, 0.37, 0.12));
    outline(snap, r, 1., CORAL);
}
fn overlap([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> Option<Rect> {
    let (l, t) = (x.max(a), y.max(b));
    let (r, e) = ((x + w).min(a + c), (y + h).min(b + d));
    (r > l && e > t).then_some([l, t, r - l, e - t])
}
fn grow([x, y, w, h]: Rect, dx: f64, dy: f64) -> Rect {
    [x - dx, y - dy, w + 2. * dx, h + 2. * dy]
}
/// Everything an item can mark, including line width and arrow wings.
fn reach(i: &Item) -> Rect {
    let pad = match i.shape {
        Shape::Image { .. } | Shape::Note { .. } => 0.,
        _ => 4. * i.size,
    };
    grow(i.bounds, pad, pad)
}

impl Layers {
    #[cfg(test)]
    pub fn crowded(&self) -> bool {
        self.crowd.is_some()
    }
    /// A zoom has ended, but layers are still drawn for the previous scale.
    pub fn unsettled(&self) -> bool {
        self.stale && self.zoomed.is_none_or(|t| t.elapsed() >= SETTLE)
    }
    fn zooming(&self) -> bool {
        self.zoomed.is_some_and(|t| t.elapsed() < SETTLE)
    }
    /// Prepare a crowded board as one picture. False if it is not needed, or not
    /// ready because images are still loading or the zoom has not settled.
    fn prepare_crowd(&mut self, b: &mut Board, s: Pt, frame: &Frame) -> bool {
        let view = b.doc.view;
        let window = view.region(s);
        let images = |step: &&Step| {
            matches!(step, Step::Image(n) if overlap(b.doc.items[*n].bounds, window).is_some())
        };
        if !frame.busy.is_empty() || self.steps.iter().filter(images).count() <= CROWD {
            self.crowd = None;
            return false;
        }
        let Some(all) = bounds(b.doc.items.iter().map(reach)) else {
            return false;
        };
        let Some(shown) = overlap(all, window) else {
            return false;
        };
        let k = view.zoom * frame.overlays.scale;
        let now = Arc::downgrade(&b.doc.items);
        self.crowd.take_if(|(old, _)| !old.ptr_eq(&now));
        if let Some((_, old)) = &self.crowd
            && old.covers(shown)
            && old.usable(k, self.zooming())
        {
            self.stale |= old.scale != k;
            return true;
        }
        let phase = frame.phase(view, s);
        let Some(area) = place(all, window, k, phase, MARGIN) else {
            return false;
        };
        if self.zooming() || 4. * area[2] * area[3] > BUDGET {
            // Come back for it once the zoom has settled.
            self.stale |= self.zooming();
            return false;
        }
        let near = world(area, k, phase);
        let mut shown = vec![];
        for i in b.doc.items.iter() {
            if overlap(reach(i), near).is_none() {
                continue;
            }
            let texture = match &i.shape {
                Shape::Image { asset, .. } => b.images.texture(&b.storage, asset, wanted(i, k)),
                _ => None,
            };
            shown.push((i, texture));
        }
        if b.images.waiting() {
            return false;
        }
        let shown = shown
            .into_iter()
            .map(|(i, t)| (i, t.and_then(|t| crate::assets::surface(&t).ok())));
        let Some(texture) = draw_layer(shown, k, phase, area) else {
            return false;
        };
        let layer = Layer {
            items: vec![],
            scale: k,
            phase,
            area,
            texture,
        };
        // The separate layers are not needed meanwhile.
        self.drawn.clear();
        self.crowd = Some((now, layer));
        true
    }
    fn plan(&mut self, items: &Arc<Vec<Item>>, busy: &[usize]) {
        // Document edits go through Arc::make_mut, detaching any weak snapshot.
        if self
            .planned
            .as_ref()
            .is_some_and(|(old, b)| old.ptr_eq(&Arc::downgrade(items)) && b == busy)
        {
            return;
        }
        self.planned = Some((Arc::downgrade(items), busy.to_vec()));
        self.steps.clear();
        let busy: std::collections::HashSet<_> = busy.iter().collect();
        // World area marked by the current layer's items, counted separately.
        let mut filled = 0.;
        for (n, i) in items.iter().enumerate() {
            if matches!(i.shape, Shape::Image { .. }) {
                self.steps.push(Step::Image(n));
                continue;
            }
            let r = reach(i);
            let own = r[2] * r[3];
            if let Some(Step::Ink(range, area)) = self.steps.last_mut()
                && busy.contains(&n) == busy.contains(&(n - 1))
                && let Some(all) = bounds([*area, r].into_iter())
                && all[2] * all[3] <= NEARBY.max(4. * (filled + own))
            {
                range.end = n + 1;
                *area = all;
                filled += own;
            } else {
                self.steps.push(Step::Ink(n..n + 1, r));
                filled = own;
            }
        }
        let mut old = std::mem::take(&mut self.drawn);
        for step in &self.steps {
            if let Step::Ink(range, _) = step
                && let Some((id, layer)) = old.remove_entry(&items[range.start].id)
                && layer.items == items[range.clone()]
            {
                self.drawn.insert(id, layer);
            }
        }
    }
    /// Draw missing layers. False if they would need too much memory.
    fn prepare(&mut self, items: &[Item], view: View, screen: Pt, frame: &Frame) -> bool {
        let zooming = self.zooming();
        let window = view.region(screen);
        let k = view.zoom * frame.overlays.scale;
        let phase = frame.phase(view, screen);
        let mut missing = vec![];
        let mut visible = std::collections::HashSet::new();
        let mut used = 0.;
        for step in &self.steps {
            let Step::Ink(range, area) = step else {
                continue;
            };
            let Some(shown) = overlap(*area, window) else {
                continue;
            };
            let id = items[range.start].id;
            visible.insert(id);
            if let Some(old) = self.drawn.get(&id)
                && old.covers(shown)
                && old.usable(k, zooming)
            {
                self.stale |= old.scale != k;
                used += old.bytes();
            } else {
                missing.push((id, range.clone(), *area));
            }
        }
        if missing.is_empty() {
            return true;
        }
        let fits = |margin: f64| {
            let new: f64 = missing
                .iter()
                .filter_map(|(_, _, area)| place(*area, window, k, phase, margin))
                .map(|[_, _, w, h]| 4. * w * h)
                .sum();
            used + new <= BUDGET
        };
        let Some(margin) = [MARGIN, 0.].into_iter().find(|&m| fits(m)) else {
            self.drawn.clear();
            return false;
        };
        for (id, range, area) in missing {
            let Some(area) = place(area, window, k, phase, margin) else {
                continue;
            };
            let items = &items[range];
            let shown = items.iter().map(|i| (i, None));
            let Some(texture) = draw_layer(shown, k, phase, area) else {
                self.drawn.clear();
                return false;
            };
            let layer = Layer {
                items: items.to_vec(),
                scale: k,
                phase,
                area,
                texture,
            };
            self.drawn.insert(id, layer);
        }
        if self.drawn.values().map(Layer::bytes).sum::<f64>() > BUDGET {
            self.drawn.retain(|id, _| visible.contains(id));
        }
        true
    }
    fn grid(&mut self, snap: &gtk::Snapshot, view: View, screen: Pt, scale: f64) {
        let step = grid_step(view.zoom);
        let key = (step, screen, scale);
        if self.grid.as_ref().is_none_or(|g| g.key != key) {
            let [w, h] = screen.map(|v| ((v + step) * scale).ceil() as i32);
            let dots = || -> Result<gdk::Texture> {
                let surface = ImageSurface::create(Format::ARgb32, w, h)?;
                let c = Context::new(&surface)?;
                c.scale(scale, scale);
                ink(&c, "#30333a");
                for n in 0..((screen[0] / step) as usize + 2) {
                    for m in 0..((screen[1] / step) as usize + 2) {
                        let [x, y] = [n, m].map(|v| (v as f64 * step).floor());
                        c.rectangle(x, y, 1.5, 1.5);
                    }
                }
                c.fill()?;
                drop(c);
                crate::assets::upload(surface)
            };
            self.grid = dots().ok().map(|texture| Grid { key, texture });
        }
        let Some(g) = &self.grid else { return };
        // The first dot sits one step before the window, or on its edge.
        let [x, y] = view
            .screen([0., 0.], screen)
            .map(|v| (v.rem_euclid(step) - step).floor());
        let size = [g.texture.width(), g.texture.height()].map(|v| v as f64 / scale);
        snap.append_texture(&g.texture, &rect([x, y, size[0], size[1]]));
    }
}
fn draw_layer<'a>(
    items: impl Iterator<Item = (&'a Item, Option<ImageSurface>)>,
    scale: f64,
    phase: Pt,
    area: Rect,
) -> Option<gdk::Texture> {
    let [x, y, w, h] = area;
    let surface = ImageSurface::create(Format::ARgb32, w as i32, h as i32).ok()?;
    let c = Context::new(&surface).ok()?;
    c.set_line_join(cairo::LineJoin::Round);
    c.set_line_cap(cairo::LineCap::Round);
    c.translate(phase[0] - x, phase[1] - y);
    c.scale(scale, scale);
    let near = world(area, scale, phase);
    for (i, image) in items {
        if overlap(reach(i), near).is_some() {
            draw(&c, i, image.as_ref(), true);
        }
    }
    c.status().ok()?;
    drop(c);
    crate::assets::upload(surface).ok()
}
/// Place a whole-file texture so that its visible part fills the item.
fn image(snap: &gtk::Snapshot, texture: &gdk::Texture, i: &Item, view: View, s: Pt) {
    let Shape::Image {
        turns,
        mirror,
        crop,
        ..
    } = &i.shape
    else {
        return;
    };
    let [x, y] = view.screen([i.bounds[0], i.bounds[1]], s);
    let (w, h) = (i.bounds[2] * view.zoom, i.bounds[3] * view.zoom);
    let (turned, mut r) = (turns % 4 != 0 || *mirror, [x, y, w, h]);
    if turned {
        snap.save();
        snap.translate(&graphene::Point::new(
            (x + w / 2.) as f32,
            (y + h / 2.) as f32,
        ));
        if *mirror {
            snap.scale(-1., 1.);
        }
        snap.rotate((turns % 4) as f32 * 90.);
        let (w, h) = if turns % 2 == 0 { (w, h) } else { (h, w) };
        r = [-w / 2., -h / 2., w, h];
    }
    if let Some([cx, cy, cw, ch]) = *crop {
        snap.push_clip(&rect(r));
        let (fw, fh) = (r[2] / cw, r[3] / ch);
        let whole = [r[0] - cx * fw, r[1] - cy * fh, fw, fh];
        snap.append_texture(texture, &rect(whole));
        snap.pop();
    } else {
        snap.append_texture(texture, &rect(r));
    }
    if turned {
        snap.restore();
    }
}
/// False if this board has to be drawn with Cairo; nothing was added then.
pub fn canvas(
    snap: &gtk::Snapshot,
    layers: &mut Layers,
    b: &mut Board,
    s: Pt,
    frame: &Frame,
) -> bool {
    let view = b.doc.view;
    let z = view.zoom;
    let ratio = frame.overlays.scale;
    layers.plan(&b.doc.items, frame.busy);
    if layers.zoom != z {
        layers.zoom = z;
        layers.zoomed = Some(Instant::now());
    }
    layers.stale = false;
    let window = [0., 0., s[0], s[1]];
    let crowded = layers.prepare_crowd(b, s, frame);
    if !crowded && !layers.prepare(&b.doc.items, view, s, frame) {
        return false;
    }
    snap.push_clip(&rect(window));
    snap.append_color(&rgba(BG, 1.), &rect(window));
    if frame.overlays.grid {
        layers.grid(snap, view, s, ratio);
    } else {
        layers.grid = None;
    }
    if let (true, Some((_, picture))) = (crowded, &layers.crowd) {
        picture.show(snap, view, s, frame);
    } else {
        pieces(snap, layers, b, s, frame);
    }
    b.images.trim();
    if frame.overlays.selection {
        selection(snap, b, s);
    }
    snap.pop();
    true
}
/// Every visible image as its own texture, with the drawn layers between them.
fn pieces(snap: &gtk::Snapshot, layers: &Layers, b: &mut Board, s: Pt, frame: &Frame) {
    let view = b.doc.view;
    let z = view.zoom;
    let window = [0., 0., s[0], s[1]];
    let pending = rgba("#292d35", 1.);
    for step in &layers.steps {
        let n = match step {
            Step::Image(n) => *n,
            Step::Ink(range, area) => {
                if overlap(*area, view.region(s)).is_some()
                    && let Some(layer) = layers.drawn.get(&b.doc.items[range.start].id)
                {
                    layer.show(snap, view, s, frame);
                }
                continue;
            }
        };
        let i = &b.doc.items[n];
        let Shape::Image { asset, .. } = &i.shape else {
            continue;
        };
        let [x, y] = view.screen([i.bounds[0], i.bounds[1]], s);
        let r = [x, y, i.bounds[2] * z, i.bounds[3] * z];
        let Some(shown) = overlap(r, window) else {
            continue;
        };
        let texture = b.images.texture(&b.storage, asset, wanted(i, z * frame.overlays.scale));
        if let Some(texture) = texture {
            image(snap, &texture, i, view, s);
        } else if b.images.failed(asset) {
            let c = snap.append_cairo(&rect(shown));
            let [ox, oy] = view.screen([0., 0.], s);
            c.translate(ox, oy);
            c.scale(z, z);
            draw(&c, i, None, true);
        } else {
            paint(snap, r, 2. * z, &pending);
        }
    }
}
fn selection(snap: &gtk::Snapshot, b: &Board, s: Pt) {
    let view = b.doc.view;
    let z = view.zoom;
    let chosen = b.chosen();
    let frame = |r: Rect, width: f64| {
        let [x, y] = view.screen([r[0], r[1]], s);
        let r = [x - 4., y - 4., r[2] * z + 8., r[3] * z + 8.];
        if overlap(grow(r, width, width), [0., 0., s[0], s[1]]).is_some() {
            outline(snap, r, width, CORAL);
        }
    };
    for &n in &chosen {
        frame(b.doc.items[n].bounds, 1.5);
    }
    let Some(all) = bounds(chosen.iter().map(|&n| b.doc.items[n].bounds)) else {
        return;
    };
    if chosen.len() > 1 {
        frame(all, 0.75);
    }
    let coral = rgba(CORAL, 1.);
    let [a, d] = view.screen([all[0], all[1]], s);
    let (r, t) = (a + all[2] * z, d + all[3] * z);
    paint(snap, [r - 1., t - 1., 11., 11.], 3., &coral);
    if let [n] = chosen[..]
        && matches!(b.doc.items[n].shape, Shape::Note { .. })
    {
        paint(snap, [r + 1., (d + t) / 2. - 8., 6., 16.], 3., &coral);
        paint(snap, [(a + r) / 2. - 8., t + 1., 16., 6.], 3., &coral);
    }
}
/// See `super::cropping`.
pub fn cropping(snap: &gtk::Snapshot, b: &mut Board, s: Pt, ratio: f64, id: u64, keep: Rect) {
    let view = b.doc.view;
    let z = view.zoom;
    let Ok(n) = b.index(id) else { return };
    let mut item = b.doc.items[n].clone();
    if item.crop_to(None).is_err() {
        return;
    }
    let Shape::Image { asset, .. } = &item.shape else {
        return;
    };
    let Some(texture) = b
        .images
        .texture(&b.storage, asset, wanted(&item, z * ratio))
    else {
        return;
    };
    image(snap, &texture, &item, view, s);
    let [x, y] = view.screen([keep[0], keep[1]], s);
    let (w, h) = (keep[2] * z, keep[3] * z);
    let dim = gdk::RGBA::new(0.06, 0.065, 0.08, 0.72);
    // Meet on whole pixels: two blended edges would leave a visible seam.
    let edge = |v: f64, end: f64| ((v * ratio).round() / ratio).clamp(0., end);
    let (left, right) = (edge(x, s[0]), edge(x + w, s[0]));
    let (top, bottom) = (edge(y, s[1]), edge(y + h, s[1]));
    for r in [
        [0., 0., s[0], top],
        [0., bottom, s[0], s[1] - bottom],
        [0., top, left, bottom - top],
        [right, top, s[0] - right, bottom - top],
    ] {
        if r[2] > 0. && r[3] > 0. {
            paint(snap, r, 0., &dim);
        }
    }
    let light = "#f4f4f1";
    outline(
        snap,
        [x.round() + 0.5, y.round() + 0.5, w.round(), h.round()],
        1.,
        light,
    );
    for v in [0., 0.5, 1.] {
        for u in [0., 0.5, 1.] {
            if (u, v) != (0.5, 0.5) {
                let r = [x + w * u - 4., y + h * v - 4., 8., 8.];
                paint(snap, r, 1.5, &rgba(light, 1.));
            }
        }
    }
}
