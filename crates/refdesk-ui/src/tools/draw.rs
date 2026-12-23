//! Pen, arrow and rectangle: the mark is built as a preview and added as one
//! undo step when the button is released.

use super::{Cx, Effect, Handler, Pointer, Preview};
use refdesk_core::{Edit, Item, Shape, dist};

/// The least distance between two points of a pen stroke, in screen pixels.
const SPACING: f64 = 0.65;

#[derive(Default)]
pub(super) struct Draw {
    drawing: Option<Drawing>,
}

struct Drawing {
    from: Pointer,
    item: Item,
}

impl Drawing {
    /// Follow the pointer, keeping the pen stroke's points apart.
    fn follow(&mut self, zoom: f64, p: Pointer) {
        match &mut self.item.shape {
            Shape::Stroke { points, .. } => {
                if dist(*points.last().unwrap(), p.world) * zoom > SPACING {
                    points.push(p.world);
                    let [x, y, ..] = self.item.bounds;
                    self.item.bounds = [
                        x.min(p.world[0]),
                        y.min(p.world[1]),
                        x.max(p.world[0]) - x.min(p.world[0]),
                        y.max(p.world[1]) - y.min(p.world[1]),
                    ];
                }
            }
            Shape::Arrow { points } => {
                points[1] = p.world;
                self.item.rebound();
            }
            _ => {
                let [x, y] = self.from.world;
                self.item.bounds = [
                    x.min(p.world[0]),
                    y.min(p.world[1]),
                    (p.world[0] - x).abs(),
                    (p.world[1] - y).abs(),
                ];
            }
        }
    }

    /// The item as it would be added, or None when a tiny mark is dropped.
    fn finished(&self) -> Option<Item> {
        let item = &self.item;
        let kept = match item.shape {
            // A click with the pen is a dot.
            Shape::Stroke { .. } => true,
            _ => item.bounds[2] + item.bounds[3] >= 1. && item.valid().is_ok(),
        };
        kept.then(|| item.clone())
    }
}

impl Handler for Draw {
    fn press(&mut self, cx: &Cx, p: Pointer) -> Vec<Effect> {
        let shape = match cx.tool {
            super::Tool::Pen => Shape::Stroke {
                points: vec![p.world],
                pressure: vec![],
            },
            super::Tool::Arrow => Shape::Arrow {
                points: [p.world, p.world],
            },
            super::Tool::Rect => Shape::Rect,
            _ => return vec![],
        };
        let size = (cx.weight / cx.source.view().zoom).clamp(0.05, 1000.);
        let mut item = Item::new(0, shape, [p.world[0], p.world[1], 0., 0.], cx.color, size);
        item.rebound();
        self.drawing = Some(Drawing { from: p, item });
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
