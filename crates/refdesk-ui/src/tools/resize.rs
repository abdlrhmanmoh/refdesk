//! Resize handles on the selection. Not built yet: the select tool asks `grabs`
//! on every press, hands the whole gesture here when it says yes, and always
//! calls `preview`, where the handles belong.

use super::{Cx, Handler, Pointer};

#[derive(Default)]
pub(super) struct Resize;

impl Resize {
    /// Whether a press here starts resizing.
    pub(super) fn grabs(&self, _cx: &Cx, _p: Pointer) -> bool {
        false
    }
}

impl Handler for Resize {}
