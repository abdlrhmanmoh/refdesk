//! The eraser: a 7 px brush that rubs out the parts of lines it is swept over,
//! and arrows and rectangles as a whole, as one undo step when the sweep ends.

use super::{Cx, Effect, Handler, Pointer, Preview};
use crate::Mark;
use refdesk_core::{Edit, Item, Pt};
use std::collections::HashMap;

/// The brush's radius, in points, as in GTK.
const RADIUS: f64 = 7.;

#[derive(Default)]
pub(super) struct Eraser {
    sweep: Option<Sweep>,
}

struct Sweep {
    /// Where the brush was last.
    last: Pt,
    /// What it has left of the items that it has touched.
    left: HashMap<u64, Vec<Item>>,
}

impl Sweep {
    /// Take in the segment from `last` to `to`, then move on.
    fn through(&mut self, cx: &Cx, to: Pt) {
        let radius = RADIUS / cx.zoom();
        for item in cx.source.items().iter() {
            if item.hidden || item.locked {
                continue;
            }
            if let Some(left) = self.left.get_mut(&item.id) {
                *left = std::mem::take(left)
                    .into_iter()
                    .flat_map(|part| match part.rubbed(self.last, to, radius) {
                        Some(parts) => parts,
                        None => vec![part],
                    })
                    .collect();
            } else if let Some(parts) = item.rubbed(self.last, to, radius) {
                self.left.insert(item.id, parts);
            }
        }
        self.last = to;
    }
}

impl Handler for Eraser {
    fn press(&mut self, _cx: &Cx, p: Pointer) -> Vec<Effect> {
        self.sweep = Some(Sweep {
            last: p.world,
            left: HashMap::new(),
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
        if sweep.left.is_empty() {
            return vec![];
        }
        vec![Effect::Apply(Edit::Replace(
            sweep.left.into_iter().collect(),
        ))]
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
            out.removed.extend(sweep.left.keys());
            out.top.extend(sweep.left.values().flatten().cloned());
        }
    }
}
