//! Reads one item in a single pass. The derived form of a flattened, internally
//! tagged enum buffers every field twice.
use super::{Camera, Ink, Item, Light, Look, Model, Picture, Pose, Pt, Rect, Shape, one, paper};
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

/// Every field any kind of item can have. Unknown ones are ignored.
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
}

impl<'de> Deserialize<'de> for Item {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let f = Fields::deserialize(input)?;
        let asset = |a: Option<String>| a.ok_or_else(|| D::Error::missing_field("asset"));
        let points = |p: Option<Vec<Pt>>| p.ok_or_else(|| D::Error::missing_field("points"));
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
                text: f.text.ok_or_else(|| D::Error::missing_field("text"))?,
                min_height: f.min_height,
            },
            Kind::Stroke => Shape::Stroke {
                points: points(f.points)?,
                pressure: f.pressure,
            },
            Kind::Arrow => Shape::Arrow {
                points: points(f.points)?
                    .try_into()
                    .map_err(|_| D::Error::custom("an arrow has two points"))?,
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
