//! The operations clients and the window apply to a board, a batch at a time.
use super::Board;
use crate::{archive::Storage, assets};
use anyhow::{Context, Result, anyhow, bail, ensure};
use refdesk_core::{
    CORAL, Camera, Item, Light, Look, PAPER, Pose, Pt, Rect, Shape, arrange, check_rect, clean_ink,
    clean_pose, ellipse,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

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
    PAPER.into()
}
/// Tells `"pose": null`, which clears, from a missing field, which keeps.
fn present<'de, D: Deserializer<'de>>(input: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(input).map(Some)
}

/// One change. JSON has the name in `op`, such as `{"op":"delete","id":3}`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// `path` is absolute. `width` is in board units.
    Image {
        path: PathBuf,
        x: f64,
        y: f64,
        width: Option<f64>,
    },
    Video {
        path: PathBuf,
        x: f64,
        y: f64,
        width: Option<f64>,
    },
    Model {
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
        /// Width factor per point, or empty.
        #[serde(default)]
        pressure: Vec<f32>,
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
    /// Stored as a closed stroke.
    Ellipse {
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
        opacity: Option<f64>,
        gray: Option<bool>,
        locked: Option<bool>,
        hidden: Option<bool>,
        camera: Option<Camera>,
        light: Option<Light>,
        look: Option<Look>,
        /// `{"joints":{name:[x,y,z]},"lift":n}`; null stands at rest.
        #[serde(default, deserialize_with = "present")]
        pose: Option<Value>,
        /// The lines on a model; null removes them.
        #[serde(default, deserialize_with = "present")]
        ink: Option<Value>,
    },
    /// `bounds` is the board region to keep; without it the whole image returns.
    Crop {
        id: u64,
        bounds: Option<Rect>,
    },
    Arrange {
        ids: Vec<u64>,
        how: arrange::How,
        /// Only for `shuffle`.
        seed: Option<u64>,
    },
    /// Without `degrees`, a quarter turn.
    Rotate {
        id: u64,
        degrees: Option<f64>,
    },
    Mirror {
        id: u64,
        #[serde(default)]
        vertical: bool,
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
    /// Items that are selected and moved together.
    Group {
        ids: Vec<u64>,
    },
    Ungroup {
        ids: Vec<u64>,
    },
    /// Pinned to item `id` (at `x`, `y` or its middle), or to the board.
    Comment {
        id: Option<u64>,
        x: Option<f64>,
        y: Option<f64>,
        text: String,
    },
    Reply {
        comment: u64,
        text: String,
    },
    Done {
        comment: u64,
    },
    /// A ready item whose files are already in storage. Only for code, never
    /// read from JSON.
    #[serde(skip_deserializing)]
    Put {
        item: Box<Item>,
    },
    /// Replace an item, keeping its id and place in the stack. Only for code.
    #[serde(skip_deserializing)]
    Swap {
        id: u64,
        item: Box<Item>,
    },
}

impl Op {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Image { .. } => "image",
            Self::Video { .. } => "video",
            Self::Model { .. } => "model",
            Self::Note { .. } => "note",
            Self::Stroke { .. } => "stroke",
            Self::Arrow { .. } => "arrow",
            Self::Rect { .. } => "rect",
            Self::Ellipse { .. } => "ellipse",
            Self::Transform { .. } => "transform",
            Self::Update { .. } => "update",
            Self::Crop { .. } => "crop",
            Self::Arrange { .. } => "arrange",
            Self::Rotate { .. } => "rotate",
            Self::Mirror { .. } => "mirror",
            Self::Front { .. } => "front",
            Self::Back { .. } => "back",
            Self::Delete { .. } => "delete",
            Self::Group { .. } => "group",
            Self::Ungroup { .. } => "ungroup",
            Self::Comment { .. } => "comment",
            Self::Reply { .. } => "reply",
            Self::Done { .. } => "done",
            Self::Put { .. } => "put",
            Self::Swap { .. } => "swap",
        }
    }
}

