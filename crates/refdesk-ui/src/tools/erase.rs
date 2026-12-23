//! The eraser: a 7 px brush swept over strokes, arrows and frames, taken away
//! as one undo step when the sweep ends.

use super::{Cx, Effect, Handler, Pointer, Preview};
use crate::Mark;
use refdesk_core::{Edit, Pt};
use std::collections::HashSet;

/// The brush's radius, in screen pixels, as in GTK.
const RADIUS: f64 = 7.;

#[derive(Default)]
pub(super) struct Eraser {
    sweep: Option<Sweep>,
}

struct Sweep {
    /// Where the brush was last.
    last: Pt,
    /// What it has already gone through.
    erased: HashSet<u64>,
}

impl Sweep {
    /// Take in the segment from `last` to `to`, then move on.
    fn through(&mut self, cx: &Cx, to: Pt) {
        let radius = RADIUS / cx.source.view().zoom;
        for item in cx.source.items().iter() {
            if !self.erased.contains(&item.id)
                && !item.hidden
                && !item.locked
                && item.erased_by(self.last, to, radius)
            {
                self.erased.insert(item.id);
            }
        }
        self.last = to;
    }
}

impl Handler for Eraser {
    fn press(&mut self, _cx: &Cx, p: Pointer) -> Vec<Effect> {
        self.sweep = Some(Sweep {
            last: p.world,
            erased: HashSet::new(),
        });
        vec![]
    }

    fn drag(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        if let Some(sweep) = &mut self.sweep {
            sweep.through(cx, p.world);
        }
        vec![]
    }

    fn release(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        let Some(mut sweep) = self.sweep.take() else {
            return vec![];
        };
        // A click without a move still erases under the brush.
        sweep.through(cx, p.world);
        if sweep.erased.is_empty() {
            return vec![];
        }
        let mut ids: Vec<u64> = sweep.erased.into_iter().collect();
        ids.sort_unstable();
        vec![Effect::Apply(Edit::Remove(ids))]
    }

    fn cancel(&mut self) {
        self.sweep = None;
    }

    fn preview(&self, _cx: &Cx, hover: Option<Pointer>, out: &mut Preview) {
        out.cursor = egui::CursorIcon::Crosshair;
        let at = match &self.sweep {
            Some(sweep) => Some(sweep.last),
            None => hover.map(|p| p.world),
        };
        if let Some(at) = at {
            out.marks.push(Mark::Ring {
                at,
                radius: RADIUS as f32,
            });
        }
        if let Some(sweep) = &self.sweep {
            out.removed.extend(sweep.erased.iter().copied());
        }
    }
}
