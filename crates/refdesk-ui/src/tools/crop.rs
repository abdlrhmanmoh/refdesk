//! Cropping one picture: the whole of it is shown, with a frame around the part
//! to keep and eight handles on it. Nothing changes until the crop is applied,
//! by Enter or a press outside the frame, as one undo step.

use super::{Cx, Effect, Handler, Pointer, Preview, Tool};
use crate::Mark;
use refdesk_core::{Change, Edit, Item, Pt, Rect, Shape, inside, rotate};

/// How near an edge, in points, a press takes hold of it.
const NEAR: f64 = 10.;
/// The least side of a crop, in points.
const LEAST: f64 = 8.;
/// A whole picture file, in fractions of it.
const WHOLE: Rect = [0., 0., 1., 1.];

/// Which of the left, top, right and bottom edges a drag moves; with none of
/// them it moves the frame.
type Edges = [bool; 4];

/// Whether cropping can start on this item, or go on.
pub(crate) fn croppable(item: &Item) -> bool {
    matches!(item.shape, Shape::Image(_)) && !item.hidden && !item.locked
}

/// The topmost picture under the pointer, also when something is drawn on it.
fn picture_at(cx: &Cx, p: Pt) -> Option<u64> {
    let mut items = cx.source.items().iter().rev();
    let picture = items.find(|i| croppable(i) && i.hit(p, 0.));
    picture.map(|i| i.id)
}

/// The part of its file that a picture shows.
fn shown(item: &Item) -> Rect {
    item.picture().and_then(|p| p.crop).unwrap_or(WHOLE)
}

#[derive(Default)]
pub(super) struct Crop {
    /// The picture, or `None` until one is clicked.
    id: Option<u64>,
    /// What the person has chosen to keep, in fractions of the file, so that it
    /// stays on the same pixels when an AI moves or turns the picture
    /// meanwhile. None until they drag.
    kept: Option<Rect>,
    drag: Option<Drag>,
}

struct Drag {
    edges: Edges,
    from: Pointer,
    /// What the frame held at the press, in fractions of the file.
    before: Rect,
    /// What the person had chosen by then, put back when the drag returns.
    chosen: Option<Rect>,
}

impl Crop {
    pub(super) fn new(id: Option<u64>) -> Self {
        Self {
            id,
            ..Self::default()
        }
    }

    /// The picture as it is now, if it can still be cropped.
    fn picture<'a>(&self, cx: &Cx<'a>) -> Option<&'a Item> {
        let id = self.id?;
        let items = cx.source.items();
        items.iter().find(|i| i.id == id).filter(|i| croppable(i))
    }

    /// Where the frame is on the board, before the picture's `rot`.
    fn frame(&self, item: &Item) -> Option<Rect> {
        item.file_region(self.kept.unwrap_or_else(|| shown(item)))
    }

    /// Apply what was chosen, if it is not what the picture already shows, and
    /// go back to selecting.
    fn apply(&mut self, cx: &Cx) -> Vec<Effect> {
        let mut out = vec![];
        if let Some(item) = self.picture(cx)
            && let Some(kept) = self.kept
            && kept
                .iter()
                .zip(shown(item))
                .any(|(a, b)| (a - b).abs() > 1e-9)
            && let Some(keep) = item.file_region(kept)
        {
            out.push(Effect::Apply(Edit::Change(vec![(
                item.id,
                Change::Crop(keep),
            )])));
        }
        out.push(Effect::Tool(Tool::Select));
        out
    }
}

/// A board point along the picture's own axes, where `rot` is undone.
fn local(item: &Item, p: Pt) -> Pt {
    rotate(p, item.center(), -item.rot)
}

/// What a press at `p` takes hold of; None outside the frame.
fn edges_at(item: &Item, frame: Rect, p: Pt, zoom: f64) -> Option<Edges> {
    let near = NEAR / zoom;
    let [x, y] = local(item, p);
    let [l, t, w, h] = frame;
    // The nearer of two sides, when the frame is too narrow to tell them apart.
    let sides = |p: f64, start: f64, length: f64| {
        let (a, b) = ((p - start).abs(), (p - start - length).abs());
        (a <= near && a <= b, b <= near && b < a)
    };
    inside(frame, [x, y], near).then(|| {
        let ((left, right), (top, bottom)) = (sides(x, l, w), sides(y, t, h));
        [left, top, right, bottom]
    })
}