/// Who is changing the board.
#[derive(Clone, Copy, Debug, Default)]
pub struct By<'a> {
    /// Shown on comments. Empty for the person at the board.
    pub name: &'a str,
    /// Refuse to change items the person has locked.
    pub respect_locks: bool,
}
impl<'a> By<'a> {
    pub const PERSON: By<'static> = By {
        name: "",
        respect_locks: false,
    };
    pub fn agent(name: &'a str) -> Self {
        Self {
            name,
            respect_locks: true,
        }
    }
}

pub trait Reflow {
    /// Lay a note out again. Width controls wrapping; height is a minimum so
    /// text is never cropped, and 0 removes it. Its top left corner stays put.
    fn reflow(&mut self, width: Option<f64>, height: Option<f64>) -> Result<()>;
}
impl Reflow for Item {
    fn reflow(&mut self, width: Option<f64>, height: Option<f64>) -> Result<()> {
        let anchor = self.corners()[0];
        let Shape::Note { text, min_height } = &mut self.shape else {
            bail!("not a note")
        };
        let w = width.unwrap_or(self.bounds[2]);
        ensure!(w > 0. && w <= 1e6, "note width must be positive");
        if let Some(h) = height {
            ensure!((0.0..=1e6).contains(&h), "invalid note height");
            *min_height = (h > 0.).then_some(h);
        }
        self.bounds = refdesk_text::note_bounds(
            [self.bounds[0], self.bounds[1]],
            text,
            self.size,
            Some(w.max(3.5 * self.size)),
            *min_height,
        );
        let now = self.corners()[0];
        self.bounds[0] += anchor[0] - now[0];
        self.bounds[1] += anchor[1] - now[1];
        self.valid()
    }
}

/// The one item in an `image`, `video` or `model` file, at its place.
fn read_placed(
    storage: &Storage,
    path: &Path,
    at: Pt,
    width: Option<f64>,
    kind: &str,
    open: &assets::Open,
) -> Result<Item> {
    ensure!(path.is_absolute(), "provide an absolute file path");
    let mut items = assets::import_with(storage, path, width, open)?;
    let fits = items.len() == 1
        && kind
            == match items[0].shape {
                Shape::Image(_) => "image",
                Shape::Video(_) => "video",
                Shape::Model(_) => "model",
                _ => "other",
            };
    let placed = if fits {
        items[0].bounds[0] = at[0];
        items[0].bounds[1] = at[1];
        items[0].valid()
    } else if items.len() == 1 {
        Err(anyhow!("this file is not a {kind}"))
    } else {
        Err(anyhow!("expected one {kind} file"))
    };
    if let Err(e) = placed {
        assets::discard(storage, &items);
        return Err(e);
    }
    Ok(items.remove(0))
}

impl Op {
    /// Read the file of an `image`, `video` or `model` op into `storage` and
    /// return the [`Op::Put`] of the finished item, so that someone who shares
    /// the board can do this without holding it. `open` decides which files may
    /// be read. Other ops are returned as they are.
    pub fn prepare(self, storage: &Storage, open: &assets::Open) -> Result<Self> {
        let item = match self {
            Self::Image { path, x, y, width } => {
                read_placed(storage, &path, [x, y], width, "image", open)?
            }
            Self::Video { path, x, y, width } => {
                read_placed(storage, &path, [x, y], width, "video", open)?
            }
            Self::Model { path, x, y, width } => {
                read_placed(storage, &path, [x, y], width, "model", open)?
            }
            other => return Ok(other),
        };
        Ok(Self::Put {
            item: Box::new(item),
        })
    }
}

