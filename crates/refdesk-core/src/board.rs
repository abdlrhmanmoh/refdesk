use crate::Extra;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, Serializer};

mod clean;
mod eraser;
mod media;
pub(crate) mod parse;
mod paths;
mod snap;
mod transform;

pub use clean::*;
pub use media::*;
pub use paths::*;
pub use snap::*;
pub use transform::*;

pub type Pt = [f64; 2];
pub type Rect = [f64; 4];
pub const CORAL: &str = "#ff855e";
pub const PAPER: &str = "#ffe4a1";
pub const BG: &str = "#181a1f";
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct View {
    pub center: Pt,
    pub zoom: f64,
}
/// How far a view zooms out and in, as in the GTK editor.
pub const ZOOM: [f64; 2] = [0.001, 32.];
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
                .clamp(ZOOM[0], ZOOM[1]),
        }
    }
}
pub fn dist(a: Pt, b: Pt) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
/// Turn a point clockwise (y points down) about `c`.
pub fn rotate([x, y]: Pt, c: Pt, degrees: f64) -> Pt {
    if degrees == 0. {
        return [x, y];
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (a, b) = (x - c[0], y - c[1]);
    [c[0] + a * cos - b * sin, c[1] + a * sin + b * cos]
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
/// The longest side of an item, in board units.
pub const LONGEST: f64 = 1e6;
pub fn check_rect([x, y, w, h]: Rect) -> Result<()> {
    ensure!(
        x.abs() <= 1e7
            && y.abs() <= 1e7
            && (0.0..=LONGEST).contains(&w)
            && (0.0..=LONGEST).contains(&h),
        "invalid or excessive bounds"
    );
    Ok(())
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shape {
    Image(Picture),
    /// `refdesk/2`. The file is under `videos/`; bounds, turns and crop work as for pictures.
    Video(Picture),
    /// `refdesk/2`. The file is under `models/`.
    Model(Box<Model>),
    Note {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_height: Option<f64>,
    },
    Stroke {
        points: Vec<Pt>,
        /// Pen width factor for every point, or empty for an even line.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pressure: Vec<f32>,
    },
    Arrow {
        points: [Pt; 2],
    },
    Rect,
    /// A kind this version does not know. `extra` holds the whole item; the
    /// other fields only keep it out of sight and out of reach.
    #[serde(skip)]
    Unknown,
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
/// `Deserialize` is written out in `board/parse.rs`: a derived `flatten` of
/// `shape` is several times slower on large boards. A new field has to be added
/// there too.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(remote = "Self")]
pub struct Item {
    pub id: u64,
    pub bounds: Rect,
    #[serde(default = "paper")]
    pub color: String,
    #[serde(default = "one")]
    pub size: f64,
    /// Clockwise degrees about the centre of `bounds`. Strokes and arrows bake
    /// rotation into their points instead, so theirs is always 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rot: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub gray: bool,
    /// A note without its paper: only its words, in `color`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub plain: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    /// Items sharing a number are selected and moved together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u64>,
    #[serde(flatten)]
    pub shape: Shape,
    /// Fields only a newer version knows. They stay with the item and its copies.
    #[serde(flatten)]
    pub extra: Extra,
}
impl Serialize for Item {
    fn serialize<S: Serializer>(&self, out: S) -> Result<S::Ok, S::Error> {
        match self.shape {
            Shape::Unknown => self.extra.serialize(out),
            _ => Self::serialize(self, out),
        }
    }
}
fn paper() -> String {
    PAPER.into()
}
fn one() -> f64 {
    1.
}
fn is_zero(v: &f64) -> bool {
    *v == 0.
}
fn is_one(v: &f64) -> bool {
    *v == 1.
}
fn is_false(v: &bool) -> bool {
    !v
}
impl Item {
    pub fn new(id: u64, shape: Shape, bounds: Rect, color: impl Into<String>, size: f64) -> Self {
        Self {
            id,
            bounds,
            color: color.into(),
            size,
            rot: 0.,
            opacity: 1.,
            gray: false,
            plain: false,
            locked: false,
            hidden: false,
            group: None,
            shape,
            extra: Extra::default(),
        }
    }
    /// An item of a kind this version does not know, as it is in the file. It is
    /// hidden and locked, which is what everything that shows, selects or
    /// changes items goes by. The id is 0 when there is none to read.
    pub(crate) fn unknown(raw: Extra) -> Self {
        let id = raw.get("id").and_then(|id| id.as_u64()).unwrap_or(0);
        let mut item = Self::new(id, Shape::Unknown, [0.; 4], PAPER, 1.);
        (item.hidden, item.locked, item.extra) = (true, true, raw);
        item
    }
    pub(crate) fn renumber(&mut self, id: u64) {
        self.id = id;
        if self.is_unknown() {
            let id = ("id".to_owned(), id.into());
            self.extra.extend([id].into_iter().collect());
        }
    }
    pub fn is_unknown(&self) -> bool {
        matches!(self.shape, Shape::Unknown)
    }
    /// A stroke or arrow, whose bounds follow from its points.
    pub fn path(id: u64, shape: Shape, color: impl Into<String>, size: f64) -> Self {
        let mut a = Self::new(id, shape, [0.; 4], color, size);
        a.rebound();
        a
    }
    pub fn picture(&self) -> Option<&Picture> {
        match &self.shape {
            Shape::Image(p) | Shape::Video(p) => Some(p),
            _ => None,
        }
    }
    pub fn picture_mut(&mut self) -> Option<&mut Picture> {
        match &mut self.shape {
            Shape::Image(p) | Shape::Video(p) => Some(p),
            _ => None,
        }
    }
    pub fn model(&self) -> Option<&Model> {
        match &self.shape {
            Shape::Model(m) => Some(m),
            _ => None,
        }
    }
    /// Pictures, videos and models: items backed by a file, which never recolor.
    pub fn is_media(&self) -> bool {
        matches!(
            self.shape,
            Shape::Image(_) | Shape::Video(_) | Shape::Model(_)
        )
    }
    /// Strokes and arrows.
    pub fn is_path(&self) -> bool {
        matches!(self.shape, Shape::Stroke { .. } | Shape::Arrow { .. })
    }
    /// Main file, with the archive folder it lives in.
    pub fn asset(&self) -> Option<(AssetKind, &str)> {
        match &self.shape {
            Shape::Image(p) => Some((AssetKind::Image, &p.asset)),
            Shape::Video(p) => Some((AssetKind::Video, &p.asset)),
            Shape::Model(m) => Some((AssetKind::Model, &m.asset)),
            _ => None,
        }
    }
    /// Every file this item needs, including the original behind a cut-out and
    /// what a newer version's fields may name. Only `asset` has to be there.
    pub fn assets(&self) -> impl Iterator<Item = (AssetKind, &str)> {
        let cut = match &self.shape {
            Shape::Image(p) => p.cut.as_deref(),
            _ => None,
        };
        self.asset()
            .into_iter()
            .chain(cut.map(|key| (AssetKind::Image, key)))
            .chain(self.extras().flat_map(Extra::files))
    }
    /// All that a newer version put on this item.
    pub fn extras(&self) -> impl Iterator<Item = &Extra> {
        let model = self.model().into_iter().flat_map(Model::extras);
        std::iter::once(&self.extra).chain(model)
    }
    pub fn extras_mut(&mut self) -> impl Iterator<Item = &mut Extra> {
        let model = match &mut self.shape {
            Shape::Model(m) => Some(m.extras_mut()),
            _ => None,
        };
        std::iter::once(&mut self.extra).chain(model.into_iter().flatten())
    }
    pub fn center(&self) -> Pt {
        let [x, y, w, h] = self.bounds;
        [x + w / 2., y + h / 2.]
    }
    /// The corners as seen on the board, clockwise from the item's top left.
    pub fn corners(&self) -> [Pt; 4] {
        let [x, y, w, h] = self.bounds;
        let c = self.center();
        [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(|p| rotate(p, c, self.rot))
    }
    /// Upright box around the item as rotated, without pen width.
    pub fn outline(&self) -> Rect {
        if self.rot == 0. {
            return self.bounds;
        }
        bounds(self.corners().into_iter().map(|[x, y]| [x, y, 0., 0.])).unwrap()
    }
    /// How far a line is painted beyond the item's bounds: half its width.
    pub fn half_line(&self) -> f64 {
        match self.shape {
            Shape::Stroke { .. } | Shape::Arrow { .. } | Shape::Rect => self.size / 2.,
            _ => 0.,
        }
    }
    /// The outline with the width of the line: what the frame and the handles of
    /// a selection go around.
    pub fn framed(&self) -> Rect {
        let [x, y, w, h] = self.outline();
        let half = self.half_line();
        [x - half, y - half, w + 2. * half, h + 2. * half]
    }
    /// Upright box around everything the item paints.
    pub fn ink_bounds(&self) -> Rect {
        let pad = match self.shape {
            Shape::Stroke { .. } | Shape::Rect => self.size,
            Shape::Arrow { .. } => 4. * self.size,
            _ => 0.,
        };
        let [x, y, w, h] = self.outline();
        [x - pad, y - pad, w + 2. * pad, h + 2. * pad]
    }
    fn points(&self) -> &[Pt] {
        match &self.shape {
            Shape::Stroke { points, .. } => points,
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
        if self.is_unknown() {
            return Ok(());
        }
        check_rect(self.bounds)?;
        ensure!(valid_color(&self.color), "use #rrggbb colors");
        ensure!(
            (0.05..=2000.).contains(&self.size),
            "invalid pen or font size"
        );
        ensure!(self.rot.is_finite(), "invalid rotation");
        ensure!((0.0..=1.).contains(&self.opacity), "invalid opacity");
        match &self.shape {
            Shape::Image(p) | Shape::Video(p) => {
                let kind = self.asset().unwrap().0;
                ensure!(kind.valid(&p.asset), "invalid image key");
                ensure!(
                    p.cut.as_deref().is_none_or(crate::assets::valid_asset),
                    "invalid cut-out key"
                );
                if let Some([x, y, w, h]) = p.crop {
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
            Shape::Model(m) => {
                ensure!(AssetKind::Model.valid(&m.asset), "invalid model key");
                m.valid()?;
            }
            Shape::Note { text, .. } => ensure!(
                !text.trim().is_empty() && text.len() <= 8192 && !text.contains('\0'),
                "invalid note (1–8192 bytes)"
            ),
            Shape::Stroke { points, pressure } => ensure!(
                !points.is_empty()
                    && points.len() <= 100000
                    && (pressure.is_empty() || pressure.len() == points.len())
                    && pressure.iter().all(|p| (0.0..=10.).contains(p)),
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
        let p = rotate(p, self.center(), -self.rot);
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
            _ => inside(self.bounds, p, 0.),
        }
    }
    /// Caught by a selection rectangle. A drawn frame around other items only
    /// counts when its outline is reached, not when selecting inside it.
    pub fn touches(&self, [x, y, w, h]: Rect) -> bool {
        let [l, t, iw, ih] = self.outline();
        let overlap = l <= x + w && x <= l + iw && t <= y + h && y <= t + ih;
        let within = l < x && t < y && x + w < l + iw && y + h < t + ih;
        overlap && !(matches!(self.shape, Shape::Rect) && within)
    }
    /// Where the whole image would be if it were not cropped, before `rot`.
    pub fn full(&self) -> Option<Rect> {
        let Picture {
            crop,
            turns,
            mirror,
            ..
        } = self.picture()?;
        let [x, y, w, h] = self.bounds;
        let [cx, cy, cw, ch] = flip(turn(crop.unwrap_or(WHOLE), *turns), *mirror);
        let (fw, fh) = (w / cw, h / ch);
        Some([x - cx * fw, y - cy * fh, fw, fh])
    }
    /// Where a part of the picture's file, given in fractions of it, is on the
    /// board, before `rot`. The inverse of what [`Item::crop_to`] stores.
    pub fn file_region(&self, part: Rect) -> Option<Rect> {
        let Picture { turns, mirror, .. } = self.picture()?;
        let [x, y, w, h] = self.full()?;
        let [px, py, pw, ph] = flip(turn(part, *turns), *mirror);
        Some([x + px * w, y + py * h, pw * w, ph * h])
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
        let Some(Picture {
            crop,
            turns,
            mirror,
            ..
        }) = self.picture_mut()
        else {
            unreachable!()
        };
        let shown = [(l - x) / w, (t - y) / h, cw / w, ch / h];
        let whole = shown[2] > 0.9999 && shown[3] > 0.9999;
        *crop = (!whole)
            .then(|| turn(flip(shown, *mirror), (4 - *turns % 4) % 4).map(|v| v.clamp(0., 1.)));
        // A rotated item turns about its centre, which the crop moves. Shift it
        // so that the remaining pixels stay where they were.
        let from = self.center();
        let to = [l + cw / 2., t + ch / 2.];
        let [nx, ny] = rotate(to, from, self.rot);
        self.bounds = [l + nx - to[0], t + ny - to[1], cw, ch];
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
        if !self.is_media() {
            self.size *= k;
        }
        let pts: &mut [Pt] = match &mut self.shape {
            Shape::Stroke { points, .. } => points,
            Shape::Arrow { points } => points,
            _ => &mut [],
        };
        for p in pts {
            *p = [x + (p[0] - ox) * k, y + (p[1] - oy) * k]
        }
    }
}
