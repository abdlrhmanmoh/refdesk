//! The select tool: click, Shift+click, box select and moving with snapping.

use super::{Cx, Effect, Handler, Pointer, Preview, resize::Resize};
use crate::Mark;
use refdesk_core::{Change, Edit, Pt, Rect, View, align, bounds, changed, dist, movable};
use std::collections::HashSet;

/// How far the pointer goes, in screen pixels, before a press moves items and
/// before they snap.
const SLOP: f64 = 3.;

#[derive(Default)]
pub(super) struct Select {
    gesture: Option<Gesture>,
    resize: Resize,
    /// The last press on an image: its id and the selection before that click,
    /// which a double-click goes back to.
    clicked: Option<(u64, Vec<u64>)>,
}

enum Gesture {
    Move {
        from: Pointer,
        now: Pointer,
        /// The selection, once the pointer has gone far enough to move it.
        ids: Option<Vec<u64>>,
        /// An item of a larger selection, to be chosen alone by a plain click.
        click: Option<u64>,
    },
    Marquee {
        from: Pt,
        now: Pt,
        /// The selection the box adds to.
        base: Vec<u64>,
    },
    Resize,
}

/// The topmost item under the pointer, looking through locked ones. Lines and
/// drawn frames are hit on the line, so that what a frame surrounds stays
/// reachable.
pub(super) fn hit(cx: &Cx, world: Pt) -> Option<u64> {
    let near = 5. / cx.source.view().zoom;
    cx.source
        .items()
        .iter()
        .rev()
        .find(|item| !item.hidden && !item.locked && item.hit(world, near))
        .map(|item| item.id)
}

pub(super) fn between([a, b]: Pt, [x, y]: Pt) -> Rect {
    [a.min(x), b.min(y), (x - a).abs(), (y - b).abs()]
}

/// What dragging `ids` from `from` to `to` does, and the guides it snaps to.
/// Always measured from the press, on the items as they are now.
fn moving(cx: &Cx, ids: &[u64], from: Pointer, to: Pointer) -> (Vec<(u64, Change)>, Vec<[Pt; 2]>) {
    let items = cx.source.items();
    let chosen: HashSet<u64> = ids.iter().copied().collect();
    let mut by = [to.world[0] - from.world[0], to.world[1] - from.world[1]];
    let mut guides = vec![];
    // With Shift only the longer way counts.
    let locked = to.shift.then(|| usize::from(by[0].abs() >= by[1].abs()));
    if let Some(axis) = locked {
        by[axis] = 0.;
    }
    if !to.free && dist(from.screen, to.screen) >= SLOP {
        let outlines = movable(items, &chosen)
            .into_iter()
            .map(|n| items[n].outline());
        if let Some([x, y, w, h]) = bounds(outlines) {
            let view: View = cx.source.view();
            let mut snap = align(
                items,
                &chosen,
                [x + by[0], y + by[1], w, h],
                view.region(cx.size),
                view.zoom,
            );
            if let Some(axis) = locked {
                // Lines across the way it moves are all that it can reach.
                snap.shift[axis] = 0.;
                snap.guides.retain(|[a, b]| a[1 - axis] == b[1 - axis]);
            }
            by = [by[0] + snap.shift[0], by[1] + snap.shift[1]];
            guides = snap.guides;
        }
    }
    let changes = if by == [0., 0.] {
        vec![]
    } else {
        ids.iter().map(|&id| (id, Change::Move(by))).collect()
    };
    (changes, guides)
}

impl Handler for Select {
    fn press(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        if self.resize.grabs(cx, p) {
            self.gesture = Some(Gesture::Resize);
            return self.resize.press(cx, p);
        }
        let selection = cx.source.selection();
        let Some(id) = hit(cx, p.world) else {
            let base = if p.shift { selection.to_vec() } else { vec![] };
            self.gesture = Some(Gesture::Marquee {
                from: p.world,
                now: p.world,
                base: base.clone(),
            });
            return vec![Effect::Select(base, false)];
        };
        if p.shift {
            return vec![Effect::Toggle(id)];
        }
        // What a double-click on an image goes back to.
        if self.clicked.is_none()
            && cx
                .source
                .items()
                .iter()
                .any(|i| i.id == id && matches!(i.shape, refdesk_core::Shape::Image(_)))
        {
            self.clicked = Some((id, selection.to_vec()));
        }
        let already = selection.contains(&id);
        self.gesture = Some(Gesture::Move {
            from: p,
            now: p,
            ids: None,
            click: (already && selection.len() > 1).then_some(id),
        });
        if already {
            vec![]
        } else {
            vec![Effect::Select(vec![id], false)]
        }
    }

