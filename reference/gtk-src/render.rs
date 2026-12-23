use crate::board::*;
use anyhow::Result;
use cairo::{Context, Format, ImageSurface};
use gtk::pango;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

pub mod gpu;
mod overview;
pub use overview::Overview;

pub fn ink(c: &Context, col: &str) {
    let v = u32::from_str_radix(&col[1..], 16).unwrap_or_default();
    c.set_source_rgb(
        (v >> 16) as f64 / 255.,
        ((v >> 8) & 255) as f64 / 255.,
        (v & 255) as f64 / 255.,
    )
}
pub fn round(c: &Context, [x, y, w, h]: Rect, r: f64) {
    let r = r.min(w / 2.).min(h / 2.);
    c.new_sub_path();
    c.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.);
    c.arc(x + w - r, y + h - r, r, 0., FRAC_PI_2);
    c.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    c.arc(x + r, y + r, r, PI, 3. * FRAC_PI_2);
    c.close_path()
}
pub fn fill(c: &Context, r: Rect, radius: f64, col: &str) {
    round(c, r, radius);
    ink(c, col);
    let _ = c.fill();
}
pub fn line(c: &Context, pts: &[Pt], width: f64, col: &str) {
    if let Some(p) = pts.first() {
        c.move_to(p[0], p[1]);
        for &[x, y] in &pts[1..] {
            c.line_to(x, y)
        }
        ink(c, col);
        c.set_line_width(width);
        let _ = c.stroke();
    }
}
pub fn dot(c: &Context, [x, y]: Pt, r: f64, col: &str) {
    c.new_sub_path();
    c.arc(x, y, r, 0., TAU);
    ink(c, col);
    let _ = c.fill();
}
fn layout(c: &Context, t: &str, size: f64, bold: bool, width: Option<f64>) -> pango::Layout {
    let l = pangocairo::functions::create_layout(c);
    let mut f = pango::FontDescription::from_string(if bold { "Sans Bold" } else { "Sans" });
    f.set_absolute_size(size * pango::SCALE as f64);
    l.set_font_description(Some(&f));
    l.set_text(t);
    if let Some(w) = width {
        l.set_width((w * pango::SCALE as f64).round() as i32);
        l.set_wrap(pango::WrapMode::WordChar);
        l.set_spacing((size * 0.12 * pango::SCALE as f64) as i32);
    }
    l
}
pub fn label(c: &Context, p: Pt, t: &str, size: f64, bold: bool, center: bool, col: &str) {
    let l = layout(c, t, size, bold, None);
    let (w, h) = l.pixel_size();
    c.move_to(
        (p[0] - if center { w as f64 / 2. } else { 0. }).round(),
        (p[1] - h as f64 / 2.).round(),
    );
    ink(c, col);
    pangocairo::functions::show_layout(c, &l)
}
pub fn notice(c: &Context, width: f64, message: &str) {
    let l = layout(
        c,
        &message.replace(['\n', '\r', '\0'], " "),
        13.,
        false,
        None,
    );
    l.set_ellipsize(pango::EllipsizeMode::Middle);
    l.set_width(((width - 64.).max(1.) * pango::SCALE as f64) as i32);
    let (w, h) = l.pixel_size();
    let x = ((width - w as f64) / 2.).round();
    fill(
        c,
        [x - 14., 16., w as f64 + 28., h as f64 + 16.],
        5.,
        "#383b40",
    );
    ink(c, "#f4f4f1");
    c.move_to(x, 24.);
    pangocairo::functions::show_layout(c, &l);
}
fn wrap_width(width: f64, s: f64) -> f64 {
    ((width / s - 2.) * 20.).clamp(30., 1_000_000.)
}
pub fn note_bounds(
    [x, y]: Pt,
    t: &str,
    s: f64,
    width: Option<f64>,
    min_height: Option<f64>,
) -> Rect {
    let c = Context::new(ImageSurface::create(Format::ARgb32, 1, 1).unwrap()).unwrap();
    let l = layout(
        &c,
        t,
        20.,
        false,
        Some(wrap_width(width.unwrap_or(17. * s), s)),
    );
    let (w, h) = l.pixel_size();
    let width = width.unwrap_or_else(|| (w as f64 / 20. + 2.).max(5.) * s);
    [
        x,
        y,
        width.max(3.5 * s),
        ((h as f64 / 20. + 1.6) * s).max(min_height.unwrap_or(0.)),
    ]
}
pub fn note_ink(color: &str) -> &'static str {
    let v = u32::from_str_radix(&color[1..], 16).unwrap_or_default();
    if ((v >> 16) * 3 + ((v >> 8) & 255) * 6 + (v & 255)) > 1377 {
        "#201f22"
    } else {
        "#ffffff"
    }
}
/// Bilinear filtering is good enough down to half size, but no further.
pub fn oversized(w: i32, h: i32, target: f64) -> bool {
    w.max(h) > 32 && w.max(h) as f64 >= target * 2.
}
pub fn halve(src: &ImageSurface) -> Result<ImageSurface> {
    let (w, h) = (src.width(), src.height());
    let (a, b) = ((w + 1) / 2, (h + 1) / 2);
    let next = ImageSurface::create(Format::ARgb32, a, b)?;
    let ctx = Context::new(&next)?;
    ctx.scale(a as f64 / w as f64, b as f64 / h as f64);
    ctx.set_source_surface(src, 0., 0.)?;
    ctx.source().set_filter(cairo::Filter::Bilinear);
    ctx.set_operator(cairo::Operator::Source);
    ctx.paint()?;
    drop(ctx);
    Ok(next)
}
/// Lazily build a mip chain once per imported asset, not once per frame.
/// Halving each axis costs at most about 1/3 extra pixel storage for typical images.
pub struct ImageLevels(Vec<ImageSurface>);
impl ImageLevels {
    pub fn new(surface: ImageSurface) -> Self {
        Self(vec![surface])
    }
    pub fn at(&self, n: usize) -> &ImageSurface {
        &self.0[n]
    }
    pub fn into_full(mut self) -> ImageSurface {
        self.0.swap_remove(0)
    }
    pub fn bytes(&self) -> usize {
        self.0
            .iter()
            .map(|s| s.stride() as usize * s.height() as usize)
            .sum()
    }
    pub fn prepare(&mut self, target: f64) -> usize {
        let mut level = 0;
        loop {
            let src = &self.0[level];
            let (w, h) = (src.width(), src.height());
            if !oversized(w, h, target) {
                break;
            }
            if level + 1 == self.0.len() {
                let Ok(next) = halve(src) else { break };
                self.0.push(next);
            }
            level += 1;
        }
        level
    }
}
fn draw(c: &Context, i: &Item, surface: Option<&ImageSurface>, interactive: bool) {
    let [x, y, w, h] = i.bounds;
    let s = i.size;
    let col = &i.color;
    let _ = c.save();
    match &i.shape {
        Shape::Image {
            turns,
            mirror,
            crop,
            ..
        } => {
            if let Some(img) = surface {
                c.translate(x + w / 2., y + h / 2.);
                if *mirror {
                    c.scale(-1., 1.)
                }
                c.rotate(*turns as f64 * FRAC_PI_2);
                let (w, h) = if turns % 2 == 0 { (w, h) } else { (h, w) };
                c.translate(-w / 2., -h / 2.);
                let (iw, ih) = (img.width() as f64, img.height() as f64);
                let [cx, cy, cw, ch] = crop.unwrap_or([0., 0., 1., 1.]);
                c.scale(w / (cw * iw), h / (ch * ih));
                c.translate(-cx * iw, -cy * ih);
                let _ = c.set_source_surface(img, 0., 0.);
                c.source().set_extend(cairo::Extend::Pad);
                if interactive {
                    c.source().set_filter(cairo::Filter::Bilinear);
                }
                c.rectangle(cx * iw, cy * ih, cw * iw, ch * ih);
                let _ = c.fill();
            } else {
                fill(c, i.bounds, 4., "#572f39");
                label(
                    c,
                    [x + w / 2., y + h / 2.],
                    "Missing image",
                    14.,
                    true,
                    true,
                    "#ffffff",
                )
            }
        }
        Shape::Note { text, .. } => {
            fill(c, i.bounds, s * 0.35, col);
            c.translate(x + s, y + s * 0.8);
            c.scale(s / 20., s / 20.);
            // Measure and wrap at the same scale as note_bounds, independently of zoom.
            let _ = c.save();
            c.identity_matrix();
            let l = layout(c, text, 20., false, Some(wrap_width(w, s)));
            let _ = c.restore();
            ink(c, note_ink(col));
            c.move_to(0., 0.);
            pangocairo::functions::show_layout(c, &l)
        }
        Shape::Rect => {
            ink(c, col);
            c.rectangle(x, y, w, h);
            c.set_line_width(s);
            let _ = c.stroke();
        }
        Shape::Stroke { points } => {
            if points.len() == 1 {
                dot(c, points[0], s / 2., col)
            } else {
                line(c, points, s, col)
            }
        }
        Shape::Arrow { points } => {
            line(c, points, s, col);
            line(c, &arrow_head(*points, s), s, col)
        }
    }
    let _ = c.restore();
}
/// What the window shows on top of the board itself. Exports use none of it.
#[derive(Clone, Copy, Default)]
pub struct Overlays {
    pub grid: bool,
    pub selection: bool,
    /// Device pixels per logical pixel, if the target does not know. GTK records
    /// widget drawing at 1x and replays it at the scale of the monitor.
    pub scale: f64,
}
impl Overlays {
    fn pixel_ratio(self, c: &Context) -> f64 {
        c.target().device_scale().0.max(self.scale)
    }
}
pub fn canvas(c: &Context, b: &mut Board, s: Pt, view: View, overlays: Overlays) {
    scene(c, b, s, view, Pass::Canvas(overlays))
}
/// Render just the logical pixel under the pointer, before GTK effects or overlays.
pub fn sample(b: &mut Board, p: Pt) -> Result<String> {
    let mut view = b.doc.view;
    view.center = view.world(p.map(|v| v.floor() + 0.5), b.screen);
    let mut surface = ImageSurface::create(Format::ARgb32, 1, 1)?;
    let c = Context::new(&surface)?;
    scene(&c, b, [1., 1.], view, Pass::Sample);
    c.status()?;
    drop(c);
    let pixel = u32::from_ne_bytes(surface.data()?[..4].try_into()?);
    anyhow::ensure!(pixel >> 24 == 255, "Image unavailable or still loading");
    Ok(format!("#{:06x}", pixel & 0xffffff))
}
/// Resolution needed for an image; a crop still decodes the whole file.
fn wanted(i: &Item, scale: f64) -> f64 {
    let [_, _, w, h] = i.full().unwrap_or(i.bounds);
    w.max(h) * scale
}
/// Show the whole image, dimmed outside the part that will be kept.
pub fn cropping(c: &Context, b: &mut Board, s: Pt, view: View, overlays: Overlays, id: u64, keep: Rect) {
    let Ok(n) = b.index(id) else { return };
    let mut item = b.doc.items[n].clone();
    if item.crop_to(None).is_err() {
        return;
    }
    let Shape::Image { asset, .. } = &item.shape else {
        return;
    };
    let scale = view.zoom * overlays.pixel_ratio(c);
    let Some(img) = b.images.get(&b.storage, asset, wanted(&item, scale), true) else {
        return;
    };
    let [ox, oy] = view.screen([0., 0.], s);
    let _ = c.save();
    c.translate(ox, oy);
    c.scale(view.zoom, view.zoom);
    draw(c, &item, Some(img), true);
    let _ = c.restore();
    let [x, y] = view.screen([keep[0], keep[1]], s);
    let (w, h) = (keep[2] * view.zoom, keep[3] * view.zoom);
    c.set_fill_rule(cairo::FillRule::EvenOdd);
    c.rectangle(0., 0., s[0], s[1]);
    c.rectangle(x, y, w, h);
    c.set_source_rgba(0.06, 0.065, 0.08, 0.72);
    let _ = c.fill();
    c.set_fill_rule(cairo::FillRule::Winding);
    ink(c, "#f4f4f1");
    c.set_line_width(1.);
    c.rectangle(x.round() + 0.5, y.round() + 0.5, w.round(), h.round());
    let _ = c.stroke();
    for (u, v) in [
        (0., 0.),
        (0.5, 0.),
        (1., 0.),
        (0., 0.5),
        (1., 0.5),
        (0., 1.),
        (0.5, 1.),
        (1., 1.),
    ] {
        fill(c, [x + w * u - 4., y + h * v - 4., 8., 8.], 1.5, "#f4f4f1");
    }
}
/// A dark halo keeps the alignment line visible over light references.
pub fn guide(c: &Context, start: Pt, end: Pt) {
    let [x, y] = start.map(|p| p.floor() + 0.5);
    let [r, b] = end.map(|p| p.floor() + 0.5);
    if x == r {
        c.move_to(x, y - 6.);
        c.line_to(x, b + 6.);
    } else {
        c.move_to(x - 6., y);
        c.line_to(r + 6., y);
    }
    c.set_source_rgba(0., 0., 0., 0.45);
    c.set_line_width(3.);
    let _ = c.stroke_preserve();
    ink(c, "#68e1ff");
    c.set_line_width(1.);
    let _ = c.stroke();
}
pub fn marquee(c: &Context, [a, b]: Pt, [x, y]: Pt) {
    c.rectangle(a.min(x), b.min(y), (x - a).abs(), (y - b).abs());
    c.set_source_rgba(1., 0.52, 0.37, 0.12);
    let _ = c.fill_preserve();
    ink(c, CORAL);
    c.set_line_width(1.);
    let _ = c.stroke();
}
fn grid_step(zoom: f64) -> f64 {
    let step = 26. * 2f64.powf(zoom.log2().fract());
    if step < 19. { step * 2. } else { step }
}
enum Pass {
    Canvas(Overlays),
    Sample,
    Export(Option<u64>),
}
fn scene(c: &Context, b: &mut Board, s: Pt, view: View, pass: Pass) {
    // Only exports can block on image loading.
    let ui = !matches!(pass, Pass::Export(_));
    let sampling = matches!(pass, Pass::Sample);
    let overlays = match pass {
        Pass::Canvas(o) => o,
        _ => Overlays::default(),
    };
    let Overlays {
        grid, selection, ..
    } = overlays;
    let [w, h] = s;
    ink(c, BG);
    let _ = c.paint();
    c.set_line_join(cairo::LineJoin::Round);
    c.set_line_cap(cairo::LineCap::Round);
    let [ox, oy] = view.screen([0., 0.], s);
    let z = view.zoom;
    let pixel_ratio = overlays.pixel_ratio(c);
    if grid {
        let step = grid_step(z);
        let mut x = ox.rem_euclid(step);
        ink(c, "#30333a");
        while x < w {
            let mut y = oy.rem_euclid(step);
            while y < h {
                c.rectangle(x.floor(), y.floor(), 1.5, 1.5);
                y += step
            }
            x += step
        }
        let _ = c.fill();
    }
    let _ = c.save();
    c.translate(ox, oy);
    c.scale(z, z);
    for i in b.doc.items.iter() {
        if matches!(pass, Pass::Export(Some(id)) if id != i.id) {
            continue;
        }
        let [x, y, iw, ih] = i.bounds;
        let [a, d] = view.screen([x, y], s);
        let pad = if sampling && matches!(i.shape, Shape::Image { .. }) {
            0.
        } else {
            4. * i.size * z
        };
        if a >= w + pad || d >= h + pad || a + iw * z <= -pad || d + ih * z <= -pad {
            continue;
        }
        let mut img = None;
        if let Shape::Image { asset, .. } = &i.shape {
            let failed = b.images.failed(asset);
            img = b
                .images
                .get(&b.storage, asset, wanted(i, z * pixel_ratio), ui);
            if sampling && img.is_none() {
                // Mark the pixel unknown unless later layers completely cover it.
                c.set_operator(cairo::Operator::Clear);
                let _ = c.paint();
                c.set_operator(cairo::Operator::Over);
                continue;
            }
            if img.is_none() && !failed && ui {
                fill(c, i.bounds, 2., "#292d35");
                continue;
            }
        }
        draw(c, i, img, ui);
    }
    b.images.trim();
    let _ = c.restore();
    if selection {
        let chosen = b.chosen();
        let outline = |r: Rect, width: f64| {
            let [x, y] = view.screen([r[0], r[1]], s);
            c.rectangle(x - 4., y - 4., r[2] * z + 8., r[3] * z + 8.);
            c.set_line_width(width);
            ink(c, CORAL);
            let _ = c.stroke();
        };
        for &n in &chosen {
            outline(b.doc.items[n].bounds, 1.5);
        }
        let Some(all) = bounds(chosen.iter().map(|&n| b.doc.items[n].bounds)) else {
            return;
        };
        if chosen.len() > 1 {
            outline(all, 0.75);
        }
        let [a, d] = view.screen([all[0], all[1]], s);
        let (r, t) = (a + all[2] * z, d + all[3] * z);
        fill(c, [r - 1., t - 1., 11., 11.], 3., CORAL);
        if let [n] = chosen[..]
            && matches!(b.doc.items[n].shape, Shape::Note { .. })
        {
            fill(c, [r + 1., (d + t) / 2. - 8., 6., 16.], 3., CORAL);
            fill(c, [(a + r) / 2. - 8., t + 1., 16., 6.], 3., CORAL);
        }
    }
}
/// Whole-board export shared by the desktop and headless CLI.
pub fn export(b: &mut Board) -> Result<Vec<u8>> {
    let r = b.area().unwrap_or(b.doc.view.region(b.screen));
    let scale = (3200. / r[2].max(r[3]).max(1.)).min(2.);
    let s = [(r[2] * scale + 96.).ceil(), (r[3] * scale + 96.).ceil()];
    snapshot(b, s, View::fit(r, s, 48.))
}
pub fn snapshot(b: &mut Board, s: Pt, v: View) -> Result<Vec<u8>> {
    capture(b, s, v, None)
}
pub fn capture(b: &mut Board, s: Pt, v: View, only: Option<u64>) -> Result<Vec<u8>> {
    let surface = ImageSurface::create(Format::Rgb24, s[0] as i32, s[1] as i32)?;
    let c = Context::new(&surface)?;
    scene(&c, b, s, v, Pass::Export(only));
    let mut out = Vec::new();
    surface.write_to_png(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests;
