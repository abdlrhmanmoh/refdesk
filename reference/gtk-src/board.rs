use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, fs, path::PathBuf, sync::Arc};

mod navigation;
mod saves;

pub use refdesk_core::{
    BG, CORAL, Item, Pt, Rect, Shape, View, arrow_head, bounds, check_rect, dist,
    document::{Document, Navigation},
    inside,
};

pub trait Reflow {
    fn reflow(&mut self, width: Option<f64>, height: Option<f64>) -> Result<()>;
}
impl Reflow for Item {
    /// Width controls wrapping; height is a minimum so text never gets cropped.
    fn reflow(&mut self, width: Option<f64>, height: Option<f64>) -> Result<()> {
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
                let doc: Document = serde_json::from_slice(&bytes)
                    .context("Cannot read board; original left intact")?;
                doc.validate()?;
                (doc, Some(stamp))
            } else {
                (Self::empty(), None)
            };
            let storage =
                crate::archive::Storage::Folder(root, Arc::new(std::sync::Mutex::new(stamp)));
            (storage, doc)
        };
        Ok(Self::from_document(storage, doc))
    }
    pub fn empty() -> Document {
        Document::empty()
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
        navigation::prune_groups(&mut self.doc, &mut undo);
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
