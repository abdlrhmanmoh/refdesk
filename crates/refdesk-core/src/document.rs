//! The on-disk board.json format, shared by packed and directory projects.
use crate::{Extra, Item, Pt, Shape, View, extra::MAX_KEPT};

mod loose;
pub(crate) mod strict;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

/// A camera as it is in the file.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StoredView {
    pub center: Pt,
    pub zoom: f64,
    #[serde(flatten)]
    pub extra: Extra,
}
impl StoredView {
    pub fn view(&self) -> View {
        let Self { center, zoom, .. } = *self;
        View { center, zoom }
    }
}
impl From<View> for StoredView {
    fn from(View { center, zoom }: View) -> Self {
        let extra = Extra::default();
        Self {
            center,
            zoom,
            extra,
        }
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Navigation {
    #[serde(deserialize_with = "strict::unique")]
    pub views: BTreeMap<String, StoredView>,
    /// Only explicit paths are stored. Their ancestors are virtual groups.
    #[serde(deserialize_with = "strict::unique")]
    pub groups: BTreeMap<String, Vec<u64>>,
    #[serde(flatten)]
    pub extra: Extra,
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
        self.views.is_empty() && self.groups.is_empty() && self.extra.is_empty()
    }

    fn validate(&self, items: &HashSet<u64>) -> Result<()> {
        for (name, view) in &self.views {
            ensure!(checked_name(name)? == name, "Untrimmed view name");
            check_view(view.view())?;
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
    #[serde(flatten)]
    pub extra: Extra,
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
    #[serde(flatten)]
    pub extra: Extra,
}
impl Comment {
    /// Where the pin is now. It follows the item it was pinned to and stays put
    /// once that item is gone.
    pub fn spot(&self, items: &[Item]) -> Pt {
        let pinned = self.on.zip(self.uv);
        let shown = |id| items.iter().find(|i| i.id == id && !i.is_unknown());
        let Some((item, [u, v])) = pinned.and_then(|(id, uv)| Some((shown(id)?, uv))) else {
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
#[serde(from = "Stored", into = "Stored")]
pub struct Document {
    pub format: String,
    /// The writer and renderers keep immutable snapshots. Only an edit which
    /// shares its predecessor (e.g. with undo) needs to copy the list.
    pub items: Arc<Vec<Item>>,
    pub navigation: Arc<Navigation>,
    pub comments: Arc<Vec<Comment>>,
    /// Board color, when it is not the usual dark one.
    pub background: Option<String>,
    pub next: u64,
    pub view: View,
    pub revision: u64,
    /// Fields only a newer version knows: the board's own and those of `view`.
    pub extra: Extra,
    pub view_extra: Extra,
}
/// board.json as it is written.
#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(default = "format_version")]
    format: String,
    items: Arc<Vec<Item>>,
    #[serde(default, skip_serializing_if = "Navigation::is_empty")]
    navigation: Arc<Navigation>,
    #[serde(default, skip_serializing_if = "no_comments")]
    comments: Arc<Vec<Comment>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    background: Option<String>,
    next: u64,
    view: StoredView,
    revision: u64,
    #[serde(flatten)]
    extra: Extra,
}
impl From<Stored> for Document {
    fn from(s: Stored) -> Self {
        Self {
            format: s.format,
            items: s.items,
            navigation: s.navigation,
            comments: s.comments,
            background: s.background,
            next: s.next,
            view: s.view.view(),
            revision: s.revision,
            extra: s.extra,
            view_extra: s.view.extra,
        }
    }
}
impl From<Document> for Stored {
    fn from(d: Document) -> Self {
        Self {
            format: d.format,
            items: d.items,
            navigation: d.navigation,
            comments: d.comments,
            background: d.background,
            next: d.next,
            view: StoredView {
                extra: d.view_extra,
                ..d.view.into()
            },
            revision: d.revision,
            extra: d.extra,
        }
    }
}

/// Said of a board.json that is no board anyone made.
pub(crate) const TOO_MUCH: &str = "board.json would take too much memory";

/// What reading a board had to leave out or replace. Saving keeps everything
/// only when both are zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lost {
    /// Records and values that make no sense.
    pub damaged: usize,
    /// Those from a newer version that cannot be kept.
    pub newer: usize,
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
            extra: Extra::default(),
            view_extra: Extra::default(),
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

    /// Reads board.json, leaving out what is damaged instead of refusing the
    /// board, and keeping what only a newer version knows. Also returns what was
    /// left out or replaced.
    pub fn parse_loose(bytes: &[u8]) -> Result<(Self, Lost)> {
        let (mut doc, mut lost) = loose::parse(bytes)?;
        lost.newer += doc.admit();
        Ok((doc, lost))
    }

    /// Hold what a newer version wrote to the limits of [`Extra`]. Returns how
    /// much had to go.
    fn admit(&mut self) -> usize {
        let (version_2, mut left) = (self.format == V2, MAX_KEPT);
        let mut dropped = 0;
        let mut admit = |extra: &mut Extra| dropped += extra.admit(version_2, &mut left);
        admit(&mut self.extra);
        admit(&mut self.view_extra);
        let navigation = Arc::make_mut(&mut self.navigation);
        admit(&mut navigation.extra);
        (navigation.views.values_mut()).for_each(|v| admit(&mut v.extra));
        for comment in Arc::make_mut(&mut self.comments) {
            admit(&mut comment.extra);
            (comment.thread.iter_mut()).for_each(|m| admit(&mut m.extra));
        }
        let items = self.items_mut();
        let known = items.iter_mut().filter(|i| !i.is_unknown());
        known.flat_map(Item::extras_mut).for_each(admit);
        let mut refused = HashSet::new();
        for item in items.iter_mut().filter(|i| i.is_unknown()) {
            if !item.extra.admit_whole(version_2, &mut left) {
                refused.insert(item.id);
            }
        }
        if !refused.is_empty() {
            self.retain_items(|i| !refused.contains(&i.id));
        }
        dropped + refused.len()
    }

    /// Take items out, also of saved groups.
    pub(crate) fn retain_items(&mut self, keep: impl Fn(&Item) -> bool) {
        self.items_mut().retain(keep);
        let ids: HashSet<u64> = self.items.iter().map(|i| i.id).collect();
        Arc::make_mut(&mut self.navigation)
            .groups
            .retain(|_, members| {
                members.retain(|id| ids.contains(id));
                !members.is_empty()
            });
    }

    /// Take out the items that show one of these files. Returns how many.
    pub fn leave_out(&mut self, lost: &HashSet<String>) -> usize {
        let count = self.items.len();
        if !lost.is_empty() {
            self.retain_items(|i| i.asset().is_none_or(|(_, key)| !lost.contains(key)));
            self.format = self.needed_format().into();
        }
        count - self.items.len()
    }

    /// What a newer version put on the board apart from its items.
    pub fn extras(&self) -> impl Iterator<Item = &Extra> {
        let views = self.navigation.views.values().map(|v| &v.extra);
        let comments = self.comments.iter().flat_map(|c| {
            let thread = c.thread.iter().map(|m| &m.extra);
            std::iter::once(&c.extra).chain(thread)
        });
        [&self.extra, &self.view_extra, &self.navigation.extra]
            .into_iter()
            .chain(views)
            .chain(comments)
    }

    /// Items of kinds this version does not know.
    pub fn unknown_items(&self) -> usize {
        self.items.iter().filter(|i| i.is_unknown()).count()
    }

    /// The oldest format that can hold this board. Set `format` to this on save.
    /// What a newer version wrote into a version 2 board stays in one, since an
    /// editor that only knows version 1 could take it for something else.
    pub fn needed_format(&self) -> &'static str {
        let new = |i: &Item| {
            i.rot != 0.
                || matches!(i.shape, Shape::Video(_) | Shape::Model(_))
                || i.extra.needs_version_2()
        };
        if self.items.iter().any(new) || self.extras().any(Extra::needs_version_2) {
            V2
        } else {
            V1
        }
    }

    pub fn items_mut(&mut self) -> &mut Vec<Item> {
        Arc::make_mut(&mut self.items)
    }
}