impl Board {
    /// Apply ops as one undo step, or none of them. Returns one id per op: the
    /// item or comment it made or changed.
    pub fn edit(&mut self, ops: Vec<Op>, by: By) -> Result<Vec<u64>> {
        self.idle_only()?;
        ensure!(!ops.is_empty(), "expected at least one operation");
        let before = self.doc.items.clone();
        let comments = self.doc.comments.clone();
        let next = self.doc.next;
        let mut imported = Vec::new();
        let mut ids = Vec::with_capacity(ops.len());
        let mut result = Ok(());
        for (n, op) in ops.into_iter().enumerate() {
            let name = op.name();
            match self.apply(op, by, &mut imported) {
                Ok(id) => ids.push(id),
                Err(e) => {
                    result = Err(anyhow!("Operation {} ({name}): {e:#}", n + 1));
                    break;
                }
            }
        }
        let talked = !Arc::ptr_eq(&comments, &self.doc.comments);
        let result = match result {
            Ok(()) => self.commit_from(before.clone()).and_then(|changed| {
                if changed || !talked {
                    Ok(())
                } else {
                    self.save_talk(comments.clone())
                }
            }),
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            self.doc.items = before;
            self.doc.comments = comments;
            self.doc.next = next;
            assets::discard(&self.storage, &imported);
            return Err(e);
        }
        Ok(ids)
    }

    /// The position of an item this author may change.
    fn open_to(&self, id: u64, by: By) -> Result<usize> {
        let n = self.index(id)?;
        ensure!(
            !(by.respect_locks && self.doc.items[n].locked),
            "item {id} is locked by the person. Leave it as it is."
        );
        Ok(n)
    }

    /// Positions of the named items, back to front, without repeats.
    fn all_open_to(&self, ids: &[u64], by: By) -> Result<Vec<usize>> {
        ensure!(!ids.is_empty(), "ids must not be empty");
        let mut at = ids
            .iter()
            .map(|&id| self.open_to(id, by))
            .collect::<Result<Vec<_>>>()?;
        at.sort_unstable();
        at.dedup();
        Ok(at)
    }

    fn push(&mut self, item: Item) -> Result<u64> {
        item.valid()?;
        let id = item.id;
        self.doc.items_mut().push(item);
        Ok(id)
    }

    /// Import one file and give the item its place.
    fn import(
        &mut self,
        path: &Path,
        at: Pt,
        width: Option<f64>,
        kind: &str,
        imported: &mut Vec<Item>,
    ) -> Result<u64> {
        let mut item = read_placed(&self.storage, path, at, width, kind, &assets::open_any)?;
        imported.push(item.clone());
        item.id = self.alloc();
        self.push(item)
    }

