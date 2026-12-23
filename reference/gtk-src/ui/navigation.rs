//! A single return point shared by double-click, image stepping and search.
use super::*;
use std::collections::HashSet;

struct ReturnView {
    camera: View,
    selection: Vec<u64>,
    focused: u64,
}

#[derive(Default)]
pub(super) struct Navigation {
    origin: Option<ReturnView>,
    pub(super) first_click: Option<(u64, Vec<u64>)>,
}

impl Navigation {
    // GTK selects on the first press (or collapses a group on release), before
    // telling us on the second press that this was a double-click.
    pub(super) fn remember_click(&mut self, id: u64, selection: &[u64]) {
        if self.origin.is_none() && selection != [id] {
            self.first_click = Some((id, selection.to_vec()));
        }
    }
}

impl Workspace {
    fn can_navigate(&self) -> bool {
        self.drag.is_none() && self.editing.is_none() && self.cropping.is_none()
    }

    pub(super) fn forget_view(&mut self) {
        self.navigation = Navigation::default();
    }

    pub(super) fn return_view(&mut self) -> bool {
        if !self.can_navigate() {
            return false;
        }
        let Some(mut origin) = self.navigation.origin.take() else {
            return false;
        };
        // The user or an MCP client may have deleted some items while browsing.
        if !origin.selection.is_empty() {
            let live: HashSet<_> = self.board.doc.items.iter().map(|i| i.id).collect();
            origin.selection.retain(|id| live.contains(id));
        }
        self.board.doc.view = origin.camera;
        self.board.selection = origin.selection;
        self.wheel = None;
        self.dirty = Some(Instant::now());
        true
    }

    pub(super) fn toggle_image(&mut self, id: u64) {
        if self
            .navigation
            .origin
            .as_ref()
            .is_some_and(|v| v.focused == id)
        {
            self.return_view();
            return;
        }
        let prior = self
            .navigation
            .first_click
            .take()
            .filter(|(hit, _)| *hit == id)
            .map(|(_, selection)| selection);
        let result = self.visit(id, prior);
        self.report(result);
    }

    /// Search can also visit notes and other non-image items.
    pub(super) fn visit_image(&mut self, id: u64) -> Result<()> {
        self.visit(id, None)
    }

    fn visit(&mut self, id: u64, prior: Option<Vec<u64>>) -> Result<()> {
        ensure!(self.can_navigate(), "Finish the current edit first");
        let b = &mut self.board;
        if let Some(origin) = &mut self.navigation.origin {
            b.focus(Some(id))?;
            origin.focused = id;
        } else {
            let camera = b.doc.view;
            let selection = prior.unwrap_or_else(|| b.selection.clone());
            b.focus(Some(id))?;
            self.navigation.origin = Some(ReturnView {
                camera,
                selection,
                focused: id,
            });
        }
        self.navigation.first_click = None;
        self.tool = Tool::Select;
        self.wheel = None;
        self.dirty = Some(Instant::now());
        Ok(())
    }

    pub(super) fn step_image(&mut self, forward: bool) {
        if !self.can_navigate() {
            return;
        }
        // Split next to the selection, then walk the stack once, wrapping
        // without allocating an image list or caching indices across edits.
        let b = &self.board;
        let pivot = b
            .selected()
            .and_then(|id| b.index(id).ok())
            .map_or(0, |n| n + usize::from(forward));
        let (before, after) = b.doc.items.split_at(pivot);
        let mut images = after
            .iter()
            .chain(before)
            .filter(|i| matches!(i.shape, Shape::Image { .. }));
        let next = if forward {
            images.next()
        } else {
            images.next_back()
        };
        let Some(item) = next else {
            self.show("No images to browse");
            return;
        };
        let result = self.visit_image(item.id);
        self.report(result);
    }
}