/// The frame after moving `edges`, or all of it, by `d`: never outside the
/// whole picture, and no side shorter than `LEAST`.
fn dragged(frame: Rect, full: Rect, edges: Edges, [dx, dy]: Pt, zoom: f64) -> Rect {
    let [fl, ft, fw, fh] = full;
    let [l, t, w, h] = frame;
    if edges == [false; 4] {
        return [
            (l + dx).min(fl + fw - w).max(fl),
            (t + dy).min(ft + fh - h).max(ft),
            w,
            h,
        ];
    }
    // The board also refuses a crop of a thousandth of the picture or less.
    let [least_w, least_h] = [fw, fh].map(|side| (LEAST / zoom).max(side * 2e-3));
    let (mut l, mut t, mut r, mut b) = (l, t, l + w, t + h);
    if edges[0] {
        l = (l + dx).min(r - least_w).max(fl);
    }
    if edges[1] {
        t = (t + dy).min(b - least_h).max(ft);
    }
    if edges[2] {
        r = (r + dx).max(l + least_w).min(fl + fw);
    }
    if edges[3] {
        b = (b + dy).max(t + least_h).min(ft + fh);
    }
    [l, t, r - l, b - t]
}

/// The cursor for a hold on the frame, turned with the picture.
fn cursor([left, top, right, bottom]: Edges, rot: f64) -> egui::CursorIcon {
    use egui::CursorIcon::{Move, ResizeHorizontal, ResizeNeSw, ResizeNwSe, ResizeVertical};
    let side = |a: bool, b: bool| f64::from(u8::from(b)) - f64::from(u8::from(a));
    let out = [side(left, right), side(top, bottom)];
    if out == [0., 0.] {
        return Move;
    }
    let [x, y] = rotate(out, [0., 0.], rot);
    let eighths = (y.atan2(x).to_degrees().rem_euclid(180.) / 45.).round();
    [ResizeHorizontal, ResizeNwSe, ResizeVertical, ResizeNeSw][eighths as usize % 4]
}

impl Handler for Crop {
    fn press(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        if self.id.is_none() {
            let Some(id) = picture_at(cx, p.world) else {
                return vec![];
            };
            return vec![Effect::Select(vec![id], false), Effect::Crop(id)];
        }
        let zoom = cx.zoom();
        let hold = self.picture(cx).and_then(|item| {
            let edges = edges_at(item, self.frame(item)?, p.world, zoom)?;
            Some((edges, self.kept.unwrap_or_else(|| shown(item))))
        });
        let Some((edges, before)) = hold else {
            return self.apply(cx);
        };
        self.drag = Some(Drag {
            edges,
            from: p,
            before,
            chosen: self.kept,
        });
        vec![]
    }

    fn drag(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        let (Some(drag), Some(item)) = (&self.drag, self.picture(cx)) else {
            return vec![];
        };
        // A press alone changes nothing, also where the limits would.
        if p.screen == drag.from.screen {
            self.kept = drag.chosen;
            return vec![];
        }
        let (Some(full), Some(frame)) = (item.full(), item.file_region(drag.before)) else {
            return vec![];
        };
        let by = [
            p.world[0] - drag.from.world[0],
            p.world[1] - drag.from.world[1],
        ];
        let by = rotate(by, [0., 0.], -item.rot);
        let keep = dragged(frame, full, drag.edges, by, cx.zoom());
        let mut cropped = item.clone();
        if cropped.crop_to(Some(keep)).is_ok() {
            self.kept = Some(shown(&cropped));
        }
        vec![]
    }

    fn release(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        // The release may be further on than the last move.
        let out = self.drag(cx, p);
        self.drag = None;
        out
    }

    fn enter(&mut self, cx: &Cx) -> Vec<Effect> {
        self.apply(cx)
    }

    /// A picture that was deleted, hidden or locked meanwhile ends the crop.
    fn check(&mut self, cx: &Cx) -> Vec<Effect> {
        match self.picture(cx) {
            None if self.id.is_some() => vec![Effect::Tool(Tool::Select)],
            _ => vec![],
        }
    }

    fn cancel(&mut self) {
        *self = Self::default();
    }

    fn preview(&self, cx: &Cx, hover: Option<Pointer>, out: &mut Preview) {
        let Some(item) = self.picture(cx) else {
            if hover.is_some_and(|p| picture_at(cx, p.world).is_some()) {
                out.cursor = egui::CursorIcon::PointingHand;
            }
            return;
        };
        let Some(keep @ [x, y, w, h]) = self.frame(item) else {
            return;
        };
        out.crop = Some(refdesk_canvas::Crop { id: item.id, keep });
        let corners = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
        out.marks.push(Mark::Crop(
            corners.map(|p| rotate(p, item.center(), item.rot)),
        ));
        let zoom = cx.zoom();
        let edges = match &self.drag {
            Some(drag) => Some(drag.edges),
            None => hover.and_then(|p| edges_at(item, keep, p.world, zoom)),
        };
        if let Some(edges) = edges {
            out.cursor = cursor(edges, item.rot);
        }
    }
}
