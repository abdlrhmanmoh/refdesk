use super::{Board, Document, Navigation, Patch, View, bounds};
use anyhow::{Context, Result, ensure};
use refdesk_core::document::{check_view, checked_name, group_path};
use std::{collections::HashSet, sync::Arc};

pub(super) fn prune_groups(doc: &mut Document, undo: &mut Patch) {
    if doc.navigation.groups.is_empty() || undo.insert.is_empty() {
        return;
    }
    // Compare IDs in the changed span, not item counts: a batch can both
    // delete and add items, or simply transform or reorder the same IDs.
    let after = &doc.items[undo.start..undo.start + undo.remove];
    if undo
        .insert
        .iter()
        .map(|i| i.id)
        .eq(after.iter().map(|i| i.id))
    {
        return;
    }
    let mut deleted: HashSet<_> = undo.insert.iter().map(|i| i.id).collect();
    for item in after {
        deleted.remove(&item.id);
    }
    if deleted.is_empty()
        || !doc
            .navigation
            .groups
            .values()
            .flatten()
            .any(|id| deleted.contains(id))
    {
        return;
    }
    undo.navigation = Some(doc.navigation.clone());
    Arc::make_mut(&mut doc.navigation).groups.retain(|_, ids| {
        ids.retain(|id| !deleted.contains(id));
        !ids.is_empty()
    });
}

impl Board {
    fn edit_navigation(&mut self, edit: impl FnOnce(&mut Navigation)) -> Result<()> {
        let previous = self.doc.navigation.clone();
        edit(Arc::make_mut(&mut self.doc.navigation));
        self.record(Patch {
            navigation: Some(previous),
            ..Patch::default()
        })
    }

    pub fn save_view(&mut self, name: &str) -> Result<()> {
        let name = checked_name(name)?;
        ensure!(
            !self.doc.navigation.views.contains_key(name),
            "View already exists: {name}"
        );
        let view = self.doc.view;
        check_view(view)?;
        self.edit_navigation(|nav| {
            nav.views.insert(name.to_owned(), view);
        })
    }

    pub fn save_group(&mut self, name: &str) -> Result<()> {
        let name = group_path(name)?;
        ensure!(
            !self.doc.navigation.groups.contains_key(name),
            "Group already exists: {name}"
        );
        let ids: Vec<_> = self
            .chosen()
            .into_iter()
            .map(|n| self.doc.items[n].id)
            .collect();
        ensure!(!ids.is_empty(), "Select something first");
        self.edit_navigation(|nav| {
            nav.groups.insert(name.to_owned(), ids);
        })
    }

    pub fn remove_view(&mut self, name: &str) -> Result<()> {
        ensure!(
            self.doc.navigation.views.contains_key(name),
            "Unknown view: {name}"
        );
        self.edit_navigation(|nav| {
            nav.views.remove(name);
        })
    }

    /// Remove only the explicitly saved group; its descendants stay intact.
    pub fn remove_group(&mut self, name: &str) -> Result<()> {
        ensure!(
            self.doc.navigation.groups.contains_key(name),
            "Unknown group: {name}"
        );
        self.edit_navigation(|nav| {
            nav.groups.remove(name);
        })
    }

    pub fn recall_view(&mut self, name: &str) -> Result<()> {
        self.doc.view = *self
            .doc
            .navigation
            .views
            .get(name)
            .context("Unknown view")?;
        Ok(())
    }

    pub fn focus_group(&mut self, name: &str) -> Result<()> {
        let groups = &self.doc.navigation.groups;
        let mut members = HashSet::new();
        if let Some(ids) = groups.get(name) {
            members.extend(ids.iter().copied());
        }
        // BTreeMap keeps the subtree contiguous, without matching e.g. Handsome.
        let prefix = format!("{name}/");
        for (path, ids) in groups.range(prefix.clone()..) {
            if !path.starts_with(&prefix) {
                break;
            }
            members.extend(ids.iter().copied());
        }
        ensure!(!members.is_empty(), "Unknown group: {name}");
        let mut selection = Vec::with_capacity(members.len());
        let region = bounds(self.doc.items.iter().filter_map(|item| {
            if members.contains(&item.id) {
                selection.push(item.id);
                Some(item.bounds)
            } else {
                None
            }
        }))
        .context("No items in group")?;
        self.selection = selection;
        self.doc.view = View::fit(region, self.screen, 48.);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