    fn drag(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        match &mut self.gesture {
            Some(Gesture::Move { from, now, ids, .. }) => {
                *now = p;
                if ids.is_none() && dist(from.screen, p.screen) >= SLOP {
                    *ids = Some(cx.source.selection().to_vec());
                }
                vec![]
            }
            Some(Gesture::Marquee { from, now, base }) => {
                *now = p.world;
                let area = between(*from, *now);
                let had: HashSet<u64> = base.iter().copied().collect();
                let mut ids = base.clone();
                ids.extend(
                    cx.source
                        .items()
                        .iter()
                        .filter(|i| {
                            !i.hidden && !i.locked && !had.contains(&i.id) && i.touches(area)
                        })
                        .map(|i| i.id),
                );
                vec![Effect::Select(ids, false)]
            }
            Some(Gesture::Resize) => self.resize.drag(cx, p),
            None => vec![],
        }
    }

    fn release(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        // The release may be further on than the last move.
        let mut out = self.drag(cx, p);
        match self.gesture.take() {
            Some(Gesture::Move {
                from, ids, click, ..
            }) => {
                let changes = ids.map(|ids| moving(cx, &ids, from, p).0);
                match (changes, click) {
                    (Some(changes), _) if !changes.is_empty() => {
                        out.push(Effect::Apply(Edit::Change(changes)));
                    }
                    (_, Some(id)) => out.push(Effect::Select(vec![id], false)),
                    _ => {}
                }
            }
            Some(Gesture::Resize) => out.extend(self.resize.release(cx, p)),
            _ => {}
        }
        out
    }

    fn double_click(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        // With Shift, two quick clicks only toggle twice.
        if p.shift {
            return vec![];
        }
        let hit = hit(cx, p.world);
        // A picture is framed alone, and framed again to go back.
        let picture = hit.is_some_and(|id| {
            cx.source
                .items()
                .iter()
                .any(|i| i.id == id && matches!(i.shape, refdesk_core::Shape::Image(_)))
        });
        // A note is typed into.
        let note = cx
            .source
            .items()
            .iter()
            .find(|i| Some(i.id) == hit && matches!(i.shape, refdesk_core::Shape::Note { .. }));
        if let Some(note) = note {
            return vec![Effect::Write(Box::new(note.clone()))];
        }
        match hit {
            Some(id) if picture => {
                let prior = self
                    .clicked
                    .take()
                    .filter(|(clicked, _)| *clicked == id)
                    .map(|(_, selection)| selection);
                vec![Effect::Visit(id, prior), Effect::ViewSettled]
            }
            hit => vec![Effect::Focus(hit), Effect::ViewSettled],
        }
    }

    fn cancel(&mut self) {
        self.gesture = None;
        self.resize.cancel();
    }

    fn preview(&self, cx: &Cx, hover: Option<Pointer>, out: &mut Preview) {
        match &self.gesture {
            Some(Gesture::Move {
                from,
                now,
                ids: Some(ids),
                ..
            }) => {
                let (changes, guides) = moving(cx, ids, *from, *now);
                // Moving cannot fail: only crops can.
                let items = changed(cx.source.items(), &changes).unwrap_or_default();
                if !items.is_empty() {
                    out.marks.extend(guides.into_iter().map(Mark::Guide));
                }
                out.moved
                    .extend(items.into_iter().map(|(_, item)| (item.id, item)));
            }
            Some(Gesture::Marquee { from, now, .. }) if from != now => {
                out.marks.push(Mark::Marquee(between(*from, *now)));
            }
            _ => {}
        }
        if matches!(self.gesture, None | Some(Gesture::Resize)) {
            self.resize.preview(cx, hover, out);
        }
    }
}
