//! The first and usual way to read a board: one pass which accepts it only when
//! saving it again would keep all of it. Unlike the plain `Deserialize` of the
//! same types it refuses unknown fields and names given twice.
//!
//! The mirrors below are `serde(remote)`, so a field added to a type does not
//! compile until it is added here as well. (A container `default` uses the
//! type's own values; the derived `Default` of a mirror only satisfies serde.)
use super::{Comment, Document, Message, Navigation, format_version};
use crate::{Camera, Ink, Item, Light, Pose, Pt, Pt3, View, parse::Known};
use serde::{Deserialize, Deserializer, de};
use std::{collections::BTreeMap, fmt, marker::PhantomData, sync::Arc};

/// Ids above this are replaced, so that counting on from one cannot overflow.
/// It is also the largest whole number the web version can hold.
pub(super) const MAX_ID: u64 = 1 << 53;
/// The same for the counters `next` and `revision`.
pub(super) const MAX_COUNT: u64 = 2 * MAX_ID;

pub(super) fn parse(bytes: &[u8]) -> Option<Document> {
    let Board(doc) = serde_json::from_slice(bytes).ok()?;
    (doc.next <= MAX_COUNT && doc.revision <= MAX_COUNT && doc.validate().is_ok()).then_some(doc)
}

macro_rules! wrappers {
    ($($name:ident($mirror:literal) holds $ty:ty;)*) => {$(
        #[derive(Deserialize)]
        struct $name(#[serde(with = $mirror)] $ty);
        impl From<$name> for $ty {
            fn from(v: $name) -> $ty {
                v.0
            }
        }
    )*};
}
wrappers! {
    Board("BoardMirror") holds Document;
    ExactView("ViewMirror") holds View;
    ExactComment("CommentMirror") holds Comment;
    ExactMessage("MessageMirror") holds Message;
    ExactPose("PoseMirror") holds Pose;
    ExactInk("InkMirror") holds Ink;
}

#[derive(Deserialize)]
#[serde(remote = "Document", deny_unknown_fields)]
struct BoardMirror {
    #[serde(default = "format_version")]
    format: String,
    #[serde(deserialize_with = "items")]
    items: Arc<Vec<Item>>,
    #[serde(default, deserialize_with = "navigation")]
    navigation: Arc<Navigation>,
    #[serde(default, deserialize_with = "comments")]
    comments: Arc<Vec<Comment>>,
    #[serde(default)]
    background: Option<String>,
    next: u64,
    #[serde(with = "ViewMirror")]
    view: View,
    revision: u64,
}

#[derive(Deserialize)]
#[serde(remote = "View", deny_unknown_fields)]
struct ViewMirror {
    center: Pt,
    zoom: f64,
}

#[derive(Default, Deserialize)]
#[serde(remote = "Navigation", default, deny_unknown_fields)]
struct NavigationMirror {
    #[serde(deserialize_with = "unique::<_, ExactView, _>")]
    views: BTreeMap<String, View>,
    #[serde(deserialize_with = "unique::<_, Vec<u64>, _>")]
    groups: BTreeMap<String, Vec<u64>>,
}

#[derive(Deserialize)]
#[serde(remote = "Comment", deny_unknown_fields)]
struct CommentMirror {
    id: u64,
    at: Pt,
    #[serde(default)]
    on: Option<u64>,
    #[serde(default)]
    uv: Option<Pt>,
    #[serde(default)]
    done: bool,
    #[serde(deserialize_with = "list::<_, ExactMessage, _>")]
    thread: Vec<Message>,
}

#[derive(Deserialize)]
#[serde(remote = "Message", deny_unknown_fields)]
struct MessageMirror {
    #[serde(default)]
    by: String,
    text: String,
    #[serde(default)]
    time: f64,
}

#[derive(Default, Deserialize)]
#[serde(remote = "Camera", default, deny_unknown_fields)]
pub(crate) struct CameraMirror {
    yaw: f64,
    pitch: f64,
    zoom: f64,
    fov: f64,
    x: f64,
    y: f64,
}

#[derive(Default, Deserialize)]
#[serde(remote = "Light", default, deny_unknown_fields)]
pub(crate) struct LightMirror {
    yaw: f64,
    pitch: f64,
    power: f64,
}

#[derive(Default, Deserialize)]
#[serde(remote = "Pose", default, deny_unknown_fields)]
struct PoseMirror {
    #[serde(deserialize_with = "unique::<_, Pt3, _>")]
    joints: BTreeMap<String, Pt3>,
    lift: Option<f64>,
}

#[derive(Deserialize)]
#[serde(remote = "Ink", deny_unknown_fields)]
struct InkMirror {
    color: String,
    size: f64,
    at: Vec<f64>,
}

fn list<'de, D, W, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    W: Deserialize<'de> + Into<T>,
{
    Ok(Vec::<W>::deserialize(d)?
        .into_iter()
        .map(Into::into)
        .collect())
}

fn items<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Vec<Item>>, D::Error> {
    list::<_, Known, _>(d).map(Arc::new)
}

fn comments<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Vec<Comment>>, D::Error> {
    list::<_, ExactComment, _>(d).map(Arc::new)
}

fn navigation<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Navigation>, D::Error> {
    NavigationMirror::deserialize(d).map(Arc::new)
}

pub(crate) fn pose<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Pose>, D::Error> {
    Ok(Option::<ExactPose>::deserialize(d)?.map(Into::into))
}

pub(crate) fn ink<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Ink>, D::Error> {
    list::<_, ExactInk, _>(d)
}

/// A map in which every name is given once. A plain map keeps only the last.
fn unique<'de, D, W, T>(d: D) -> Result<BTreeMap<String, T>, D::Error>
where
    D: Deserializer<'de>,
    W: Deserialize<'de> + Into<T>,
{
    struct Unique<W, T>(PhantomData<(W, T)>);
    impl<'de, W: Deserialize<'de> + Into<T>, T> de::Visitor<'de> for Unique<W, T> {
        type Value = BTreeMap<String, T>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("an object")
        }
        fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<String, W>()? {
                if out.insert(key, value.into()).is_some() {
                    return Err(de::Error::custom("a name is given twice"));
                }
            }
            Ok(out)
        }
    }
    d.deserialize_map(Unique::<W, T>(PhantomData))
}
