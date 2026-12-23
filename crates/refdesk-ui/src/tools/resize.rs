//! Resize handles on the selection: the four corners of the box around it, and
//! the width and height of a single note. A drag only previews the change; the
//! release applies it as one undo step.

use super::{Cx, Effect, Handler, Pointer, Preview};
use crate::Mark;
use refdesk_core::{Change, Edit, Item, Pt, Shape, View, bounds, changed, dist, rotate};
use refdesk_text::note_bounds;
use std::collections::HashSet;

/// Distance from the selection box to a handle's centre, in screen pixels.
const OFFSET: f64 = 4.;
/// Radius of a corner handle, in screen pixels.
const RADIUS: f64 = 11.;
/// How small and how large a corner drag may scale the selection.
const SCALE: [f64; 2] = [0.02, 100.];
/// The board's limit for a side of an item.
const LONGEST: f64 = 1e6;

/// Where a press on the box of the selection resizes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handle {
    /// A corner, with its side of the box: -1 is left or top, 1 right or bottom.
    Corner { x: i8, y: i8 },
    /// The right edge of a note.
    Width,
    /// The bottom edge of a note.
    Height,
}

impl Handle {
    fn cursor(self) -> egui::CursorIcon {
        match self {
            Self::Corner { x, y } if x == y => egui::CursorIcon::ResizeNwSe,
            Self::Corner { .. } => egui::CursorIcon::ResizeNeSw,
            Self::Width => egui::CursorIcon::ResizeHorizontal,
            Self::Height => egui::CursorIcon::ResizeVertical,
        }
    }
}

/// The box the handles sit around: the selection's outline, or a single note's
/// own turned box, so that a note resizes along its own axes.
#[derive(Clone, Copy)]
struct Frame {
    center: Pt,
    size: Pt,
    rot: f64,
}

impl Frame {
    /// A point of the box, -1 being left or top and 1 right or bottom.
    fn at(self, x: f64, y: f64) -> Pt {
        let [dx, dy] = rotate(
            [x * self.size[0] / 2., y * self.size[1] / 2.],
            [0., 0.],
            self.rot,
        );
        [self.center[0] + dx, self.center[1] + dy]
    }
    /// Where a handle's centre is, `OFFSET` outside the box in screen pixels.
    fn handle(self, x: f64, y: f64, zoom: f64) -> Pt {
        let p = self.at(x, y);
        let [dx, dy] = rotate([x * OFFSET / zoom, y * OFFSET / zoom], [0., 0.], self.rot);
        [p[0] + dx, p[1] + dy]
    }
    fn handle_screen(self, view: View, size: Pt, x: f64, y: f64) -> Pt {
        view.screen(self.handle(x, y, view.zoom), size)
    }
}

/// The selected items that are shown and open to changes, back to front.
fn chosen<'a>(cx: &Cx<'a>) -> Vec<&'a Item> {
    let selected: HashSet<u64> = cx.source.selection().iter().copied().collect();
    cx.source
        .items()
        .iter()
        .filter(|i| !i.hidden && !i.locked && selected.contains(&i.id))
        .collect()
}

/// The note all alone in the selection, if that is what it is.
fn only_note<'a>(cx: &Cx<'a>) -> Option<&'a Item> {
    let mut chosen = chosen(cx);
    match chosen.pop()? {
        note if chosen.is_empty() && matches!(note.shape, Shape::Note { .. }) => Some(note),
        _ => None,
    }
}

fn frame(cx: &Cx) -> Option<Frame> {
    if let Some(note) = only_note(cx) {
        let [x, y, w, h] = note.bounds;
        return Some(Frame {
            center: [x + w / 2., y + h / 2.],
            size: [w, h],
            rot: note.rot,
        });
    }
    let [x, y, w, h] = bounds(chosen(cx).iter().map(|i| i.outline()))?;
    Some(Frame {
        center: [x + w / 2., y + h / 2.],
        size: [w, h],
        rot: 0.,
    })
}

