//! Turns items into instances. One instance layout and one pipeline draw every
//! kind, so mixed neighbours stay in one draw call. Nothing here depends on the
//! camera: moving it never re-encodes anything.
use bytemuck::{Pod, Zeroable};
use refdesk_core::{Item, Pt, Shape, arrow_head, rotate};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct Instance {
    /// The anchor, split so that the shader subtracts the camera in integers.
    /// Plain f32 positions would jitter by whole pixels at x = 1e7 and zoom 32.
    pub cell: [i32; 2],
    pub frac: [f32; 2],
    pub a: [f32; 4],
    pub b: [f32; 4],
    pub c: [f32; 2],
    pub color: [u8; 4],
    pub kind: u32,
}

// Keep in step with shader.wgsl.
pub(crate) const SEGMENT: u32 = 0;
pub(crate) const FRAME: u32 = 1;
pub(crate) const SOLID: u32 = 2;
pub(crate) const ATLAS: u32 = 3;
pub(crate) const EXTERNAL: u32 = 4;
pub(crate) const BACKGROUND: u32 = 5;
pub(crate) const GRID: u32 = 6;
pub(crate) const DIM: u32 = 7;
pub(crate) const MASKED: u32 = 8;
const TURNS: u32 = 4;
const MIRROR: u32 = 1 << 6;
pub(crate) const GRAY: u32 = 1 << 7;
const HAS_PREV: u32 = 1 << 8;
const HAS_NEXT: u32 = 1 << 9;
const SNAP: u32 = 1 << 10;
const LEVELS: u32 = 11;
const LAYER: u32 = 15;

/// Corner radius of a waiting picture, in logical pixels (negative: the shader
/// does not scale it with the board).
const PLACEHOLDER_RADIUS: f32 = -4.;
pub(crate) const PENDING: &str = "#292d35";
pub(crate) const FAILED: &str = "#4a3036";

/// What a media item or note shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Tex {
    Pending,
    Failed,
    Shown(Shown),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shown {
    /// `ATLAS` or `EXTERNAL`.
    pub kind: u32,
    pub layer: u32,
    pub levels: u32,
    /// The whole picture as origin and size in texture coordinates.
    pub region: [f32; 4],
    /// Board units covered by a note's picture, which is rounded up to pixels.
    pub covers: Option<[f64; 2]>,
}

pub(crate) fn rgb(color: &str) -> [u8; 3] {
    let v = color
        .get(1..)
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .unwrap_or_default();
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}
fn rgba(color: &str, alpha: f64) -> [u8; 4] {
    let [r, g, b] = rgb(color);
    [r, g, b, (alpha.clamp(0., 1.) * 255.).round() as u8]
}
/// The same rule the notes use to pick black or white ink.
pub(crate) fn light(color: &str) -> bool {
    let [r, g, b] = rgb(color).map(u32::from);
    r * 3 + g * 6 + b > 1377
}

pub(crate) fn anchor(p: Pt) -> ([i32; 2], [f32; 2]) {
    let p = p.map(|v| v.clamp(-1e9, 1e9));
    let cell = p.map(f64::floor);
    (
        cell.map(|v| v as i32),
        [(p[0] - cell[0]) as f32, (p[1] - cell[1]) as f32],
    )
}
impl Instance {
    pub fn at(p: Pt, kind: u32, color: [u8; 4]) -> Self {
        let (cell, frac) = anchor(p);
        Self {
            cell,
            frac,
            color,
            kind,
            ..Self::default()
        }
    }
}

/// Whether an item's strokes have to be composed through a coverage mask, so
/// that overlapping segments do not add up to a darker color.
pub(crate) fn needs_mask(item: &Item, instances: usize) -> bool {
    item.opacity < 1. && item.is_path() && instances > 1
}

