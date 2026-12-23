use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

mod eraser;

pub type Pt = [f64; 2];
pub type Rect = [f64; 4];
pub const CORAL: &str = "#ff855e";
pub const BG: &str = "#181a1f";
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct View {
    pub center: Pt,
    pub zoom: f64,
}
impl View {
    pub fn new() -> Self {
        Self {
            center: [0., 0.],
            zoom: 1.,
        }
    }
    pub fn world(self, p: Pt, s: Pt) -> Pt {
        [
            self.center[0] + (p[0] - s[0] / 2.) / self.zoom,
            self.center[1] + (p[1] - s[1] / 2.) / self.zoom,
        ]
    }
    pub fn screen(self, p: Pt, s: Pt) -> Pt {
        [
            (p[0] - self.center[0]) * self.zoom + s[0] / 2.,
            (p[1] - self.center[1]) * self.zoom + s[1] / 2.,
        ]
    }
    pub fn region(self, s: Pt) -> Rect {
        let [x, y] = self.world([0., 0.], s);
        [x, y, s[0] / self.zoom, s[1] / self.zoom]
    }
    pub fn fit([x, y, w, h]: Rect, s: Pt, margin: f64) -> Self {
        Self {
            center: [x + w / 2., y + h / 2.],
            zoom: ((s[0] - margin * 2.) / w.max(1.))
                .min((s[1] - margin * 2.) / h.max(1.))
                .clamp(0.001, 32.),
        }
    }
}
pub fn dist(a: Pt, b: Pt) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
const ARROW_WING: f64 = 4.5;
/// Open arrowhead polyline, with the tip in the middle.
pub fn arrow_head([a, b]: [Pt; 2], size: f64) -> [Pt; 3] {
    let ang = (b[1] - a[1]).atan2(b[0] - a[0]);
    let len = (size * ARROW_WING).min(dist(a, b) * 0.55);
    let wing = |v: f64| [b[0] - len * v.cos(), b[1] - len * v.sin()];
    [wing(ang - 0.55), b, wing(ang + 0.55)]
}
pub fn inside([x, y, w, h]: Rect, p: Pt, d: f64) -> bool {
    (x - d..=x + w + d).contains(&p[0]) && (y - d..=y + h + d).contains(&p[1])
}
fn segment(p: Pt, a: Pt, b: Pt) -> f64 {
    let [x, y] = [b[0] - a[0], b[1] - a[1]];
    let t = (((p[0] - a[0]) * x + (p[1] - a[1]) * y) / (x * x + y * y).max(1e-12)).clamp(0., 1.);
    dist(p, [a[0] + t * x, a[1] + t * y])
}
pub fn bounds(it: impl Iterator<Item = Rect>) -> Option<Rect> {
    it.reduce(|[x, y, w, h], [a, b, c, d]| {
        let (l, t) = (x.min(a), y.min(b));
        [l, t, (x + w).max(a + c) - l, (y + h).max(b + d) - t]
    })
}
pub fn valid_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
}
pub fn check_rect([x, y, w, h]: Rect) -> Result<()> {
    ensure!(
        x.abs() <= 1e7 && y.abs() <= 1e7 && (0.0..=1e6).contains(&w) && (0.0..=1e6).contains(&h),
        "invalid or excessive bounds"
    );
    Ok(())
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shape {
    Image {
        asset: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pixels: Option<[u32; 2]>,
        turns: u8,
        mirror: bool,
        /// Visible part as fractions of the stored file, before turns and mirror.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        crop: Option<Rect>,
    },
    Note {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_height: Option<f64>,
    },
    Stroke {
        points: Vec<Pt>,
    },
    Arrow {
        points: [Pt; 2],
    },
    Rect,
}
const WHOLE: Rect = [0., 0., 1., 1.];
/// Rotate a rectangle inside the unit square clockwise by quarter turns.
fn turn(mut r: Rect, turns: u8) -> Rect {
    for _ in 0..turns % 4 {
        let [x, y, w, h] = r;
        r = [1. - y - h, x, h, w];
    }
    r
}
fn flip([x, y, w, h]: Rect, mirror: bool) -> Rect {
    [if mirror { 1. - x - w } else { x }, y, w, h]
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub bounds: Rect,
    pub color: String,
    pub size: f64,
    #[serde(flatten)]
    pub shape: Shape,
}
impl Item {
    pub fn path(id: u64, shape: Shape, color: String, size: f64) -> Self {
        let mut a = Self {
            id,
            bounds: [0.; 4],
            shape,
            color,
            size,
        };
        a.rebound();
        a
    }
    fn points(&self) -> &[Pt] {
        match &self.shape {
            Shape::Stroke { points } => points,
            Shape::Arrow { points } => points,
            _ => &[],
        }
    }
    pub fn rebound(&mut self) {
        if let Some(r) = bounds(self.points().iter().map(|&[x, y]| [x, y, 0., 0.])) {
            self.bounds = r
        }
    }
    pub fn valid(&self) -> Result<()> {
        check_rect(self.bounds)?;
        ensure!(valid_color(&self.color), "use #rrggbb colors");
        ensure!(
            (0.05..=2000.).contains(&self.size),
            "invalid pen or font size"
        );
        match &self.shape {
            Shape::Image { asset, crop, .. } => {
                ensure!(crate::assets::valid_asset(asset), "invalid image key");
                if let Some([x, y, w, h]) = *crop {
                    let e = 1e-6;
                    ensure!(
                        x >= -e
                            && y >= -e
                            && w > 0.
                            && h > 0.
                            && x + w <= 1. + e
                            && y + h <= 1. + e,
                        "invalid crop"
                    );
                }
            }
            Shape::Note { text, .. } => ensure!(
                !text.trim().is_empty() && text.len() <= 8192 && !text.contains('\0'),
                "invalid note (1–8192 bytes)"
            ),
            Shape::Stroke { points } => ensure!(
                !points.is_empty() && points.len() <= 100000,
                "invalid point count"
            ),
            _ => {}
        }
        if self.points().is_empty() {
            ensure!(
                self.bounds[2] > 0. && self.bounds[3] > 0.,
                "width and height must be positive"
            )
        }
        Ok(())
    }
    pub fn hit(&self, p: Pt, t: f64) -> bool {
        let d = t + self.size / 2.;
        if !inside(self.bounds, p, d) {
            return false;
        }
        match &self.shape {
            Shape::Stroke { .. } | Shape::Arrow { .. } => {
                let pts = self.points();
                dist(pts[0], p) <= d || pts.windows(2).any(|a| segment(p, a[0], a[1]) <= d)
            }
            Shape::Rect => !inside(self.bounds, p, -d),
            // A 5 px hit halo can cover the adjacent thumbnail at overview zoom.
            Shape::Image { .. } | Shape::Note { .. } => inside(self.bounds, p, 0.),
        }
    }
    /// Caught by a selection rectangle. A drawn frame around other items only
    /// counts when its outline is reached, not when selecting inside it.
    pub fn touches(&self, [x, y, w, h]: Rect) -> bool {
        let [l, t, iw, ih] = self.bounds;
        let overlap = l <= x + w && x <= l + iw && t <= y + h && y <= t + ih;
        let within = l < x && t < y && x + w < l + iw && y + h < t + ih;
        overlap && !(matches!(self.shape, Shape::Rect) && within)
    }
    /// Where the whole image would be on the board if it were not cropped.
    pub fn full(&self) -> Option<Rect> {
        let Shape::Image {
            crop,
            turns,
            mirror,
            ..
        } = &self.shape
        else {
            return None;
        };
        let [x, y, w, h] = self.bounds;
        let [cx, cy, cw, ch] = flip(turn(crop.unwrap_or(WHOLE), *turns), *mirror);
        let (fw, fh) = (w / cw, h / ch);
        Some([x - cx * fw, y - cy * fh, fw, fh])
    }
    /// Keep only the given board region. None brings the whole image back.
    pub fn crop_to(&mut self, keep: Option<Rect>) -> Result<()> {
        let [x, y, w, h] = self.full().context("not an image")?;
        let [a, b, c, d] = keep.unwrap_or([x, y, w, h]);
        let (l, t) = (a.max(x), b.max(y));
        let (cw, ch) = ((a + c).min(x + w) - l, (b + d).min(y + h) - t);
        ensure!(
            cw > w * 1e-3 && ch > h * 1e-3,
            "The crop leaves nothing of the image"
        );
        let Shape::Image {
            crop,
            turns,
            mirror,
            ..
        } = &mut self.shape
        else {
            unreachable!()
        };
        let shown = [(l - x) / w, (t - y) / h, cw / w, ch / h];
        let whole = shown[2] > 0.9999 && shown[3] > 0.9999;
        *crop = (!whole).then(|| turn(flip(shown, *mirror), (4 - *turns % 4) % 4));
        self.bounds = [l, t, cw, ch];
        self.valid()
    }
    pub fn transform(&mut self, x: f64, y: f64, k: f64) {
        if let Shape::Note {
            min_height: Some(h),
            ..
        } = &mut self.shape
        {
            *h *= k;
        }
        let [ox, oy, w, h] = self.bounds;
        self.bounds = [x, y, w * k, h * k];
        if !matches!(self.shape, Shape::Image { .. }) {
            self.size *= k;
        }
        let pts: &mut [Pt] = match &mut self.shape {
            Shape::Stroke { points } => points,
            Shape::Arrow { points } => points,
            _ => &mut [],
        };
        for p in pts {
            *p = [x + (p[0] - ox) * k, y + (p[1] - oy) * k]
        }
    }
}