    fn apply(&mut self, op: Op, by: By, imported: &mut Vec<Item>) -> Result<u64> {
        match op {
            Op::Image { path, x, y, width } => self.import(&path, [x, y], width, "image", imported),
            Op::Video { path, x, y, width } => self.import(&path, [x, y], width, "video", imported),
            Op::Model { path, x, y, width } => self.import(&path, [x, y], width, "model", imported),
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
                    text.len() <= 8192 && !text.contains('\0') && (0.05..=2000.).contains(&size),
                    "invalid text or font size"
                );
                ensure!(
                    width.is_none_or(|w| w > 0. && w <= 1e6)
                        && height.is_none_or(|h| (0.0..=1e6).contains(&h)),
                    "invalid note dimensions"
                );
                let min_height = height.filter(|h| *h > 0.);
                let bounds = refdesk_text::note_bounds(
                    [x, y],
                    &text,
                    size,
                    width.map(|w| w.max(3.5 * size)),
                    min_height,
                );
                let id = self.alloc();
                let shape = Shape::Note { text, min_height };
                self.push(Item::new(id, shape, bounds, color, size))
            }
            Op::Stroke {
                points,
                pressure,
                color,
                size,
            } => {
                let id = self.alloc();
                let shape = Shape::Stroke { points, pressure };
                self.push(Item::path(id, shape, color, size))
            }
            Op::Arrow {
                points,
                color,
                size,
            } => {
                let id = self.alloc();
                self.push(Item::path(id, Shape::Arrow { points }, color, size))
            }
            Op::Rect {
                bounds,
                color,
                size,
            } => {
                let id = self.alloc();
                self.push(Item::new(id, Shape::Rect, bounds, color, size))
            }
            Op::Ellipse {
                bounds,
                color,
                size,
            } => {
                check_rect(bounds)?;
                let id = self.alloc();
                let shape = Shape::Stroke {
                    points: ellipse(bounds),
                    pressure: vec![],
                };
                self.push(Item::path(id, shape, color, size))
            }
            Op::Transform { id, x, y, scale } => {
                let n = self.open_to(id, by)?;
                let i = &mut self.doc.items_mut()[n];
                let k = scale.unwrap_or(1.);
                ensure!(k > 0., "scale must be positive");
                i.transform(x.unwrap_or(i.bounds[0]), y.unwrap_or(i.bounds[1]), k);
                i.valid()?;
                Ok(id)
            }
            Op::Update {
                id,
                text,
                color,
                width,
                height,
                size,
                opacity,
                gray,
                locked,
                hidden,
                camera,
                light,
                look,
                pose,
                ink,
            } => {
                let n = self.open_to(id, by)?;
                let i = &mut self.doc.items_mut()[n];
                if let Some(c) = color {
                    i.color = c
                }
                i.opacity = opacity.unwrap_or(i.opacity);
                i.gray = gray.unwrap_or(i.gray);
                i.locked = locked.unwrap_or(i.locked);
                i.hidden = hidden.unwrap_or(i.hidden);
                let note = matches!(i.shape, Shape::Note { .. });
                let layout =
                    text.is_some() || width.is_some() || height.is_some() || size.is_some();
                i.size = size.unwrap_or(i.size);
                if let Some(new) = text {
                    let Shape::Note { text, .. } = &mut i.shape else {
                        bail!("not a note")
                    };
                    *text = new;
                }
                if (note && layout) || width.is_some() || height.is_some() {
                    i.valid()?;
                    i.reflow(width, height)?;
                }
                if camera.is_some()
                    || light.is_some()
                    || look.is_some()
                    || pose.is_some()
                    || ink.is_some()
                {
                    let Shape::Model(m) = &mut i.shape else {
                        bail!("not a 3D model")
                    };
                    // What only a newer version knows is kept, never written.
                    if let Some(camera) = camera {
                        let extra = std::mem::take(&mut m.camera.extra);
                        m.camera = Camera { extra, ..camera };
                    }
                    if let Some(light) = light {
                        let extra = std::mem::take(&mut m.light.extra);
                        m.light = Light { extra, ..light };
                    }
                    m.look = look.unwrap_or(m.look);
                    if let Some(v) = pose {
                        let extra = m.pose.take().map(|p| p.extra).unwrap_or_default();
                        m.pose = clean_pose(&v).map(|p| Pose { extra, ..p });
                    }
                    if let Some(v) = ink {
                        m.ink = clean_ink(&v).unwrap_or_default();
                    }
                }
                i.valid()?;
                Ok(id)
            }
            Op::Crop { id, bounds } => {
                let n = self.open_to(id, by)?;
                self.doc.items_mut()[n].crop_to(bounds)?;
                Ok(id)
            }
            Op::Arrange { ids, how, seed } => {
                let at = self.all_open_to(&ids, by)?;
                let seed = seed.unwrap_or_else(|| {
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |d| d.as_nanos() as u64)
                });
                let items = self.doc.items_mut();
                let chosen: Vec<&Item> = at.iter().map(|&n| &items[n]).collect();
                let plan = arrange::plan(&chosen, how, seed);
                for (n, ([x, y], k)) in at.into_iter().zip(plan) {
                    items[n].transform(x, y, k);
                    items[n].valid()?;
                }
                Ok(ids[0])
            }
            Op::Rotate { id, degrees } => {
                let n = self.open_to(id, by)?;
                let i = &mut self.doc.items_mut()[n];
                match degrees.filter(|&d| d != 0.) {
                    Some(d) => {
                        ensure!(d.is_finite(), "invalid rotation");
                        i.rotate_about(i.center(), d);
                    }
                    None => i.quarter_turn(),
                }
                i.valid()?;
                Ok(id)
            }
            Op::Mirror { id, vertical } => {
                let n = self.open_to(id, by)?;
                let i = &mut self.doc.items_mut()[n];
                i.flip(vertical, None);
                i.valid()?;
                Ok(id)
            }
            Op::Front { id } => {
                let n = self.open_to(id, by)?;
                let items = self.doc.items_mut();
                let item = items.remove(n);
                items.push(item);
                Ok(id)
            }
            Op::Back { id } => {
                let n = self.open_to(id, by)?;
                let items = self.doc.items_mut();
                let item = items.remove(n);
                items.insert(0, item);
                Ok(id)
            }
            Op::Delete { id } => {
                let n = self.open_to(id, by)?;
                self.doc.items_mut().remove(n);
                Ok(id)
            }
            Op::Group { ids } => {
                let at = self.all_open_to(&ids, by)?;
                let group = Some(self.alloc());
                let items = self.doc.items_mut();
                for n in at {
                    items[n].group = group;
                }
                Ok(ids[0])
            }
            Op::Ungroup { ids } => {
                let at = self.all_open_to(&ids, by)?;
                let items = self.doc.items_mut();
                for n in at {
                    items[n].group = None;
                }
                Ok(ids[0])
            }
            Op::Comment { id, x, y, text } => self.pin(id, x, y, &text, by),
            Op::Reply { comment, text } => self.answer(comment, &text, by),
            Op::Done { comment } => self.finish_comment(comment, true),
            Op::Put { mut item } => {
                for (kind, key) in item.assets() {
                    ensure!(
                        self.storage.has(kind, key),
                        "the file {key} is not in this project"
                    );
                }
                item.id = self.alloc();
                self.push(*item)
            }
            Op::Swap { id, mut item } => {
                let n = self.open_to(id, by)?;
                for (kind, key) in item.assets() {
                    ensure!(
                        self.storage.has(kind, key),
                        "the file {key} is not in this project"
                    );
                }
                item.id = id;
                item.valid()?;
                self.doc.items_mut()[n] = *item;
                Ok(id)
            }
        }
    }
}