/// Round gentle bends as `strokePath` in the web painter does; real corners
/// stay sharp. The curves are split finely enough to look smooth at any zoom.
pub(crate) fn flatten(points: &[Pt], out: &mut Vec<Pt>) {
    out.clear();
    let Some((&first, rest)) = points.split_first() else {
        return;
    };
    out.push(first);
    for w in points.windows(3) {
        let [a, b, c] = [w[0], w[1], w[2]];
        let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
        let bend = (u[0] * v[1] - u[1] * v[0])
            .atan2(u[0] * v[0] + u[1] * v[1])
            .abs();
        let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
        let k = lu.min(lv) / 2.;
        // A curve that stays within a tenth of a unit of the corner is the corner.
        if bend > 0.6 || k * bend / 4. < 0.1 {
            out.push(b);
            continue;
        }
        let s = [b[0] - u[0] / lu * k, b[1] - u[1] / lu * k];
        let e = [b[0] + v[0] / lv * k, b[1] + v[1] / lv * k];
        let steps = (bend / 0.08).ceil().max(2.) as usize;
        out.push(s);
        for n in 1..=steps {
            let t = n as f64 / steps as f64;
            let q = |i: usize| (1. - t) * (1. - t) * s[i] + 2. * t * (1. - t) * b[i] + t * t * e[i];
            out.push([q(0), q(1)]);
        }
    }
    if let Some(&last) = rest.last() {
        out.push(last);
    }
}

/// One capsule for each segment. `radius` gives the pen's half width at a point.
fn polyline(points: &[Pt], radius: impl Fn(usize) -> f64, color: [u8; 4], out: &mut Vec<Instance>) {
    let rel = |p: Pt, from: Pt| [(p[0] - from[0]) as f32, (p[1] - from[1]) as f32];
    if let [only] = points {
        let mut dot = Instance::at(*only, SEGMENT, color);
        let r = radius(0) as f32;
        (dot.b[2], dot.b[3]) = (r, r);
        out.push(dot);
        return;
    }
    let last = points.len().saturating_sub(1);
    for n in 0..last {
        let (p, q) = (points[n], points[n + 1]);
        let prev = if n > 0 { n - 1 } else { n };
        let next = if n + 1 < last { n + 2 } else { n + 1 };
        let mut kind = SEGMENT;
        if n > 0 {
            kind |= HAS_PREV;
        }
        if n + 1 < last {
            kind |= HAS_NEXT;
        }
        let mut s = Instance::at(p, kind, color);
        let [dx, dy] = rel(q, p);
        let [px, py] = rel(points[prev], p);
        let [nx, ny] = rel(points[next], p);
        s.a = [dx, dy, px, py];
        s.b = [nx, ny, radius(n) as f32, radius(n + 1) as f32];
        s.c = [radius(prev) as f32, radius(next) as f32];
        out.push(s);
    }
}

/// A textured, or rounded solid, rectangle `size` large about `center`.
fn quad(center: Pt, size: [f64; 2], rot: f64, kind: u32, color: [u8; 4]) -> Instance {
    let mut q = Instance::at(center, kind, color);
    let (sin, cos) = rot.to_radians().sin_cos();
    q.a = [
        (size[0] / 2.) as f32,
        (size[1] / 2.) as f32,
        cos as f32,
        sin as f32,
    ];
    q
}
fn textured(q: &mut Instance, t: Shown) {
    q.kind |= t.kind | t.levels.min(15) << LEVELS | t.layer << LAYER;
    q.b = t.region;
}

