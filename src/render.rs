use crate::board::*;
use anyhow::Result;
use cairo::{Context, Format, ImageSurface};
use gtk::pango;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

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
            if w.max(h) <= 32 || (w.max(h) as f64) < target * 2. {
                break;
            }
            if level + 1 == self.0.len() {
                let (a, b) = ((w + 1) / 2, (h + 1) / 2);
                let Ok(next) = ImageSurface::create(Format::ARgb32, a, b) else {
                    break;
                };
                let Ok(ctx) = Context::new(&next) else { break };
                ctx.scale(a as f64 / w as f64, b as f64 / h as f64);
                if ctx.set_source_surface(src, 0., 0.).is_err() {
                    break;
                }
                ctx.source().set_filter(cairo::Filter::Bilinear);
                ctx.set_operator(cairo::Operator::Source);
                if ctx.paint().is_err() {
                    break;
                }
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
        Shape::Image { turns, mirror, .. } => {
            if let Some(img) = surface {
                c.translate(x + w / 2., y + h / 2.);
                if *mirror {
                    c.scale(-1., 1.)
                }
                c.rotate(*turns as f64 * FRAC_PI_2);
                let (w, h) = if turns % 2 == 0 { (w, h) } else { (h, w) };
                c.translate(-w / 2., -h / 2.);
                c.scale(w / img.width() as f64, h / img.height() as f64);
                let _ = c.set_source_surface(img, 0., 0.);
                c.source().set_extend(cairo::Extend::Pad);
                if interactive {
                    c.source().set_filter(cairo::Filter::Bilinear);
                }
                c.rectangle(0., 0., img.width() as f64, img.height() as f64);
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
            let [a, b] = *points;
            let ang = (b[1] - a[1]).atan2(b[0] - a[0]);
            let len = (s * 4.5).min(dist(a, b) * 0.55);
            let wing = |v: f64| [b[0] - len * v.cos(), b[1] - len * v.sin()];
            line(c, &[wing(ang - 0.55), b, wing(ang + 0.55)], s, col)
        }
    }
    let _ = c.restore();
}
pub fn canvas(c: &Context, b: &mut Board, s: Pt, view: View, grid: bool, selection: bool) {
    scene(c, b, s, view, Some((grid, selection)), None)
}
// The interactive cache must stay asynchronous even when the UI is hidden.
fn scene(
    c: &Context,
    b: &mut Board,
    s: Pt,
    view: View,
    overlays: Option<(bool, bool)>,
    only: Option<u64>,
) {
    let ui = overlays.is_some();
    let (grid, selection) = overlays.unwrap_or_default();
    let [w, h] = s;
    ink(c, BG);
    let _ = c.paint();
    c.set_line_join(cairo::LineJoin::Round);
    c.set_line_cap(cairo::LineCap::Round);
    let [ox, oy] = view.screen([0., 0.], s);
    let z = view.zoom;
    let pixel_ratio = c.target().device_scale().0;
    if grid {
        let step = 26. * 2f64.powf(z.log2().fract());
        let step = if step < 19. { step * 2. } else { step };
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
    for i in &b.doc.items {
        if only.is_some_and(|id| id != i.id) {
            continue;
        }
        let [x, y, iw, ih] = i.bounds;
        let [a, d] = view.screen([x, y], s);
        let pad = 4. * i.size * z;
        if a > w + pad || d > h + pad || a + iw * z < -pad || d + ih * z < -pad {
            continue;
        }
        let mut img = None;
        if let Shape::Image { asset, .. } = &i.shape {
            let failed = b.images.failed(asset);
            img = b
                .images
                .get(&b.storage, asset, iw.max(ih) * z * pixel_ratio, ui);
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
        if let Some(i) = b.doc.items.iter().find(|i| Some(i.id) == b.selected) {
            let [x, y, iw, ih] = i.bounds;
            let [a, d] = view.screen([x, y], s);
            let (r, t) = (a + iw * z, d + ih * z);
            c.rectangle(a - 4., d - 4., iw * z + 8., ih * z + 8.);
            c.set_line_width(1.5);
            ink(c, CORAL);
            let _ = c.stroke();
            fill(c, [r - 1., t - 1., 11., 11.], 3., CORAL);
            if matches!(i.shape, Shape::Note { .. }) {
                fill(c, [r + 1., (d + t) / 2. - 8., 6., 16.], 3., CORAL);
                fill(c, [(a + r) / 2. - 8., t + 1., 16., 6.], 3., CORAL);
            }
        }
    }
}
pub fn snapshot(b: &mut Board, s: Pt, v: View) -> Result<Vec<u8>> {
    capture(b, s, v, None)
}
pub fn capture(b: &mut Board, s: Pt, v: View, only: Option<u64>) -> Result<Vec<u8>> {
    let surface = ImageSurface::create(Format::Rgb24, s[0] as i32, s[1] as i32)?;
    let c = Context::new(&surface)?;
    scene(&c, b, s, v, None, only);
    let mut out = Vec::new();
    surface.write_to_png(&mut out)?;
    Ok(out)
}