/// How near a handle a press counts, in screen pixels. A small picture's is
/// smaller, so that its body stays easy to grab and move.
fn radius(cx: &Cx, frame: &Frame) -> f64 {
    let mut chosen = chosen(cx);
    match chosen.pop() {
        Some(picture) if chosen.is_empty() && matches!(picture.shape, Shape::Image(_)) => {
            (frame.size[0].min(frame.size[1]) * cx.source.view().zoom * 0.18).clamp(5., RADIUS)
        }
        _ => RADIUS,
    }
}

/// The handle under the pointer, if any.
fn handle_at(cx: &Cx, p: Pointer) -> Option<Handle> {
    let frame = frame(cx)?;
    let view = cx.source.view();
    let radius = radius(cx, &frame);
    let mut best: Option<(Handle, f64)> = None;
    for (x, y) in [(1., 1.), (-1., 1.), (1., -1.), (-1., -1.)] {
        let at = frame.handle_screen(view, cx.size, x, y);
        let d = dist(p.screen, at);
        if d < radius && best.is_none_or(|(_, nearest)| d < nearest) {
            best = Some((
                Handle::Corner {
                    x: x as i8,
                    y: y as i8,
                },
                d,
            ));
        }
    }
    if best.is_some() {
        return best.map(|(handle, _)| handle);
    }
    if only_note(cx).is_some() {
        let width = frame.handle_screen(view, cx.size, 1., 0.);
        if dist(p.screen, width) < radius {
            return Some(Handle::Width);
        }
        let height = frame.handle_screen(view, cx.size, 0., 1.);
        if dist(p.screen, height) < radius {
            return Some(Handle::Height);
        }
    }
    None
}

/// A resize under way.
struct Drag {
    handle: Handle,
    from: Pointer,
    now: Pointer,
    /// What stays put, in world units: the opposite corner, or the top left for
    /// a note's width and height handles.
    anchor: Pt,
    /// The box at the press.
    size: Pt,
    /// The items to scale.
    ids: Vec<u64>,
    /// The note at the press, which reflows instead of scaling.
    note: Option<Item>,
}

impl Drag {
    /// The change the drag asks for, if any.
    fn changes(&self) -> Vec<(u64, Change)> {
        if let Some(note) = &self.note {
            return note_change(self, note).into_iter().collect();
        }
        let Handle::Corner { x, y } = self.handle else {
            return vec![];
        };
        let [w, h] = self.size;
        let [dx, dy] = [
            self.now.world[0] - self.from.world[0],
            self.now.world[1] - self.from.world[1],
        ];
        let k = 1. + (dx * f64::from(x) * w + dy * f64::from(y) * h) / (w * w + h * h).max(1e-6);
        let k = k.clamp(SCALE[0], SCALE[1]);
        if k == 1. {
            return vec![];
        }
        self.ids
            .iter()
            .map(|&id| {
                (
                    id,
                    Change::Scale {
                        origin: self.anchor,
                        k,
                    },
                )
            })
            .collect()
    }

    /// The items as the drag would make them, positions and all: none unless
    /// every one of them fits the board, so a group never comes part way.
    fn landed(&self, items: &[Item]) -> Vec<(usize, Item)> {
        match changed(items, &self.changes()) {
            Ok(items)
                if !items.is_empty() && items.iter().all(|(_, item)| item.valid().is_ok()) =>
            {
                items
            }
            _ => vec![],
        }
    }
}

