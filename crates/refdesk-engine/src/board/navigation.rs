//! Saved views and named groups. Changing them is an undo step; looking is not.
use super::{Board, patch::Name};
use anyhow::{Context, Result, ensure};
use refdesk_core::{
    View, bounds,
    document::{Navigation, check_view, checked_name, group_path},
};
use std::{collections::HashSet, sync::Arc};

impl Board {
    fn edit_navigation(&mut self, name: Name, edit: impl FnOnce(&mut Navigation)) -> Result<()> {
        self.idle_only()?;
        let previous = self.doc.navigation.clone();
        edit(Arc::make_mut(&mut self.doc.navigation));
        let (step, marks) = self.histories.named(&previous, name);
        self.record(step, marks)
            .inspect_err(|_| self.doc.navigation = previous)
    }

    /// Name the current view.
    pub fn save_view(&mut self, name: &str) -> Result<()> {
        let name = checked_name(name)?;
        ensure!(
            !self.doc.navigation.views.contains_key(name),
            "View already exists: {name}"
        );
        let view = self.doc.view;
        check_view(view)?;
        self.edit_navigation(Name::View(name.to_owned()), |nav| {
            nav.views.insert(name.to_owned(), view.into());
        })
    }

    /// Name the selected items. `/` in the name nests groups.
    pub fn save_group(&mut self, name: &str) -> Result<()> {
        let name = group_path(name)?;
        ensure!(
            !self.doc.navigation.groups.contains_key(name),
            "Set already exists: {name}"
        );
        let ids: Vec<_> = self
            .chosen()
            .into_iter()
            .map(|n| self.doc.items[n].id)
            .collect();
        ensure!(!ids.is_empty(), "Select something first");
        self.edit_navigation(Name::Group(name.to_owned()), |nav| {
            nav.groups.insert(name.to_owned(), ids);
        })
    }

    pub fn remove_view(&mut self, name: &str) -> Result<()> {
        ensure!(
            self.doc.navigation.views.contains_key(name),
            "Unknown view: {name}"
        );
        self.edit_navigation(Name::View(name.to_owned()), |nav| {
            nav.views.remove(name);
        })
    }

    /// Remove only the explicitly saved group; its descendants stay intact.
    pub fn remove_group(&mut self, name: &str) -> Result<()> {
        ensure!(
            self.doc.navigation.groups.contains_key(name),
            "Unknown group: {name}"
        );
        self.edit_navigation(Name::Group(name.to_owned()), |nav| {
            nav.groups.remove(name);
        })
    }

    pub fn recall_view(&mut self, name: &str) -> Result<()> {
        let saved = self.doc.navigation.views.get(name);
        self.doc.view = saved.context("Unknown view")?.view();
        Ok(())
    }

    /// Select a named group with its subgroups and frame it. What is locked is
    /// framed too, but not selected.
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
            if members.contains(&item.id) && !item.is_unknown() {
                if !item.locked {
                    selection.push(item.id);
                }
                Some(item.outline())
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
