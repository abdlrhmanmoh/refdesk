//! The note tool: a click places a note, a drag draws its box, and the typing
//! then happens in place (`editor.rs`). The note is added when that ends.

use super::{Cx, Effect, Handler, Pointer, Preview, select::between};
use crate::Mark;
use refdesk_core::{Item, Shape};

/// A box side drawn shorter than this, in screen pixels, was a click.
const DRAWN: f64 = 8.;

#[derive(Default)]
pub(super) struct Note {
    /// Where the button went down and where the pointer is.
    drag: Option<[Pointer; 2]>,
}

impl Handler for Note {
    fn press(&mut self, _cx: &Cx, p: Pointer) -> Vec<Effect> {
        self.drag = Some([p; 2]);
        vec![Effect::Select(vec![], false)]
    }

    fn drag(&mut self, _cx: &Cx, p: Pointer) -> Vec<Effect> {
        if let Some([_, now]) = &mut self.drag {
            *now = p;
        }
        vec![]
    }

    fn release(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        let Some([from, _]) = self.drag.take() else {
            return vec![];
        };
        let [x, y, w, h] = between(from.world, p.world);
        let zoom = cx.source.view().zoom;
        // Text of the chosen size on screen, at the zoom it was placed at.
        let size = (cx.letters / zoom).clamp(1., 300.);
        let width = if w * zoom >= DRAWN {
            w.max(3.5 * size)
        } else {
            15. * size
        };
        let shape = Shape::Note {
            text: String::new(),
            min_height: (h * zoom >= DRAWN).then_some(h),
        };
        let mut note = Item::new(0, shape, [x, y, width, 3. * size], cx.color, size);
        (note.opacity, note.plain) = (cx.opacity, cx.plain);
        vec![Effect::Write(Box::new(note))]
    }

    fn cancel(&mut self) {
        self.drag = None;
    }

    fn preview(&self, _cx: &Cx, _hover: Option<Pointer>, out: &mut Preview) {
        out.cursor = egui::CursorIcon::Text;
        if let Some([from, now]) = self.drag
            && from.world != now.world
        {
            out.marks
                .push(Mark::Marquee(between(from.world, now.world)));
        }
    }
}