/// A note's new box: reflowed to the dragged width and height, with the anchor
/// kept where it was.
fn note_change(drag: &Drag, note: &Item) -> Option<(u64, Change)> {
    let Shape::Note { text, min_height } = &note.shape else {
        return None;
    };
    let [_, _, w, h] = note.bounds;
    let [dx, dy] = [
        drag.now.world[0] - drag.from.world[0],
        drag.now.world[1] - drag.from.world[1],
    ];
    // The pointer's way along the note's own axes.
    let [dx, dy] = rotate([dx, dy], [0., 0.], -note.rot);
    let least = 3.5 * note.size;
    let (width, min) = match drag.handle {
        Handle::Corner { x, y } => {
            let width = (w + f64::from(x) * dx).clamp(least, LONGEST);
            let height = (h + f64::from(y) * dy).clamp(0., LONGEST);
            (Some(width), (height > 0.).then_some(height))
        }
        Handle::Width => (Some((w + dx).clamp(least, LONGEST)), *min_height),
        Handle::Height => (Some(w), Some((h + dy).clamp(0., LONGEST))),
    };
    let [_, _, nw, nh] = note_bounds([0., 0.], text, note.size, width, min);
    if nw == w && nh == h && min == *min_height {
        return None;
    }
    // Where the anchor is from the middle of the new box.
    let [ax, ay] = match drag.handle {
        Handle::Corner { x, y } => [-f64::from(x) * nw / 2., -f64::from(y) * nh / 2.],
        Handle::Width | Handle::Height => [-nw / 2., -nh / 2.],
    };
    let [rx, ry] = rotate([ax, ay], [0., 0.], note.rot);
    let center = [drag.anchor[0] - rx, drag.anchor[1] - ry];
    Some((
        note.id,
        Change::NoteBox {
            bounds: [center[0] - nw / 2., center[1] - nh / 2., nw, nh],
            min_height: min,
        },
    ))
}

#[derive(Default)]
pub(super) struct Resize {
    drag: Option<Drag>,
}

impl Resize {
    /// Whether a press here starts resizing.
    pub(super) fn grabs(&self, cx: &Cx, p: Pointer) -> bool {
        handle_at(cx, p).is_some()
    }
}

impl Handler for Resize {
    fn press(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        let Some(handle) = handle_at(cx, p) else {
            return vec![];
        };
        let Some(frame) = frame(cx) else {
            return vec![];
        };
        let (x, y) = match handle {
            Handle::Corner { x, y } => (-f64::from(x), -f64::from(y)),
            Handle::Width | Handle::Height => (-1., -1.),
        };
        self.drag = Some(Drag {
            handle,
            from: p,
            now: p,
            anchor: frame.at(x, y),
            size: frame.size,
            ids: chosen(cx).iter().map(|i| i.id).collect(),
            note: only_note(cx).cloned(),
        });
        vec![]
    }

    fn drag(&mut self, _cx: &Cx, p: Pointer) -> Vec<Effect> {
        if let Some(drag) = &mut self.drag {
            drag.now = p;
        }
        vec![]
    }

    fn release(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        let Some(mut drag) = self.drag.take() else {
            return vec![];
        };
        drag.now = p;
        // The same all-or-nothing rule as the preview: a change that would
        // leave the board's limits is not applied.
        if drag.landed(cx.source.items()).is_empty() {
            vec![]
        } else {
            vec![Effect::Apply(Edit::Change(drag.changes()))]
        }
    }

    fn cancel(&mut self) {
        self.drag = None;
    }

    fn preview(&self, cx: &Cx, hover: Option<Pointer>, out: &mut Preview) {
        if let Some(drag) = &self.drag {
            out.cursor = drag.handle.cursor();
            out.moved.extend(
                drag.landed(cx.source.items())
                    .into_iter()
                    .map(|(_, item)| (item.id, item)),
            );
            return;
        }
        let Some(frame) = frame(cx) else {
            return;
        };
        let note = only_note(cx).is_some();
        for (x, y) in [(1., 1.), (-1., 1.), (1., -1.), (-1., -1.)] {
            out.marks.push(Mark::Handle {
                at: frame.handle(x, y, cx.source.view().zoom),
                size: [RADIUS as f32; 2],
            });
        }
        if note {
            out.marks.push(Mark::Handle {
                at: frame.handle(1., 0., cx.source.view().zoom),
                size: [6., 16.],
            });
            out.marks.push(Mark::Handle {
                at: frame.handle(0., 1., cx.source.view().zoom),
                size: [16., 6.],
            });
        }
        if let Some(p) = hover
            && let Some(handle) = handle_at(cx, p)
        {
            out.cursor = handle.cursor();
        }
    }
}
