//! Items backed by a file: pictures, videos and 3D models.
use super::{Rect, valid_color};
use crate::{Extra, document::strict::unique};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

fn no(v: &bool) -> bool {
    !v
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AssetKind {
    Image,
    Video,
    Model,
}
impl AssetKind {
    /// Folder inside a project, with the trailing slash.
    pub fn folder(self) -> &'static str {
        match self {
            Self::Image => "images/",
            Self::Video => "videos/",
            Self::Model => "models/",
        }
    }
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Image => &["jpg", "jpeg", "png", "webp", "gif", "bmp"],
            Self::Video => &["mp4", "webm", "mov"],
            Self::Model => &["glb", "obj", "fbx", "stl", "ply"],
        }
    }
    /// The kind a key belongs to. Extensions do not overlap between kinds.
    pub fn of_key(key: &str) -> Option<Self> {
        [Self::Image, Self::Video, Self::Model]
            .into_iter()
            .find(|kind| kind.valid(key))
    }
    /// A basename that is safe as a ZIP member and as a file name.
    pub fn valid(self, key: &str) -> bool {
        key.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty()
                && stem
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                && self.extensions().contains(&ext)
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Picture {
    pub asset: String,
    #[serde(default)]
    pub name: String,
    /// Where a folder import found it. A label, never opened as a path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Size of the stored file, before `turns`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixels: Option<[u32; 2]>,
    /// Clockwise quarter turns, applied before `mirror`.
    #[serde(default)]
    pub turns: u8,
    #[serde(default)]
    pub mirror: bool,
    /// Visible part as fractions of the stored file, before turns and mirror.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<Rect>,
    /// The original picture, when `asset` has had its background taken out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut: Option<String>,
    /// An animated GIF that stands still.
    #[serde(default, skip_serializing_if = "no")]
    pub paused: bool,
}

/// Degrees; yaw 0 looks at the front, 90 at the side. `x` and `y` shift the view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Camera {
    pub yaw: f64,
    pub pitch: f64,
    pub zoom: f64,
    pub fov: f64,
    pub x: f64,
    pub y: f64,
    #[serde(flatten)]
    pub extra: Extra,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: 35.,
            pitch: 18.,
            zoom: 1.,
            fov: 30.,
            x: 0.,
            y: 0.,
            extra: Extra::default(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Light {
    pub yaw: f64,
    pub pitch: f64,
    pub power: f64,
    #[serde(flatten)]
    pub extra: Extra,
}
impl Default for Light {
    fn default() -> Self {
        Self {
            yaw: -40.,
            pitch: 50.,
            power: 1.,
            extra: Extra::default(),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    #[default]
    Color,
    Clay,
    Light,
    Wire,
    Normal,
}
/// Degrees `[x, y, z]` for every joint that is not at rest.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pose {
    #[serde(deserialize_with = "unique")]
    pub joints: BTreeMap<String, Pt3>,
    /// Height above the ground, as a fraction of the body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lift: Option<f64>,
    #[serde(flatten)]
    pub extra: Extra,
}
pub type Pt3 = [f64; 3];
/// A line drawn on a surface. `at` holds mesh, triangle and two barycentric
/// weights for each point, so that it follows the model when it moves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ink {
    pub color: String,
    pub size: f64,
    pub at: Vec<f64>,
    #[serde(flatten)]
    pub extra: Extra,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub asset: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub camera: Camera,
    #[serde(default)]
    pub light: Light,
    #[serde(default)]
    pub look: Look,
    /// Which built-in body this is: man, woman, strong or child.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub figure: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pose: Option<Pose>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ink: Vec<Ink>,
    /// Animation clip and the moment it is stopped at, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<f64>,
    /// `false` hides the shadow on the ground.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<bool>,
}
impl Model {
    pub(super) fn extras(&self) -> impl Iterator<Item = &Extra> {
        let pose = self.pose.iter().map(|p| &p.extra);
        let ink = self.ink.iter().map(|i| &i.extra);
        [&self.camera.extra, &self.light.extra]
            .into_iter()
            .chain(pose)
            .chain(ink)
    }
    pub(super) fn extras_mut(&mut self) -> impl Iterator<Item = &mut Extra> {
        let pose = self.pose.iter_mut().map(|p| &mut p.extra);
        let ink = self.ink.iter_mut().map(|i| &mut i.extra);
        [&mut self.camera.extra, &mut self.light.extra]
            .into_iter()
            .chain(pose)
            .chain(ink)
    }
    pub(super) fn valid(&self) -> Result<()> {
        let (c, l) = (&self.camera, &self.light);
        ensure!(
            [
                c.yaw, c.pitch, c.zoom, c.fov, c.x, c.y, l.yaw, l.pitch, l.power
            ]
            .into_iter()
            .all(f64::is_finite),
            "invalid camera or light"
        );
        ensure!(
            self.pose
                .iter()
                .flat_map(|p| &p.joints)
                .all(|(name, a)| { name.len() <= 80 && a.iter().all(|v| v.is_finite()) }),
            "invalid pose"
        );
        for ink in &self.ink {
            ensure!(
                valid_color(&ink.color)
                    && ink.size > 0.
                    && !ink.at.is_empty()
                    && ink.at.len() % 4 == 0
                    && ink.at.iter().all(|v| v.is_finite() && *v >= -0.01),
                "invalid line on a model"
            );
        }
        Ok(())
    }
}
