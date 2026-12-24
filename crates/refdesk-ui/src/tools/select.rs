//! The select tool: click, Shift+click, box select and moving with snapping, and
//! the boxes and links of notes.

use super::{Cx, Effect, Handler, Pointer, Preview, resize::Resize};
use crate::Mark;
use refdesk_core::{
    Change, Edit, Item, Pt, Rect, Shape, View, align, bounds, changed, dist, movable,
};
use refdesk_text::{NoteHit, note_at, toggle_check};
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
    /// On a box or link, which a click acts on and a drag moves with its note.
    Part {
        from: Pointer,
        id: u64,
        part: NoteHit,
    },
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

/// The box or link of a note under the pointer. With Shift a click is about the
/// selection, wherever on the note it is.
fn part<'a>(cx: &Cx<'a>, p: Pointer) -> Option<(&'a Item, NoteHit)> {
    if p.shift || p.pan {
        return None;
    }
    let id = hit(cx, p.world)?;
    let item = cx.source.items().iter().find(|i| i.id == id)?;
    let Shape::Note { text, .. } = &item.shape else {
        return None;
    };
    // The window must not wait for the system's fonts; without them the note is
    // not on screen yet either.
    if refdesk_text::needs_system_fonts(text) && !refdesk_text::system_fonts_ready() {
        return None;
    }
    Some((item, note_at(item, p.world)?))
}

/// The same, if a click there is not one on the note: a link needs Ctrl.
fn clickable<'a>(cx: &Cx<'a>, p: Pointer) -> Option<(&'a Item, NoteHit)> {
    part(cx, p).filter(|(_, part)| p.free || matches!(part, NoteHit::Check(_)))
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

impl Select {
    /// Take hold of an item, to move it or to select it by a click.
    fn take(&mut self, cx: &Cx, p: Pointer, id: u64) -> Vec<Effect> {
        let selection = cx.source.selection();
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
        if let Some((note, part)) = clickable(cx, p) {
            self.gesture = Some(Gesture::Part {
                from: p,
                id: note.id,
                part,
            });
            return vec![];
        }
        // What a double-click on an image goes back to.
        if self.clicked.is_none()
            && cx
                .source
                .items()
                .iter()
                .any(|i| i.id == id && matches!(i.shape, Shape::Image(_)))
        {
            self.clicked = Some((id, selection.to_vec()));
        }
        self.take(cx, p, id)
    }

    fn drag(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        match &mut self.gesture {
            Some(Gesture::Part { from, id, .. }) => {
                let (from, id) = (*from, *id);
                if dist(from.screen, p.screen) < SLOP {
                    return vec![];
                }
                // Not a click after all: as if the note itself had been pressed.
                let out = self.take(cx, from, id);
                // The board selects it only after this, which is too late when
                // this is also the release.
                let items = cx.source.items();
                let group = items.iter().find(|i| i.id == id).and_then(|i| i.group);
                let mut moved = cx.source.selection().to_vec();
                if !out.is_empty() {
                    let with = |i: &&Item| i.id == id || group.is_some() && i.group == group;
                    moved = items.iter().filter(with).map(|i| i.id).collect();
                }
                if let Some(Gesture::Move { now, ids, .. }) = &mut self.gesture {
                    *now = p;
                    *ids = Some(moved);
                }
                out
            }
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
            Some(Gesture::Part { from, id, part }) => {
                // The note may have been changed by someone else meanwhile.
                let Some((note, now)) = clickable(cx, from) else {
                    return out;
                };
                if note.id != id || now != part {
                    return out;
                }
                match (part, &note.shape) {
                    (NoteHit::Link(address), _) => out.push(Effect::Open(address)),
                    (NoteHit::Check(row), Shape::Note { text, .. }) => {
                        let change = Change::Text {
                            text: toggle_check(text, row),
                            // A tick takes no room, so the note keeps its size.
                            bounds: note.bounds,
                        };
                        out.push(Effect::Apply(Edit::Change(vec![(id, change)])));
                    }
                    _ => {}
                }
            }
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
        // Both clicks have been acted on.
        if clickable(cx, p).is_some() {
            return vec![];
        }
        let hit = hit(cx, p.world);
        // A picture is framed alone, and framed again to go back.
        let picture = hit.is_some_and(|id| {
            cx.source
                .items()
                .iter()
                .any(|i| i.id == id && matches!(i.shape, Shape::Image(_)))
        });
        // A note is typed into.
        let note = cx
            .source
            .items()
            .iter()
            .find(|i| Some(i.id) == hit && matches!(i.shape, Shape::Note { .. }));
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
        if matches!(
            self.gesture,
            None | Some(Gesture::Resize | Gesture::Part { .. })
        ) {
            self.resize.preview(cx, hover, out);
        }
        if let Some(p) = hover
            && matches!(self.gesture, None | Some(Gesture::Part { .. }))
            && !self.resize.grabs(cx, p)
        {
            match part(cx, p) {
                Some((note, NoteHit::Check(_))) if !note.locked => {
                    out.cursor = egui::CursorIcon::PointingHand;
                }
                Some((_, NoteHit::Link(_))) if p.free => {
                    out.cursor = egui::CursorIcon::PointingHand;
                }
                Some((_, NoteHit::Link(address))) => out.link = Some(address),
                _ => {}
            }
        }
    }
}
