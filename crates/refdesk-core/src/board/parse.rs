//! Reads one item in a single pass. The derived form of a flattened, internally
//! tagged enum buffers every field twice.
use super::{Camera, Ink, Item, Light, Look, Model, Picture, Pose, Pt, Rect, Shape, one, paper};
use crate::document::strict::{self, CameraMirror, LightMirror};
use serde::{Deserialize, Deserializer, de::Error};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Image,
    Video,
    Model,
    Note,
    Stroke,
    Arrow,
    Rect,
}

/// Declares `Fields` and, from the same list, the form of it which refuses what
/// it does not know. `@[..]` is only for the second.
macro_rules! fields {
    ($($(#[$both:meta])* $(@[$exact:meta])? $name:ident: $ty:ty,)*) => {
        /// Every field any kind of item can have. Unknown ones are ignored.
        #[derive(Deserialize)]
        struct Fields {
            $($(#[$both])* $name: $ty,)*
        }
        #[derive(Deserialize)]
        #[serde(remote = "Fields", deny_unknown_fields)]
        struct KnownFields {
            $($(#[$both])* $(#[$exact])? $name: $ty,)*
        }
        pub(crate) const ITEM_KEYS: &[&str] = &[$(stringify!($name)),*];
    };
}
fields! {
    id: u64,
    bounds: Rect,
    #[serde(default = "paper")]
    color: String,
    #[serde(default = "one")]
    size: f64,
    #[serde(default)]
    rot: f64,
    #[serde(default = "one")]
    opacity: f64,
    #[serde(default)]
    gray: bool,
    #[serde(default)]
    locked: bool,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    group: Option<u64>,
    kind: Kind,
    asset: Option<String>,
    #[serde(default)]
    name: String,
    source: Option<String>,
    pixels: Option<[u32; 2]>,
    #[serde(default)]
    turns: u8,
    #[serde(default)]
    mirror: bool,
    crop: Option<Rect>,
    cut: Option<String>,
    #[serde(default)]
    paused: bool,
    #[serde(default)]
    @[serde(with = "CameraMirror")]
    camera: Camera,
    #[serde(default)]
    @[serde(with = "LightMirror")]
    light: Light,
    #[serde(default)]
    look: Look,
    figure: Option<String>,
    @[serde(default, deserialize_with = "strict::pose")]
    pose: Option<Pose>,
    #[serde(default)]
    @[serde(deserialize_with = "strict::ink")]
    ink: Vec<Ink>,
    clip: Option<u32>,
    time: Option<f64>,
    shadow: Option<bool>,
    text: Option<String>,
    min_height: Option<f64>,
    points: Option<Vec<Pt>>,
    #[serde(default)]
    pressure: Vec<f32>,
}

impl Fields {
    /// Holds something its kind has no use for, which would not be saved again.
    /// Values which say nothing, such as `false`, do not count.
    fn stray(&self) -> bool {
        let picture = matches!(self.kind, Kind::Image | Kind::Video);
        let model = matches!(self.kind, Kind::Model);
        let note = matches!(self.kind, Kind::Note);
        let stroke = matches!(self.kind, Kind::Stroke);
        !picture
            && (self.source.is_some()
                || self.pixels.is_some()
                || self.turns != 0
                || self.mirror
                || self.crop.is_some()
                || self.cut.is_some()
                || self.paused)
            || !(picture || model) && (self.asset.is_some() || !self.name.is_empty())
            || !model
                && (self.camera != Camera::default()
                    || self.light != Light::default()
                    || self.look != Look::default()
                    || self.figure.is_some()
                    || self.pose.is_some()
                    || !self.ink.is_empty()
                    || self.clip.is_some()
                    || self.time.is_some()
                    || self.shadow.is_some())
            || !note && (self.text.is_some() || self.min_height.is_some())
            || !(stroke || matches!(self.kind, Kind::Arrow)) && self.points.is_some()
            || !stroke && !self.pressure.is_empty()
    }

    fn build<E: Error>(self) -> Result<Item, E> {
        let f = self;
        let asset = |a: Option<String>| a.ok_or_else(|| E::missing_field("asset"));
        let points = |p: Option<Vec<Pt>>| p.ok_or_else(|| E::missing_field("points"));
        let shape = match f.kind {
            Kind::Image | Kind::Video => {
                let picture = Picture {
                    asset: asset(f.asset)?,
                    name: f.name,
                    source: f.source,
                    pixels: f.pixels,
                    turns: f.turns,
                    mirror: f.mirror,
                    crop: f.crop,
                    cut: f.cut,
                    paused: f.paused,
                };
                if matches!(f.kind, Kind::Image) {
                    Shape::Image(picture)
                } else {
                    Shape::Video(picture)
                }
            }
            Kind::Model => Shape::Model(Box::new(Model {
                asset: asset(f.asset)?,
                name: f.name,
                camera: f.camera,
                light: f.light,
                look: f.look,
                figure: f.figure,
                pose: f.pose,
                ink: f.ink,
                clip: f.clip,
                time: f.time,
                shadow: f.shadow,
            })),
            Kind::Note => Shape::Note {
                text: f.text.ok_or_else(|| E::missing_field("text"))?,
                min_height: f.min_height,
            },
            Kind::Stroke => Shape::Stroke {
                points: points(f.points)?,
                pressure: f.pressure,
            },
            Kind::Arrow => Shape::Arrow {
                points: points(f.points)?
                    .try_into()
                    .map_err(|_| E::custom("an arrow has two points"))?,
            },
            Kind::Rect => Shape::Rect,
        };
        Ok(Item {
            id: f.id,
            bounds: f.bounds,
            color: f.color,
            size: f.size,
            rot: f.rot,
            opacity: f.opacity,
            gray: f.gray,
            locked: f.locked,
            hidden: f.hidden,
            group: f.group,
            shape,
        })
    }
}

impl<'de> Deserialize<'de> for Item {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        Fields::deserialize(input)?.build()
    }
}

/// An item with nothing in it that saving would drop.
pub(crate) struct Known(Item);
impl From<Known> for Item {
    fn from(v: Known) -> Item {
        v.0
    }
}
impl<'de> Deserialize<'de> for Known {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let f = KnownFields::deserialize(input)?;
        if f.stray() {
            return Err(D::Error::custom("a field of another kind of item"));
        }
        f.build().map(Known)
    }
}

/// An item, and whether it holds something its kind has no use for.
pub(crate) fn item(raw: serde_json::Value) -> Option<(Item, bool)> {
    let f = Fields::deserialize(raw).ok()?;
    let stray = f.stray();
    Some((f.build::<serde_json::Error>().ok()?, stray))
}