/// A list of ops with paths still relative to the file that holds it, such as
/// `examples/study.json`.
pub struct Script {
    pub ops: Vec<Op>,
    /// Frame everything afterwards.
    pub fit: bool,
    /// Refuse to run when the board has moved on from this revision.
    pub revision: Option<u64>,
}

impl Script {
    /// Accepts `{"ops":[...]}` or a bare array. Relative file paths are taken
    /// from `base`.
    pub fn parse(json: &[u8], base: &Path) -> Result<Self> {
        let mut batch: Value = serde_json::from_slice(json)?;
        if batch.is_array() {
            batch = serde_json::json!({ "ops": batch });
        }
        let fit = batch["fit"] == true;
        let revision = batch["revision"].as_u64();
        let ops = batch
            .get_mut("ops")
            .and_then(Value::as_array_mut)
            .context("Expected a JSON board_edit object with ops, or an array of operations")?;
        for op in ops.iter_mut() {
            if matches!(op["op"].as_str(), Some("image" | "video" | "model"))
                && let Some(name) = op["path"].as_str()
            {
                op["path"] = serde_json::to_value(crate::platform::canonical(&base.join(name))?)?;
            }
        }
        let ops = serde_json::from_value(Value::Array(std::mem::take(ops)))?;
        Ok(Self { ops, fit, revision })
    }
}
