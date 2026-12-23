//! The on-disk board.json format, shared by packed and directory projects.
use crate::{Item, Pt, Shape, View};

mod loose;
pub(crate) mod strict;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Navigation {
    pub views: BTreeMap<String, View>,
    /// Only explicit paths are stored. Their ancestors are virtual groups.
    pub groups: BTreeMap<String, Vec<u64>>,
}

pub fn checked_name(raw: &str) -> Result<&str> {
    let name = raw.trim();
    ensure!(!name.is_empty(), "Enter a name");
    ensure!(
        name.chars().count() <= 160,
        "Use a name up to 160 characters"
    );
    ensure!(
        !raw.contains(char::is_control),
        "Control characters in name"
    );
    Ok(name)
}

pub fn group_path(raw: &str) -> Result<&str> {
    let name = checked_name(raw)?;
    ensure!(
        name.split('/')
            .all(|part| !part.is_empty() && part.trim() == part),
        "Use a path like People/Hands, without spaces around /"
    );
    Ok(name)
}

pub fn check_view(view: View) -> Result<()> {
    ensure!(
        view.zoom.is_finite() && view.zoom > 0. && view.center.into_iter().all(f64::is_finite),
        "Invalid saved view"
    );
    Ok(())
}

impl Navigation {
    pub fn is_empty(&self) -> bool {
        self.views.is_empty() && self.groups.is_empty()
    }

    fn validate(&self, items: &HashSet<u64>) -> Result<()> {
        for (name, &view) in &self.views {
            ensure!(checked_name(name)? == name, "Untrimmed view name");
            check_view(view)?;
        }
        for (path, ids) in &self.groups {
            ensure!(group_path(path)? == path, "Untrimmed group path");
            ensure!(!ids.is_empty(), "Empty group: {path}");
            let mut seen = HashSet::with_capacity(ids.len());
            for &id in ids {
                ensure!(items.contains(&id), "Unknown item {id} in group: {path}");
                ensure!(seen.insert(id), "Duplicate item {id} in group: {path}");
            }
        }
        Ok(())
    }
}

fn format_version() -> String {
    V1.to_owned()
}
pub const V1: &str = "refdesk/1";
/// Adds videos, 3D models and freely rotated items.
pub const V2: &str = "refdesk/2";

/// One message under a comment. `by` is empty for the person at the board.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    #[serde(default)]
    pub by: String,
    pub text: String,
    /// Milliseconds since 1970.
    #[serde(default)]
    pub time: f64,
}
/// A pinned conversation. IDs come from the same counter as items. Comments
/// are saved with the board, but like messages they are not part of undo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub id: u64,
    pub at: Pt,
    /// The item it is pinned to, and where on it as fractions of its outline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uv: Option<Pt>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
    pub thread: Vec<Message>,
}
impl Comment {
    /// Where the pin is now. It follows the item it was pinned to and stays put
    /// once that item is gone.
    pub fn spot(&self, items: &[Item]) -> Pt {
        let pinned = self.on.zip(self.uv);
        let Some((item, [u, v])) =
            pinned.and_then(|(id, uv)| Some((items.iter().find(|i| i.id == id)?, uv)))
        else {
            return self.at;
        };
        let [x, y, w, h] = item.outline();
        [x + w * u, y + h * v]
    }
}
fn no_comments(list: &Arc<Vec<Comment>>) -> bool {
    list.is_empty()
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
    #[serde(default, skip_serializing_if = "no_comments")]
    pub comments: Arc<Vec<Comment>>,
    /// Board color, when it is not the usual dark one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    pub next: u64,
    pub view: View,
    pub revision: u64,
}
impl Document {
    pub fn empty() -> Self {
        Self {
            format: format_version(),
            items: Arc::default(),
            navigation: Arc::default(),
            comments: Arc::default(),
            background: None,
            next: 1,
            view: View::new(),
            revision: 0,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.format.as_str(), V1 | V2),
            "unsupported project format"
        );
        ensure!(self.next > 0, "invalid next item id");
        let mut seen = HashSet::new();
        for i in self.items.iter() {
            ensure!(
                i.id > 0 && i.id < self.next && seen.insert(i.id),
                "invalid item id"
            );
            i.valid()?;
        }
        ensure!(self.view.zoom > 0., "invalid viewport");
        self.navigation.validate(&seen)
    }

    /// Reads board.json, leaving out what is damaged or unknown instead of
    /// refusing the board. Also returns how many records and values were left
    /// out or replaced; saving keeps everything only when that is zero.
    pub fn parse_loose(bytes: &[u8]) -> Result<(Self, usize)> {
        loose::parse(bytes)
    }

    /// The oldest format that can hold this board. Set `format` to this on save.
    pub fn needed_format(&self) -> &'static str {
        let new = |i: &Item| i.rot != 0. || matches!(i.shape, Shape::Video(_) | Shape::Model(_));
        if self.items.iter().any(new) { V2 } else { V1 }
    }

    pub fn items_mut(&mut self) -> &mut Vec<Item> {
        Arc::make_mut(&mut self.items)
    }
}
