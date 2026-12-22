use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashSet, fs, path::PathBuf, sync::Arc};

mod eraser;
mod navigation;
mod saves;

pub use navigation::Navigation;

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
    /// Width controls wrapping; height is a minimum so text never gets cropped.
    pub fn reflow(&mut self, width: Option<f64>, height: Option<f64>) -> Result<()> {
        let Shape::Note { text, min_height } = &mut self.shape else {
            bail!("not a note")
        };
        let w = width.unwrap_or(self.bounds[2]);
        ensure!(w > 0. && w <= 1e6, "note width must be positive");
        if let Some(h) = height {
            ensure!((0.0..=1e6).contains(&h), "invalid note height");
            *min_height = (h > 0.).then_some(h);
        }
        self.bounds = crate::render::note_bounds(
            [self.bounds[0], self.bounds[1]],
            text,
            self.size,
            Some(w),
            *min_height,
        );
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
fn pen() -> f64 {
    3.
}
fn font() -> f64 {
    18.
}
fn accent() -> String {
    CORAL.into()
}
fn paper() -> String {
    "#ffe4a1".into()
}
#[derive(Deserialize, Debug)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    Image {
        path: PathBuf,
        x: f64,
        y: f64,
        width: Option<f64>,
    },
    Note {
        x: f64,
        y: f64,
        text: String,
        width: Option<f64>,
        height: Option<f64>,
        #[serde(default = "paper")]
        color: String,
        #[serde(default = "font")]
        size: f64,
    },
    Stroke {
        points: Vec<Pt>,
        #[serde(default = "accent")]
        color: String,
        #[serde(default = "pen")]
        size: f64,
    },
    Arrow {
        points: [Pt; 2],
        #[serde(default = "accent")]
        color: String,
        #[serde(default = "pen")]
        size: f64,
    },
    Rect {
        bounds: Rect,
        #[serde(default = "accent")]
        color: String,
        #[serde(default = "pen")]
        size: f64,
    },
    Transform {
        id: u64,
        x: Option<f64>,
        y: Option<f64>,
        scale: Option<f64>,
    },
    Update {
        id: u64,
        text: Option<String>,
        color: Option<String>,
        width: Option<f64>,
        height: Option<f64>,
        size: Option<f64>,
    },
    /// bounds is the board region to keep; without it the whole image returns.
    Crop {
        id: u64,
        bounds: Option<Rect>,
    },
    Arrange {
        ids: Vec<u64>,
        how: crate::arrange::How,
    },
    Rotate {
        id: u64,
    },
    Mirror {
        id: u64,
    },
    Front {
        id: u64,
    },
    Back {
        id: u64,
    },
    Delete {
        id: u64,
    },
}
fn format_version() -> String {
    "refdesk/1".to_owned()
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Document {
    #[serde(default = "format_version")]
    pub format: String,
    /// The writer and renderers keep immutable snapshots. Only an edit which
    /// shares its predecessor (e.g. with undo) needs to copy the list.
    pub items: Arc<Vec<Item>>,
    #[serde(default, skip_serializing_if = "Navigation::is_empty")]
    pub navigation: Arc<Navigation>,
    pub next: u64,
    pub view: View,
    pub revision: u64,
}
impl Document {
    pub fn items_mut(&mut self) -> &mut Vec<Item> {
        Arc::make_mut(&mut self.items)
    }
}
/// Undo stores only the changed span, not a copy of thousands of unchanged items.
#[derive(Default)]
pub struct Patch {
    start: usize,
    remove: usize,
    insert: Vec<Item>,
    navigation: Option<Arc<Navigation>>,
}
impl Patch {
    fn between(before: Arc<Vec<Item>>, after: &[Item]) -> Self {
        let start = before.iter().zip(after).take_while(|(a, b)| a == b).count();
        let tail = before[start..]
            .iter()
            .rev()
            .zip(after[start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let len = before.len() - start - tail;
        let mut insert = Vec::with_capacity(len);
        match Arc::try_unwrap(before) {
            Ok(items) => insert.extend(items.into_iter().skip(start).take(len)),
            Err(items) => insert.extend_from_slice(&items[start..start + len]),
        }
        Self {
            start,
            remove: after.len() - start - tail,
            insert,
            navigation: None,
        }
    }
    fn apply(mut self, doc: &mut Document) -> Self {
        if let Some(previous) = &mut self.navigation {
            std::mem::swap(previous, &mut doc.navigation);
        }
        // Never break sharing of the item snapshot for a metadata-only edit.
        if self.remove != 0 || !self.insert.is_empty() {
            let remove = self.insert.len();
            self.insert = doc
                .items_mut()
                .splice(self.start..self.start + self.remove, self.insert)
                .collect();
            self.remove = remove;
        }
        self
    }
}
pub struct Board {
    pub doc: Document,
    pub storage: crate::archive::Storage,
    pub root: PathBuf,
    pub images: crate::assets::Cache,
    pub undo: Vec<Patch>,
    pub redo: Vec<Patch>,
    pub selection: Vec<u64>,
    pub screen: Pt,
    writer: Option<saves::Writer>,
    pub(crate) defer_saves: bool,
}
impl Board {
    pub fn open(root: PathBuf) -> Result<Self> {
        let (storage, doc) = if root.is_file() {
            crate::archive::Package::open(root)?
        } else {
            fs::create_dir_all(root.join("images"))?;
            let file = root.join("board.json");
            let (doc, stamp) = if file.try_exists()? {
                let mut input = fs::File::open(file)?;
                let stamp = crate::platform::stamp(&input.metadata()?);
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut input, &mut bytes)?;
                let doc = serde_json::from_slice(&bytes)
                    .context("Cannot read board; original left intact")?;
                (doc, Some(stamp))
            } else {
                (Self::empty(), None)
            };
            let storage =
                crate::archive::Storage::Folder(root, Arc::new(std::sync::Mutex::new(stamp)));
            (storage, doc)
        };
        ensure!(doc.format == format_version(), "unsupported project format");
        let mut seen = HashSet::new();
        for i in doc.items.iter() {
            ensure!(seen.insert(i.id) && i.id < doc.next, "invalid item id");
            i.valid()?;
        }
        ensure!(doc.view.zoom > 0., "invalid viewport");
        doc.navigation.validate(&seen)?;
        Ok(Self::from_document(storage, doc))
    }
    pub fn empty() -> Document {
        Document {
            format: format_version(),
            items: Arc::default(),
            navigation: Arc::default(),
            next: 1,
            view: View::new(),
            revision: 0,
        }
    }
    pub fn from_document(storage: crate::archive::Storage, doc: Document) -> Self {
        Self {
            doc,
            root: storage.path().to_owned(),
            storage,
            images: Default::default(),
            undo: vec![],
            redo: vec![],
            selection: vec![],
            screen: [1100., 740.],
            writer: None,
            defer_saves: false,
        }
    }
    pub fn keep_history_assets(&self, keep: &mut HashSet<String>) {
        for i in self.undo.iter().chain(&self.redo).flat_map(|p| &p.insert) {
            if let Shape::Image { asset, .. } = &i.shape {
                keep.insert(asset.clone());
            }
        }
    }
    pub fn alloc(&mut self) -> u64 {
        let id = self.doc.next;
        self.doc.next += 1;
        id
    }
    pub fn index(&self, id: u64) -> Result<usize> {
        self.doc
            .items
            .iter()
            .position(|i| i.id == id)
            .context("unknown item id")
    }
    /// The selected item, only when there is exactly one.
    pub fn selected(&self) -> Option<u64> {
        match self.selection[..] {
            [id] => Some(id),
            _ => None,
        }
    }
    /// Positions of the selected items, back to front.
    pub fn chosen(&self) -> Vec<usize> {
        let ids: HashSet<u64> = self.selection.iter().copied().collect();
        if ids.is_empty() {
            return vec![];
        }
        (0..self.doc.items.len())
            .filter(|&n| ids.contains(&self.doc.items[n].id))
            .collect()
    }
    fn prune_selection(&mut self) {
        if !self.selection.is_empty() {
            self.selection = self
                .chosen()
                .into_iter()
                .map(|n| self.doc.items[n].id)
                .collect();
        }
    }
    /// Copies share the stored image file, so duplicating is cheap.
    pub fn duplicate(&mut self, offset: f64) -> Result<()> {
        let chosen = self.chosen();
        ensure!(!chosen.is_empty(), "Select something first");
        let prev = self.doc.items.clone();
        let mut ids = vec![];
        for n in chosen {
            let mut i = prev[n].clone();
            i.id = self.alloc();
            i.transform(i.bounds[0] + offset, i.bounds[1] + offset, 1.);
            ids.push(i.id);
            self.doc.items_mut().push(i);
        }
        self.commit(prev)?;
        self.selection = ids;
        Ok(())
    }
    pub fn area(&self) -> Option<Rect> {
        bounds(self.doc.items.iter().map(|i| {
            let [x, y, w, h] = i.bounds;
            let p = match i.shape {
                Shape::Stroke { .. } | Shape::Rect => i.size,
                Shape::Arrow { .. } => 4. * i.size,
                _ => 0.,
            };
            [x - p, y - p, w + 2. * p, h + 2. * p]
        }))
    }
    pub fn focus(&mut self, id: Option<u64>) -> Result<()> {
        let region = if let Some(id) = id {
            Some(self.doc.items[self.index(id)?].bounds)
        } else {
            self.area()
        };
        self.doc.view = region
            .map(|r| View::fit(r, self.screen, 48.))
            .unwrap_or_else(View::new);
        if let Some(id) = id {
            self.selection = vec![id]
        }
        Ok(())
    }
    /// Frame whatever is selected, or everything.
    pub fn focus_selection(&mut self) {
        let items = &self.doc.items;
        if let Some(r) = bounds(self.chosen().iter().map(|&n| items[n].bounds)).or(self.area()) {
            self.doc.view = View::fit(r, self.screen, 48.);
        }
    }
    pub fn commit(&mut self, prev: Arc<Vec<Item>>) -> Result<()> {
        if let Err(e) = self.doc.items.iter().try_for_each(Item::valid) {
            self.doc.items = prev;
            return Err(e);
        }
        let mut undo = Patch::between(prev, &self.doc.items);
        self.doc.prune_groups(&mut undo);
        self.record(undo)?;
        self.prune_selection();
        Ok(())
    }
    fn record(&mut self, undo: Patch) -> Result<()> {
        self.doc.revision += 1;
        if let Err(e) = self.save() {
            self.doc.revision -= 1;
            undo.apply(&mut self.doc);
            return Err(e);
        }
        self.undo.push(undo);
        if self.undo.len() > 60 {
            self.undo.remove(0);
        }
        self.redo.clear();
        Ok(())
    }
    pub fn history(&mut self, redo: bool) -> Result<()> {
        let stack = if redo { &mut self.redo } else { &mut self.undo };
        let next = stack.pop().context("Nothing to restore")?;
        let old = next.apply(&mut self.doc);
        self.doc.revision += 1;
        if let Err(e) = self.save() {
            self.doc.revision -= 1;
            let failed = old.apply(&mut self.doc);
            if redo {
                self.redo.push(failed)
            } else {
                self.undo.push(failed)
            }
            return Err(e);
        }
        if redo {
            self.undo.push(old)
        } else {
            self.redo.push(old)
        }
        self.prune_selection();
        Ok(())
    }
    fn create(&mut self, op: Op) -> Result<Item> {
        let id = self.alloc();
        let i = match op {
            Op::Image { path, x, y, width } => {
                crate::assets::from_path(self.storage.staging(), id, &path, [x, y], width)?
            }
            Op::Note {
                x,
                y,
                text,
                color,
                size,
                width,
                height,
            } => {
                ensure!(
                    text.len() <= 8192 && !text.contains('\0') && (1.0..=300.).contains(&size),
                    "invalid text or font size"
                );
                ensure!(
                    width.is_none_or(|w| w > 0. && w <= 1e6)
                        && height.is_none_or(|h| (0.0..=1e6).contains(&h)),
                    "invalid note dimensions"
                );
                let min_height = height.filter(|h| *h > 0.);
                let bounds = crate::render::note_bounds([x, y], &text, size, width, min_height);
                Item {
                    id,
                    shape: Shape::Note { text, min_height },
                    color,
                    size,
                    bounds,
                }
            }
            Op::Stroke {
                points,
                color,
                size,
            } => Item::path(id, Shape::Stroke { points }, color, size),
            Op::Arrow {
                points,
                color,
                size,
            } => Item::path(id, Shape::Arrow { points }, color, size),
            Op::Rect {
                bounds,
                color,
                size,
            } => Item {
                id,
                bounds,
                color,
                size,
                shape: Shape::Rect,
            },
            _ => unreachable!(),
        };
        i.valid()?;
        Ok(i)
    }
    fn arrange(&mut self, ids: &[u64], how: crate::arrange::How) -> Result<u64> {
        let first = *ids.first().context("ids must not be empty")?;
        let mut at = ids
            .iter()
            .map(|&id| self.index(id))
            .collect::<Result<Vec<_>>>()?;
        at.sort_unstable();
        at.dedup();
        let items = self.doc.items_mut();
        let plan = crate::arrange::plan(&at.iter().map(|&n| &items[n]).collect::<Vec<_>>(), how);
        for (n, ([x, y], k)) in at.into_iter().zip(plan) {
            items[n].transform(x, y, k);
            items[n].valid()?;
        }
        Ok(first)
    }
    fn apply(&mut self, op: Op) -> Result<u64> {
        if let Op::Arrange { ids, how } = &op {
            return self.arrange(ids, *how);
        }
        let id = match &op {
            Op::Transform { id, .. }
            | Op::Update { id, .. }
            | Op::Crop { id, .. }
            | Op::Rotate { id }
            | Op::Mirror { id }
            | Op::Front { id }
            | Op::Back { id }
            | Op::Delete { id } => *id,
            _ => {
                let a = self.create(op)?;
                let id = a.id;
                self.doc.items_mut().push(a);
                return Ok(id);
            }
        };
        let n = self.index(id)?;
        let items = self.doc.items_mut();
        let i = &mut items[n];
        let [x, y, w, h] = i.bounds;
        match op {
            Op::Transform {
                x: nx,
                y: ny,
                scale,
                ..
            } => {
                let k = scale.unwrap_or(1.);
                ensure!(k > 0., "scale must be positive");
                i.transform(nx.unwrap_or(x), ny.unwrap_or(y), k);
                i.valid()?
            }
            Op::Update {
                text,
                color,
                width,
                height,
                size,
                ..
            } => {
                if let Some(c) = color {
                    i.color = c
                }
                if text.is_some() || width.is_some() || height.is_some() || size.is_some() {
                    if let Some(s) = size {
                        ensure!((1.0..=300.).contains(&s), "invalid font size");
                        i.size = s;
                    }
                    if let Some(t) = text {
                        let Shape::Note { text, .. } = &mut i.shape else {
                            bail!("not a note")
                        };
                        *text = t;
                    }
                    i.valid()?;
                    i.reflow(width, height)?;
                }
                i.valid()?
            }
            Op::Crop { bounds, .. } => i.crop_to(bounds)?,
            Op::Rotate { .. } => {
                let Shape::Image { turns, .. } = &mut i.shape else {
                    bail!("not an image")
                };
                *turns = (*turns + 1) % 4;
                i.bounds = [x + (w - h) / 2., y + (h - w) / 2., h, w]
            }
            Op::Mirror { .. } => {
                let Shape::Image { mirror, .. } = &mut i.shape else {
                    bail!("not an image")
                };
                *mirror = !*mirror
            }
            Op::Delete { .. } => {
                items.remove(n);
            }
            Op::Front { .. } => {
                let a = items.remove(n);
                items.push(a)
            }
            Op::Back { .. } => {
                let a = items.remove(n);
                items.insert(0, a)
            }
            _ => unreachable!(),
        }
        Ok(id)
    }
    pub fn edit(&mut self, ops: Vec<Op>) -> Result<Vec<u64>> {
        ensure!(!ops.is_empty(), "expected at least one operation");
        let before = self.doc.items.clone();
        let next = self.doc.next;
        let mut ids = Vec::new();
        for op in ops {
            match self.apply(op) {
                Ok(id) => ids.push(id),
                Err(e) => {
                    for item in self.doc.items.iter() {
                        if item.id >= next {
                            if let Shape::Image { asset, .. } = &item.shape {
                                let _ = fs::remove_file(
                                    self.storage.staging().join("images").join(asset),
                                );
                            }
                        }
                    }
                    self.doc.next = next;
                    self.doc.items = before;
                    return Err(e);
                }
            }
        }
        self.commit(before)?;
        Ok(ids)
    }
    pub fn state(&self, offset: usize, limit: usize, search: Option<&str>) -> Value {
        let q = search.unwrap_or_default().trim().to_lowercase();
        let matches = |item: &&Item| {
            q.is_empty()
                || match &item.shape {
                    Shape::Image { source, name, .. } => {
                        source.as_ref().unwrap_or(name).to_lowercase().contains(&q)
                    }
                    Shape::Note { text, .. } => text.to_lowercase().contains(&q),
                    _ => false,
                }
        };
        let total = if q.is_empty() {
            self.doc.items.len()
        } else {
            self.doc.items.iter().filter(matches).count()
        };
        let first = offset.min(total);
        let last = first.saturating_add(limit).min(total);
        let packed = matches!(self.storage, crate::archive::Storage::Packed(_));
        json!({
            "format": self.doc.format, "storage": if packed {"zip"} else {"directory"},
            "project_path": self.root, "project_dir": (!packed).then_some(&self.root),
            "images_dir": (!packed).then(|| self.root.join("images")), "image_prefix": "images/",
            "total": total, "offset": first,
            "items": self.doc.items.iter().filter(matches).skip(first).take(last-first).collect::<Vec<_>>(),
            "revision": self.doc.revision, "selected": self.selected(), "selection": self.selection,
            "viewport": self.doc.view.region(self.screen), "zoom": self.doc.view.zoom, "bounds": self.area(),
            "views": self.doc.navigation.views.keys().collect::<Vec<_>>(),
            "groups": self.doc.navigation.groups.keys().collect::<Vec<_>>(),
        })
    }
}
pub fn data_dir() -> PathBuf {
    std::env::var_os("REFDESK_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::platform::data_home().join("refdesk"))
}
