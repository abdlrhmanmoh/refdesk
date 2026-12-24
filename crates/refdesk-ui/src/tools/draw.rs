//! Pen, arrow, rectangle and ellipse: the mark is built as a preview and added
//! as one undo step when the button is released.

use super::{Cx, Effect, Handler, Pointer, Preview, Tool, select::between};
use refdesk_core::{Edit, Item, Pt, Rect, Shape, dist, ellipse};

/// The least distance between two points of a pen stroke, in screen pixels.
const SPACING: f64 = 0.65;
/// How close to level, upright or diagonal a straight pen line has to be to
/// become it, in degrees. Little, as lines in perspective are often nearly level.
const STICKY: f64 = 3.;

#[derive(Default)]
pub(super) struct Draw {
    drawing: Option<Drawing>,
}

struct Drawing {
    tool: Tool,
    from: Pt,
    item: Item,
    /// A pen line that Shift made straight. It stays so until the release, or
    /// letting go of Shift just before the button would add a hook to its end.
    straight: bool,
}

/// The point nearest to `to` that is level with `from`, above or below it, or on
/// a diagonal through it.
fn clean(from: Pt, to: Pt) -> Pt {
    // The tangent of 22.5 degrees, halfway to the diagonal.
    const HALFWAY: f64 = std::f64::consts::SQRT_2 - 1.;
    let [x, y] = [to[0] - from[0], to[1] - from[1]];
    if y.abs() <= x.abs() * HALFWAY {
        [to[0], from[1]]
    } else if x.abs() <= y.abs() * HALFWAY {
        [from[0], to[1]]
    } else {
        let side = (x.abs() + y.abs()) / 2.;
        [from[0] + side.copysign(x), from[1] + side.copysign(y)]
    }
}

/// `to`, or the `clean` point if the line to it is only a little off.
fn sticky(from: Pt, to: Pt) -> Pt {
    let at = clean(from, to);
    if dist(at, to) <= STICKY.to_radians().sin() * dist(from, to) {
        at
    } else {
        to
    }
}

/// The box dragged from `from`: a square with Shift.
fn dragged(from: Pt, p: Pointer) -> Rect {
    let [x, y] = [p.world[0] - from[0], p.world[1] - from[1]];
    let side = x.abs().max(y.abs());
    let to = match p.shift {
        true => [from[0] + side.copysign(x), from[1] + side.copysign(y)],
        false => p.world,
    };
    between(from, to)
}

impl Drawing {
    /// Follow the pointer, keeping the pen stroke's points apart.
    fn follow(&mut self, zoom: f64, p: Pointer) {
        let from = self.from;
        match &mut self.item.shape {
            Shape::Stroke { points, .. } if self.tool == Tool::Ellipse => {
                *points = ellipse(dragged(from, p));
                self.item.rebound();
            }
            Shape::Stroke { points, .. } => {
                let mut to = p.world;
                self.straight |= p.shift;
                if self.straight {
                    points.truncate(1);
                    self.item.bounds = [from[0], from[1], 0., 0.];
                    to = sticky(from, to);
                }
                if dist(*points.last().unwrap(), to) * zoom > SPACING {
                    points.push(to);
                    let [x, y, w, h] = self.item.bounds;
                    let (left, top) = (x.min(to[0]), y.min(to[1]));
                    self.item.bounds = [
                        left,
                        top,
                        (x + w).max(to[0]) - left,
                        (y + h).max(to[1]) - top,
                    ];
                }
            }
            Shape::Arrow { points } => {
                points[1] = match p.shift {
                    true => clean(from, p.world),
                    false => p.world,
                };
                self.item.rebound();
            }
            _ => self.item.bounds = dragged(from, p),
        }
    }

    /// The item as it would be added, or None when a tiny mark is dropped.
    fn finished(&self) -> Option<Item> {
        let item = &self.item;
        let kept = match item.shape {
            // A click with the pen is a dot.
            Shape::Stroke { .. } if self.tool == Tool::Pen => true,
            _ => item.bounds[2] + item.bounds[3] >= 1. && item.valid().is_ok(),
        };
        kept.then(|| item.clone())
    }
}

impl Handler for Draw {
    fn press(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        let shape = match cx.tool {
            // An ellipse is a stroke too, still without a size.
            Tool::Pen | Tool::Ellipse => Shape::Stroke {
                points: vec![p.world],
                pressure: vec![],
            },
            Tool::Arrow => Shape::Arrow {
                points: [p.world, p.world],
            },
            Tool::Rect => Shape::Rect,
            _ => return vec![],
        };
        let size = (cx.weight / cx.source.view().zoom).clamp(0.05, 1000.);
        let mut item = Item::new(0, shape, [p.world[0], p.world[1], 0., 0.], cx.color, size);
        item.opacity = cx.opacity;
        item.rebound();
        self.drawing = Some(Drawing {
            tool: cx.tool,
            from: p.world,
            item,
            straight: false,
        });
        // Drawing is not on the selection.
        vec![Effect::Select(vec![], false)]
    }

    fn drag(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        if let Some(drawing) = &mut self.drawing {
            drawing.follow(cx.source.view().zoom, p);
        }
        vec![]
    }

    fn release(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        let Some(mut drawing) = self.drawing.take() else {
            return vec![];
        };
        // The release may be further on than the last move.
        drawing.follow(cx.source.view().zoom, p);
        match drawing.finished() {
            Some(item) => vec![Effect::Apply(Edit::Add(vec![item]))],
            None => vec![],
        }
    }

    fn cancel(&mut self) {
        self.drawing = None;
    }

    fn preview(&self, _cx: &Cx, _hover: Option<Pointer>, out: &mut Preview) {
        out.cursor = egui::CursorIcon::Crosshair;
        if let Some(drawing) = &self.drawing {
            out.top.push(drawing.item.clone());
        }
    }
}