/// Append the item's instances. Hidden items have none; media and notes have
/// exactly one, so a texture arriving never moves anything else.
pub(crate) fn encode(item: &Item, tex: Tex, scratch: &mut Vec<Pt>, out: &mut Vec<Instance>) {
    if item.hidden {
        return;
    }
    let [x, y, w, h] = item.bounds;
    let gray = if item.gray { GRAY } else { 0 };
    let color = rgba(&item.color, item.opacity);
    match &item.shape {
        // Always hidden.
        Shape::Unknown => {}
        Shape::Image(_) | Shape::Video(_) | Shape::Model(_) => {
            let q = match tex {
                Tex::Shown(mut t) => {
                    let mut q = quad(item.center(), [w, h], item.rot, gray, color);
                    if let Some(p) = item.picture() {
                        let [cx, cy, cw, ch] = p.crop.unwrap_or([0., 0., 1., 1.]).map(|v| v as f32);
                        let [u, v, du, dv] = t.region;
                        t.region = [u + cx * du, v + cy * dv, cw * du, ch * dv];
                        q.kind |= u32::from(p.turns % 4) << TURNS;
                        if p.mirror {
                            q.kind |= MIRROR;
                        }
                    }
                    textured(&mut q, t);
                    q
                }
                Tex::Pending | Tex::Failed => {
                    let fill = if tex == Tex::Failed { FAILED } else { PENDING };
                    let fill = rgba(fill, item.opacity);
                    let mut q = quad(item.center(), [w, h], item.rot, SOLID | gray, fill);
                    q.c[0] = PLACEHOLDER_RADIUS;
                    q
                }
            };
            out.push(q);
        }
        Shape::Note { .. } => {
            let q = match tex {
                Tex::Shown(t) => {
                    let [cw, ch] = t.covers.unwrap_or([w, h]);
                    let center = rotate([x + cw / 2., y + ch / 2.], item.center(), item.rot);
                    let mut q = quad(center, [cw, ch], item.rot, gray, color);
                    // Upright text stays sharp on whole pixels.
                    if item.rot == 0. {
                        q.kind |= SNAP;
                    }
                    textured(&mut q, t);
                    q
                }
                // The paper alone, until the writing has been drawn.
                Tex::Pending | Tex::Failed => {
                    let mut q = quad(item.center(), [w, h], item.rot, SOLID | gray, color);
                    q.c[0] = (item.size * 0.35) as f32;
                    q
                }
            };
            out.push(q);
        }
        Shape::Rect => {
            let mut q = Instance::at(item.center(), FRAME | gray, color);
            let (sin, cos) = item.rot.to_radians().sin_cos();
            q.a = [
                (w / 2.) as f32,
                (h / 2.) as f32,
                (item.size / 2.) as f32,
                0.,
            ];
            q.b = [cos as f32, sin as f32, 0., 0.];
            out.push(q);
        }
        Shape::Stroke { points, pressure } => {
            let start = out.len();
            let half = item.size / 2.;
            // Bake a rotation that a stroke should not have, as the CPU would draw it.
            let c = item.center();
            let turned: Vec<Pt>;
            let points: &[Pt] = if item.rot == 0. {
                points
            } else {
                turned = points.iter().map(|&p| rotate(p, c, item.rot)).collect();
                &turned
            };
            if !pressure.is_empty() && pressure.len() == points.len() {
                polyline(points, |n| half * f64::from(pressure[n]), color, out);
            } else {
                flatten(points, scratch);
                polyline(scratch, |_| half, color, out);
            }
            for s in &mut out[start..] {
                s.kind |= gray;
            }
        }
        Shape::Arrow { points } => {
            let start = out.len();
            let half = item.size / 2.;
            let c = item.center();
            let shaft = points.map(|p| rotate(p, c, item.rot));
            polyline(&shaft, |_| half, color, out);
            polyline(&arrow_head(shaft, item.size), |_| half, color, out);
            for s in &mut out[start..] {
                s.kind |= gray;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_the_vertex_attributes() {
        assert_eq!(size_of::<Instance>(), 64);
    }
    #[test]
    fn anchors_keep_fractions_far_from_the_origin() {
        let (cell, frac) = anchor([1e7 + 0.03125, -1e7 - 0.25]);
        assert_eq!(cell, [10_000_000, -10_000_001]);
        assert_eq!(frac, [0.03125, 0.75]);
    }
    #[test]
    fn gentle_bends_are_rounded_and_corners_kept() {
        let mut out = vec![];
        // A right angle stays a corner.
        flatten(&[[0., 0.], [100., 0.], [100., 100.]], &mut out);
        assert_eq!(out, [[0., 0.], [100., 0.], [100., 100.]]);
        // A gentle one is replaced by a quadratic between the segment middles.
        let c = [100. + 100. * 0.5f64.cos(), 100. * 0.5f64.sin()];
        flatten(&[[0., 0.], [100., 0.], c], &mut out);
        assert!(out.len() > 4 && !out.contains(&[100., 0.]));
        assert_eq!((out[0], out[1]), ([0., 0.], [50., 0.]));
        assert_eq!(out[out.len() - 1], c);
        // Dense pen input is left alone.
        let dense = [[0., 0.], [1., 0.], [2., 0.1], [3., 0.3]];
        flatten(&dense, &mut out);
        assert_eq!(out, dense);
    }
}
