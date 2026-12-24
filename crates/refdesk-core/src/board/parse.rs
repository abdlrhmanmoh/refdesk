//! Reads one item in a single pass. The derived form of a flattened, internally
//! tagged enum buffers every field twice.
use super::{Camera, Ink, Item, Light, Look, Model, Picture, Pose, Pt, Rect, Shape, one, paper};
use crate::Extra;
use serde::{Deserialize, Deserializer, de::Error};
use serde_json::{Map, Value};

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

/// Every field any kind of item can have. One that belongs to certain kinds is
/// also listed in `fields_of`.
#[derive(Deserialize)]
struct Fields {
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
    plain: bool,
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
    camera: Camera,
    #[serde(default)]
    light: Light,
    #[serde(default)]
    look: Look,
    figure: Option<String>,
    pose: Option<Pose>,
    #[serde(default)]
    ink: Vec<Ink>,
    clip: Option<u32>,
    time: Option<f64>,
    shadow: Option<bool>,
    text: Option<String>,
    min_height: Option<f64>,
    points: Option<Vec<Pt>>,
    #[serde(default)]
    pressure: Vec<f32>,
    #[serde(flatten)]
    extra: Extra,
}

const KINDS: [&str; 7] = ["image", "video", "model", "note", "stroke", "arrow", "rect"];

/// The fields a kind has besides those of every item. None for an unknown kind.
fn fields_of(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "image" | "video" => &[
            "asset", "name", "source", "pixels", "turns", "mirror", "crop", "cut", "paused",
        ],
        "model" => &[
            "asset", "name", "camera", "light", "look", "figure", "pose", "ink", "clip", "time",
            "shadow",
        ],
        "note" => &["text", "min_height", "plain"],
        "stroke" => &["points", "pressure"],
        "arrow" => &["points"],
        "rect" => &[],
        _ => return None,
    })
}

/// Whether some kind of item has this field.
pub(crate) fn known(name: &str) -> bool {
    const EVERY: [&str; 11] = [
        "id", "kind", "bounds", "color", "size", "rot", "opacity", "gray", "locked", "hidden",
        "group",
    ];
    let mut kinds = KINDS.iter().filter_map(|k| fields_of(k));
    EVERY.contains(&name) || kinds.any(|own| own.contains(&name))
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
            || !note && (self.text.is_some() || self.min_height.is_some() || self.plain)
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
            plain: f.plain,
            locked: f.locked,
            hidden: f.hidden,
            group: f.group,
            shape,
            extra: f.extra,
        })
    }
}

/// A field of another kind of item is refused, as it would not be written again:
/// `Raw::sort` makes it an unknown field first.
impl<'de> Deserialize<'de> for Item {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let f = Fields::deserialize(input)?;
        if f.stray() {
            return Err(D::Error::custom("a field of another kind of item"));
        }
        f.build()
    }
}

/// An item as it is in the file.
pub(crate) enum Raw {
    /// Of a known kind, or damaged. Known fields that its kind does not have
    /// are set apart: only a newer version gives them a meaning there.
    Known(Value, Map<String, Value>),
    /// Whole, of a kind this version does not know.
    Unknown(Map<String, Value>),
}

impl Raw {
    pub fn sort(mut raw: Value) -> Self {
        let mut strays = Map::new();
        if let Value::Object(map) = &mut raw
            && let Some(kind) = map.get("kind").and_then(Value::as_str)
        {
            let Some(own) = fields_of(kind) else {
                return Self::Unknown(std::mem::take(map));
            };
            for &name in KINDS.iter().filter_map(|k| fields_of(k)).flatten() {
                if !own.contains(&name)
                    && let Some((name, value)) = map.remove_entry(name)
                {
                    strays.insert(name, value);
                }
            }
        }
        Self::Known(raw, strays)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// `Raw::sort` and `Fields` agree on what each kind has.
    #[test]
    fn every_kind_reads_and_writes_its_own_fields() {
        let all = json!({"asset": "a.png", "name": "n", "source": "s", "pixels": [1, 2], "turns": 1,
            "mirror": true, "crop": [0.0, 0.0, 0.5, 0.5], "cut": "b.png", "paused": true,
            "camera": {"yaw": 1.0}, "light": {"yaw": 1.0}, "look": "clay", "figure": "man",
            "pose": {"joints": {"a": [1.0, 2.0, 3.0]}}, "clip": 1, "time": 1.0, "shadow": false,
            "ink": [{"color": "#ff855e", "size": 0.1, "at": [0.0, 0.0, 0.0, 0.0]}],
            "text": "t", "min_height": 5.0, "plain": true, "points": [[0.0, 0.0], [1.0, 1.0]], "pressure": [1.0, 1.0]});
        let all = all.as_object().unwrap();
        for kind in KINDS {
            let mut raw = all.clone();
            raw.extend([
                ("id".to_owned(), json!(1)),
                ("kind".to_owned(), json!(kind)),
                ("bounds".to_owned(), json!([0.0, 0.0, 1.0, 1.0])),
            ]);
            let own = fields_of(kind).unwrap();
            let Raw::Known(known, strays) = Raw::sort(raw.into()) else {
                panic!("{kind}")
            };
            assert_eq!(own.len() + strays.len(), all.len(), "{kind}");
            let item = Item::deserialize(&known).unwrap();
            assert!(item.extra.is_empty(), "{kind}");
            let written = serde_json::to_value(&item).unwrap();
            assert!(own.iter().all(|name| written.get(name).is_some()), "{kind}");
        }
    }
}
