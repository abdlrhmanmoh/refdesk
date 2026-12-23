//! One item on a pixmap, as `drawItem` of the web version draws it.
use refdesk_core::{Item, Pt, Rect, Shape, arrow_head, rotate};
use refdesk_text::{Command, Mark, Raster, note_ink};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, IntSize, LineCap, LineJoin, Paint, Path,
    PathBuilder, Pattern, Pixmap, PixmapMut, PixmapPaint, PixmapRef, SpreadMode, Stroke, Transform,
};

/// Board to pixel: `p * zoom + offset`.
#[derive(Clone, Copy)]
pub(crate) struct Camera {
    pub zoom: f64,
    pub offset: Pt,
}
impl Camera {
    pub fn pixel(self, [x, y]: Pt) -> Pt {
        [
            x * self.zoom + self.offset[0],
            y * self.zoom + self.offset[1],
        ]
    }
}

fn rgb(color: &str) -> [u8; 3] {
    let v = color
        .get(1..)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .unwrap_or_default();
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

pub(crate) fn solid(color: &str, opacity: f64) -> Paint<'static> {
    let [r, g, b] = rgb(color);
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, (opacity.clamp(0., 1.) * 255.).round() as u8);
    paint.anti_alias = true;
    paint
}

pub(crate) fn background(color: &str) -> Color {
    let [r, g, b] = rgb(color);
    Color::from_rgba8(r, g, b, 255)
}

