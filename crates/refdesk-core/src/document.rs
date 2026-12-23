//! The on-disk board.json format, shared by packed and directory projects.
use crate::{Item, View};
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
    pub fn empty() -> Self {
        Self {
            format: format_version(),
            items: Arc::default(),
            navigation: Arc::default(),
            next: 1,
            view: View::new(),
            revision: 0,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.format == format_version(),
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

    pub fn items_mut(&mut self) -> &mut Vec<Item> {
        Arc::make_mut(&mut self.items)
    }
}
