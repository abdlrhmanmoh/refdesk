//! One return point for double-clicks, image stepping and search: looking at
//! an item does not change the board, and going back restores where it was.

use crate::BoardSource;
use refdesk_core::{Shape, View};
use std::collections::HashSet;

/// Where looking at an item started.
struct Origin {
    view: View,
    selection: Vec<u64>,
    /// The item being looked at now.
    focused: u64,
}

#[derive(Default)]
pub struct Navigation {
    origin: Option<Origin>,
    /// The view someone else moved the person to last.
    shown: Option<View>,
}

impl Navigation {
    /// Frame `id`, remembering where from unless already looking. `prior` is
    /// the selection from before a double-click's first click, when known.
    pub fn visit(&mut self, source: &mut dyn BoardSource, id: u64, prior: Option<Vec<u64>>) {
        match &mut self.origin {
            Some(origin) => {
                source.focus_item(id);
                origin.focused = id;
            }
            None => {
                let view = source.view();
                let selection = prior.unwrap_or_else(|| source.selection().to_vec());
                source.focus_item(id);
                self.origin = Some(Origin {
                    view,
                    selection,
                    focused: id,
                });
            }
        }
    }

    /// Frame `id`, or go back when it is already the one framed.
    pub fn toggle(&mut self, source: &mut dyn BoardSource, id: u64, prior: Option<Vec<u64>>) {
        if self.origin.as_ref().is_some_and(|o| o.focused == id) {
            self.back(source);
        } else {
            self.visit(source, id, prior);
        }
    }

    /// Go back to where looking started. True when there was somewhere to go.
    pub fn back(&mut self, source: &mut dyn BoardSource) -> bool {
        let Some(mut origin) = self.origin.take() else {
            return false;
        };
        // Items may have been deleted while browsing.
        let live: HashSet<u64> = source.items().iter().map(|i| i.id).collect();
        origin.selection.retain(|id| live.contains(id));
        source.set_view(origin.view);
        source.select(&origin.selection, false);
        true
    }

    /// Someone else moved the view from `from` to `to`. Going back leads to where
    /// the person was, also after several such moves in a row.
    pub fn moved(&mut self, from: View, selection: Vec<u64>, to: View) {
        let same = |a: View, b: View| a.center == b.center && a.zoom == b.zoom;
        if self.origin.is_none() || !self.shown.is_some_and(|v| same(v, from)) {
            self.origin = Some(Origin {
                view: from,
                selection,
                focused: 0,
            });
        }
        self.shown = Some(to);
    }

    pub fn forget(&mut self) {
        self.origin = None;
    }

    /// Frame the next or previous image, walking the stack once and wrapping.
    pub fn step(&mut self, source: &mut dyn BoardSource, forward: bool) {
        let items = source.items().clone();
        // A locked image can be looked at, but is not selected then.
        let focused = self.origin.as_ref().map(|o| o.focused);
        let pivot = source
            .selection()
            .first()
            .copied()
            .or(focused)
            .and_then(|id| items.iter().position(|i| i.id == id))
            .map_or(0, |n| n + usize::from(forward));
        let (before, after) = items.split_at(pivot.min(items.len()));
        let mut images = after
            .iter()
            .chain(before)
            .filter(|i| matches!(i.shape, Shape::Image(_)));
        let next = if forward {
            images.next()
        } else {
            images.next_back()
        };
        if let Some(item) = next {
            self.visit(source, item.id, None);
        }
    }
}