fn round_stroke(width: f64) -> Stroke {
    Stroke {
        width: width as f32,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

/// A rectangle with circular corners, `radius` in the same units.
fn rounded([x, y, w, h]: [f32; 4], radius: f32) -> Option<Path> {
    let r = radius.min(w / 2.).min(h / 2.).max(0.);
    // Control points for a quarter circle.
    let k = r * (1. - 0.552_285);
    let (right, bottom) = (x + w, y + h);
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(right - r, y);
    p.cubic_to(right - k, y, right, y + k, right, y + r);
    p.line_to(right, bottom - r);
    p.cubic_to(right, bottom - k, right - k, bottom, right - r, bottom);
    p.line_to(x + r, bottom);
    p.cubic_to(x + k, bottom, x, bottom - k, x, bottom - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + k, x + k, y, x + r, y);
    p.close();
    p.finish()
}

/// Strokes, arrows and rectangles. Each is a single fill, so that a translucent
/// one has no darker places where it crosses itself.
pub(crate) fn path_item(canvas: &mut PixmapMut, item: &Item, camera: Camera) {
    let paint = solid(&item.color, item.opacity);
    let width = item.size * camera.zoom;
    let center = item.center();
    let px = |p: Pt| {
        let [x, y] = camera.pixel(rotate(p, center, item.rot));
        (x as f32, y as f32)
    };
    let mut path = PathBuilder::new();
    let line = |path: &mut PathBuilder, points: &[Pt]| {
        for (n, &p) in points.iter().enumerate() {
            let (x, y) = px(p);
            if n == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
    };
    match &item.shape {
        Shape::Stroke { points, pressure } if points.len() == 1 => {
            let (x, y) = px(points[0]);
            let r = width / 2. * pressure.first().map_or(1., |&p| f64::from(p));
            path.push_circle(x, y, r as f32);
            if let Some(path) = path.finish() {
                canvas.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            return;
        }
        Shape::Stroke { points, pressure } if pressure.len() == points.len() => {
            // One outline for each segment, filled together.
            for (p, f) in points.windows(2).zip(pressure.windows(2)) {
                let width = width * f64::from(f[0] + f[1]) / 2.;
                let mut segment = PathBuilder::new();
                line(&mut segment, p);
                let outline = segment
                    .finish()
                    .filter(|_| width > 0.)
                    .and_then(|s| s.stroke(&round_stroke(width), 1.));
                if let Some(outline) = outline {
                    path.push_path(&outline);
                }
            }
            if let Some(path) = path.finish() {
                canvas.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            return;
        }
        Shape::Stroke { points, .. } => {
            let Some(&first) = points.first() else { return };
            let (x, y) = px(first);
            path.move_to(x, y);
            // Gentle bends are rounded, real corners stay sharp.
            for n in points.windows(3) {
                let [a, b, c] = [n[0], n[1], n[2]];
                let (ux, uy) = (b[0] - a[0], b[1] - a[1]);
                let (vx, vy) = (c[0] - b[0], c[1] - b[1]);
                if (ux * vy - uy * vx).atan2(ux * vx + uy * vy).abs() > 0.6 {
                    let (x, y) = px(b);
                    path.line_to(x, y);
                } else {
                    let (lu, lv) = (ux.hypot(uy), vx.hypot(vy));
                    let k = lu.min(lv) / 2.;
                    let (lu, lv) = (lu.max(f64::MIN_POSITIVE), lv.max(f64::MIN_POSITIVE));
                    let (x, y) = px([b[0] - ux / lu * k, b[1] - uy / lu * k]);
                    path.line_to(x, y);
                    let (cx, cy) = px(b);
                    let (x, y) = px([b[0] + vx / lv * k, b[1] + vy / lv * k]);
                    path.quad_to(cx, cy, x, y);
                }
            }
            let (x, y) = px(points[points.len() - 1]);
            path.line_to(x, y);
        }
        Shape::Arrow { points } => {
            line(&mut path, points);
            line(&mut path, &arrow_head(*points, item.size));
        }
        Shape::Rect => {
            let [x, y, w, h] = item.bounds;
            line(&mut path, &[[x, y], [x + w, y], [x + w, y + h], [x, y + h]]);
            path.close();
        }
        _ => return,
    }
    if let Some(path) = path.finish() {
        canvas.stroke_path(
            &path,
            &paint,
            &round_stroke(width),
            Transform::identity(),
            None,
        );
    }
}

/// Maps a `w` by `h` bitmap onto the box of `item`, turned by its `rot`.
fn onto(item: &Item, camera: Camera, [x, y, w, h]: Rect, size: [u32; 2]) -> Transform {
    let at = |p| camera.pixel(rotate(p, item.center(), item.rot));
    let o = at([x, y]);
    let right = at([x + w, y]);
    let down = at([x, y + h]);
    let [pw, ph] = size.map(f64::from);
    Transform::from_row(
        ((right[0] - o[0]) / pw) as f32,
        ((right[1] - o[1]) / pw) as f32,
        ((down[0] - o[0]) / ph) as f32,
        ((down[1] - o[1]) / ph) as f32,
        o[0] as f32,
        o[1] as f32,
    )
}

fn stretch(
    canvas: &mut PixmapMut,
    bitmap: PixmapRef,
    transform: Transform,
    opacity: f64,
    blend: BlendMode,
) {
    let Some(rect) =
        tiny_skia::Rect::from_xywh(0., 0., bitmap.width() as f32, bitmap.height() as f32)
    else {
        return;
    };
    let paint = Paint {
        shader: Pattern::new(
            bitmap,
            SpreadMode::Pad,
            FilterQuality::Bilinear,
            opacity.clamp(0., 1.) as f32,
            Transform::identity(),
        ),
        blend_mode: blend,
        anti_alias: true,
        ..Paint::default()
    };
    canvas.fill_path(
        &PathBuilder::from_rect(rect),
        &paint,
        FillRule::Winding,
        transform,
        None,
    );
}

pub(crate) fn picture(canvas: &mut PixmapMut, item: &Item, camera: Camera, bitmap: PixmapRef) {
    let size = [bitmap.width(), bitmap.height()];
    let transform = onto(item, camera, item.bounds, size);
    stretch(
        canvas,
        bitmap,
        transform,
        item.opacity,
        BlendMode::SourceOver,
    );
}

/// Cut the item's box out of the picture, so that nothing under it shows.
pub(crate) fn hole(canvas: &mut PixmapMut, item: &Item, camera: Camera) {
    let Some(mut pixel) = Pixmap::new(1, 1) else {
        return;
    };
    pixel.fill(Color::BLACK);
    let transform = onto(item, camera, item.bounds, [1, 1]);
    stretch(canvas, pixel.as_ref(), transform, 1., BlendMode::Clear);
}

/// Draw something that lives in the box of `item` (a note, a placeholder) with
/// the item's rotation and opacity. `paint` gets a canvas and the pixel where
/// the box's top left falls on it.
pub(crate) fn boxed(
    canvas: &mut PixmapMut,
    item: &Item,
    camera: Camera,
    paint: impl FnOnce(&mut PixmapMut, Pt),
) {
    let [x, y, w, h] = item.bounds;
    let z = camera.zoom;
    if item.rot == 0. && item.opacity >= 1. {
        return paint(canvas, camera.pixel([x, y]));
    }
    // Only the part of the box that reaches the canvas is drawn.
    let (cw, ch) = (f64::from(canvas.width()), f64::from(canvas.height()));
    let center = item.center();
    let seen = refdesk_core::bounds([[0., 0.], [cw, 0.], [cw, ch], [0., ch]].into_iter().map(
        |p| {
            let board = [(p[0] - camera.offset[0]) / z, (p[1] - camera.offset[1]) / z];
            let [a, b] = rotate(board, center, -item.rot);
            [a, b, 0., 0.]
        },
    ));
    let Some([sx, sy, sw, sh]) = seen else { return };
    // In pixels from the box's top left, on whole pixels, with a clear rim.
    let low = |from: f64| (from * z).floor().max(0.) - 1.;
    let high = |to: f64, side: f64| (to * z).ceil().min((side * z).ceil()) + 1.;
    let (mut left, mut top) = (low(sx - x), low(sy - y));
    let (right, bottom) = (high(sx + sw - x, w), high(sy + sh - y, h));
    let (lw, lh) = (right - left, bottom - top);
    if !(lw >= 3. && lh >= 3.) {
        return;
    }
    if item.rot == 0. {
        // Keep the glyphs where they would fall without the layer.
        let o = camera.pixel([x, y]);
        left -= (o[0] + left) - (o[0] + left).floor();
        top -= (o[1] + top) - (o[1] + top).floor();
    }
    let spare = f64::from(u8::from(item.rot == 0.));
    let Some(mut layer) = Pixmap::new((lw + spare) as u32, (lh + spare) as u32) else {
        return;
    };
    paint(&mut layer.as_mut(), [-left, -top]);
    if item.rot == 0. {
        let o = camera.pixel([x, y]);
        let paint = PixmapPaint {
            opacity: item.opacity as f32,
            ..PixmapPaint::default()
        };
        canvas.draw_pixmap(
            (o[0] + left).round() as i32,
            (o[1] + top).round() as i32,
            layer.as_ref(),
            &paint,
            Transform::identity(),
            None,
        );
    } else {
        let area = [
            x + left / z,
            y + top / z,
            f64::from(layer.width()) / z,
            f64::from(layer.height()) / z,
        ];
        let transform = onto(item, camera, area, [layer.width(), layer.height()]);
        stretch(
            canvas,
            layer.as_ref(),
            transform,
            item.opacity,
            BlendMode::SourceOver,
        );
    }
}

/// Coverage or color pixels over the canvas, inside `clip` (left, top, right, bottom).
fn blit(
    canvas: &mut PixmapMut,
    image: &refdesk_text::GlyphImage,
    [x, y]: [i32; 2],
    ink: [u8; 3],
    alpha: u32,
    clip: [i32; 4],
) {
    let stride = canvas.width() as usize * 4;
    let (w, h) = (image.width as i32, image.height as i32);
    let data = canvas.data_mut();
    for row in (clip[1] - y).max(0)..(clip[3] - y).min(h) {
        for col in (clip[0] - x).max(0)..(clip[2] - x).min(w) {
            let n = (row * w + col) as usize;
            let (color, cover) = if image.color {
                let p = &image.data[n * 4..n * 4 + 4];
                ([p[0], p[1], p[2]], u32::from(p[3]))
            } else {
                (ink, u32::from(image.data[n]))
            };
            let a = (cover * alpha + 127) / 255;
            if a == 0 {
                continue;
            }
            let at = (y + row) as usize * stride + (x + col) as usize * 4;
            let to = &mut data[at..at + 4];
            for (d, s) in to.iter_mut().zip(color.into_iter().chain([255])) {
                *d = ((u32::from(s) * a + u32::from(*d) * (255 - a) + 127) / 255) as u8;
            }
        }
    }
}

/// Pieces of one glyph or line of glyphs, painted in `ink` at `alpha`.
struct Ink {
    color: [u8; 3],
    alpha: f64,
    clip: [i32; 4],
}

fn glyph(canvas: &mut PixmapMut, raster: Raster, ink: &Ink) {
    let [r, g, b] = ink.color;
    match raster {
        Raster::Image { image, at, zoom } if zoom == 1. => {
            let alpha = (ink.alpha * 255.).round() as u32;
            let at = at.map(|v| v.round() as i32);
            blit(canvas, &image, at, ink.color, alpha, ink.clip);
        }
        Raster::Image { image, at, zoom } => {
            let data = if image.color {
                image.data.chunks_exact(4).flat_map(premultiplied).collect()
            } else {
                image
                    .data
                    .iter()
                    .flat_map(|&a| premultiplied(&[r, g, b, a]))
                    .collect()
            };
            let size = IntSize::from_wh(image.width, image.height);
            let Some(bitmap) = size.and_then(|s| Pixmap::from_vec(data, s)) else {
                return;
            };
            let paint = PixmapPaint {
                opacity: ink.alpha as f32,
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            let to = Transform::from_row(zoom, 0., 0., zoom, at[0], at[1]);
            canvas.draw_pixmap(0, 0, bitmap.as_ref(), &paint, to, None);
        }
        Raster::Path { commands, at } => {
            let mut path = PathBuilder::new();
            for command in commands {
                let x = |x: f32| at[0] + x;
                let y = |y: f32| at[1] - y;
                match command {
                    Command::MoveTo(a) => path.move_to(x(a.x), y(a.y)),
                    Command::LineTo(a) => path.line_to(x(a.x), y(a.y)),
                    Command::QuadTo(a, b) => path.quad_to(x(a.x), y(a.y), x(b.x), y(b.y)),
                    Command::CurveTo(a, b, c) => {
                        path.cubic_to(x(a.x), y(a.y), x(b.x), y(b.y), x(c.x), y(c.y))
                    }
                    Command::Close => path.close(),
                }
            }
            if let Some(path) = path.finish() {
                let mut paint = Paint::default();
                paint.set_color_rgba8(r, g, b, (ink.alpha * 255.).round() as u8);
                canvas.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
}

fn premultiplied(p: &[u8]) -> [u8; 4] {
    let a = u16::from(p[3]);
    let m = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
    [m(p[0]), m(p[1]), m(p[2]), p[3]]
}

/// A note with its paper, its top left at pixel `at` and `scale` pixels per
/// board unit along each axis. Without rotation or opacity.
pub(crate) fn note(canvas: &mut PixmapMut, item: &Item, at: Pt, scale: [f64; 2]) {
    if let Some(layout) = refdesk_text::note_layout(item) {
        note_as(canvas, item, &layout, at, scale);
    }
}

/// A note with its text laid out as `layout`, formatted or as typed.
pub(crate) fn note_as(
    canvas: &mut PixmapMut,
    item: &Item,
    layout: &refdesk_text::Layout,
    at: Pt,
    scale: [f64; 2],
) {
    let [_, _, w, h] = item.bounds;
    let s = item.size;
    let [sx, sy] = scale;
    let board = Transform::from_row(sx as f32, 0., 0., sy as f32, at[0] as f32, at[1] as f32);
    if let Some(paper) = rounded([0., 0., w as f32, h as f32], (s * 0.35) as f32) {
        let paint = solid(&item.color, 1.);
        canvas.fill_path(&paper, &paint, FillRule::Winding, board, None);
    }
    let ink = note_ink(&item.color);
    let k = s / 20.;
    let origin = [at[0] + s * sx, at[1] + s * 0.8 * sy];
    let units = Transform::from_row(
        (k * sx) as f32,
        0.,
        0.,
        (k * sy) as f32,
        origin[0] as f32,
        origin[1] as f32,
    );
    let clip = [
        at[0].floor().max(0.) as i32,
        at[1].floor().max(0.) as i32,
        (at[0] + w * sx).ceil().min(f64::from(canvas.width())) as i32,
        (at[1] + h * sy).ceil().min(f64::from(canvas.height())) as i32,
    ];
    for line in &layout.lines {
        let y = |v: f32| origin[1] + f64::from(v) * k * sy;
        // A line's letters stay within a line's height of it.
        if y(line.y + 2. * line.h) < f64::from(clip[1]) || y(line.y - line.h) > f64::from(clip[3]) {
            continue;
        }
        let side = |v: f32| if line.rtl { layout.width - v } else { v };
        let solid_ink = solid(ink, 1.);
        if line.mark == Some(Mark::Dot) {
            let mut p = PathBuilder::new();
            p.push_circle(side(6.), line.y + line.h * 0.52, 2.6);
            if let Some(dot) = p.finish() {
                canvas.fill_path(&dot, &solid_ink, FillRule::Winding, units, None);
            }
        }
        if let Some(mark @ (Mark::Todo | Mark::Done)) = line.mark {
            let cx = side(8.);
            if let Some(frame) = rounded([cx - 8., line.y + 5., 16., 16.], 4.) {
                if mark == Mark::Done {
                    canvas.fill_path(&frame, &solid_ink, FillRule::Winding, units, None);
                } else {
                    canvas.stroke_path(&frame, &solid_ink, &round_stroke(1.6), units, None);
                }
            }
            if mark == Mark::Done {
                let mut p = PathBuilder::new();
                p.move_to(cx - 4., line.y + 13.5);
                p.line_to(cx - 1., line.y + 16.5);
                p.line_to(cx + 4.5, line.y + 9.5);
                if let Some(tick) = p.finish() {
                    let paper = solid(&item.color, 1.);
                    canvas.stroke_path(&tick, &paper, &round_stroke(2.2), units, None);
                }
            }
        }
        let done = line.mark == Some(Mark::Done);
        let fade = if done { 0.55 } else { 1. };
        let letters = Ink {
            color: rgb(ink),
            alpha: fade,
            clip,
        };
        // Glyph sizes follow the horizontal scale; keep baselines on the vertical one.
        let drift = f64::from(line.baseline()) * k * (sy - sx);
        let from = [origin[0] as f32, (origin[1] + drift) as f32];
        for g in &line.glyphs {
            if let Some(raster) = layout.raster(line, g, from, (k * sx) as f32) {
                glyph(canvas, raster, &letters);
            }
        }
        for run in line.runs.iter().filter(|r| r.link.is_some() || done) {
            let under = line.baseline() + if done { -6. } else { 3. };
            let rect = tiny_skia::Rect::from_xywh(run.x, under - 0.6, run.w, 1.2);
            if let Some(rect) = rect {
                canvas.fill_rect(rect, &solid(ink, fade), units, None);
            }
        }
    }
}

/// The box of an item whose file cannot be drawn, with a word about why.
pub(crate) fn placeholder(
    canvas: &mut PixmapMut,
    item: &Item,
    at: Pt,
    zoom: f64,
    fill: &str,
    label: &str,
) {
    let [_, _, w, h] = item.bounds;
    let z = zoom as f32;
    let frame = [
        at[0] as f32,
        at[1] as f32,
        (w * zoom) as f32,
        (h * zoom) as f32,
    ];
    if let Some(frame) = rounded(frame, 4.) {
        let paint = solid(fill, 1.);
        canvas.fill_path(
            &frame,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    if label.is_empty() || w.min(h) * zoom <= 40. {
        return;
    }
    let layout = refdesk_text::source_layout(label, 1e6);
    let Some(line) = layout.lines.first().filter(|l| l.w > 0.) else {
        return;
    };
    let px = (13. / z).min(w as f32 * 0.055) * z;
    let scale = (px / 20.).min(frame[2] * 0.92 / line.w);
    let origin = [
        frame[0] + frame[2] / 2. - (line.x + line.w / 2.) * scale,
        frame[1] + frame[3] / 2. + (7. - line.baseline()) * scale,
    ];
    let ink = Ink {
        color: [255; 3],
        alpha: 1.,
        clip: [0, 0, canvas.width() as i32, canvas.height() as i32],
    };
    for g in &line.glyphs {
        if let Some(raster) = layout.raster(line, g, origin, scale) {
            glyph(canvas, raster, &ink);
        }
    }
}
