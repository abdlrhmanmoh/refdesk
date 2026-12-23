//! Moving the view: the hand tool, and Space or the middle or right button with
//! any tool.

use super::{Cx, Effect, Handler, Pointer, Preview};
use refdesk_core::Pt;

#[derive(Default)]
pub(super) struct Pan {
    /// Where the pointer was last, and whether the view has moved.
    last: Option<(Pt, bool)>,
}

impl Handler for Pan {
    fn press(&mut self, _: &Cx, p: Pointer) -> Vec<Effect> {
        self.last = Some((p.screen, false));
        vec![]
    }
    fn drag(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        let Some((last, moved)) = &mut self.last else {
            return vec![];
        };
        if *last == p.screen {
            return vec![];
        }
        let mut view = cx.source.view();
        view.center[0] -= (p.screen[0] - last[0]) / view.zoom;
        view.center[1] -= (p.screen[1] - last[1]) / view.zoom;
        (*last, *moved) = (p.screen, true);
        vec![Effect::View(view)]
    }
    fn release(&mut self, _: &Cx, _: Pointer) -> Vec<Effect> {
        match self.last.take() {
            Some((_, true)) => vec![Effect::ViewSettled],
            _ => vec![],
        }
    }
    fn cancel(&mut self) {
        self.last = None;
    }
    fn preview(&self, _: &Cx, _hover: Option<Pointer>, out: &mut Preview) {
        out.cursor = egui::CursorIcon::Grab;
    }
}
