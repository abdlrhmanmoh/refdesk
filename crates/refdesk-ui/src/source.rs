//! What the widget needs from a board to draw it and work on it.

use refdesk_core::{Edit, Item, Pt, View};
use std::sync::Arc;

pub trait BoardSource {
    fn items(&self) -> &Arc<Vec<Item>>;
    fn view(&self) -> View;
    fn set_view(&mut self, view: View);
    fn background(&self) -> Option<String>;
    fn selection(&self) -> &[u64];
    /// Select these items and their groups, instead of or in addition to the
    /// others. Ids that are gone are skipped.
    fn select(&mut self, ids: &[u64], add: bool);
    /// Add an item and its group to the selection, or take them out.
    fn toggle(&mut self, id: u64);
    /// Change the items as they are now, as one undo step by the person.
    fn apply(&mut self, edit: Edit);
    fn fit(&mut self);
    fn focus_item(&mut self, id: u64);
    /// The board area's size in the view's pixels, for fit/framing math.
    fn set_screen_size(&mut self, size: Pt);
    /// The view settled after a pan or double-click; persist it if wanted.
    fn on_view_settled(&mut self) {}
}
