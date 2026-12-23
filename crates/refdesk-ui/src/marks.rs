//! Lines a gesture draws over the board with the egui painter, in board units.

use egui::{Color32, Stroke, StrokeKind, pos2, vec2};
use refdesk_core::{Pt, Rect, View};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    /// The box a selection is being made with.
    Marquee(Rect),
    /// A level or upright line that a moving selection has snapped to.
    Guide([Pt; 2]),
    /// A grab point for resizing, at a board point, `size` being its width and
    /// height in screen pixels so that it stays the same size at any zoom.
    Handle { at: Pt, size: [f32; 2] },
    /// The eraser's brush, `radius` in screen pixels.
    Ring { at: Pt, radius: f32 },
    /// The frame of a crop, from its top left clockwise, with its eight handles.
    Crop([Pt; 4]),
}

/// Draw `mark` for a board shown in `area`.
pub(crate) fn paint(painter: &egui::Painter, area: egui::Rect, view: View, mark: &Mark) {
    let size = [f64::from(area.width()), f64::from(area.height())];
    let at = |p: Pt| {
        let [x, y] = view.screen(p, size);
        area.min + vec2(x as f32, y as f32)
    };
    match *mark {
        Mark::Marquee([x, y, w, h]) => {
            let coral = Color32::from_rgb(255, 133, 94);
            painter.rect(
                egui::Rect::from_min_max(at([x, y]), at([x + w, y + h])),
                0.,
                Color32::from_rgba_unmultiplied(255, 133, 94, 31),
                Stroke::new(1., coral),
                StrokeKind::Middle,
            );
        }
        // A dark halo keeps the line visible over light pictures.
        Mark::Guide([start, end]) => {
            let [a, b] = [at(start), at(end)].map(|p| pos2(p.x.floor() + 0.5, p.y.floor() + 0.5));
            let past = if a.x == b.x {
                vec2(0., 6.)
            } else {
                vec2(6., 0.)
            };
            let line = [a - past, b + past];
            painter.line_segment(line, Stroke::new(3., Color32::from_black_alpha(115)));
            painter.line_segment(line, Stroke::new(1., Color32::from_rgb(104, 225, 255)));
        }
        Mark::Handle { at: p, size } => {
            let center = at(p);
            let rect = egui::Rect::from_center_size(center, vec2(size[0], size[1]));
            painter.rect_filled(rect, 3., Color32::from_rgb(255, 133, 94));
        }
        Mark::Ring { at: p, radius } => {
            painter.circle_stroke(
                at(p),
                radius,
                Stroke::new(1., Color32::from_white_alpha(200)),
            );
        }
        Mark::Crop(corners) => {
            let ink = Color32::from_rgb(244, 244, 241);
            let [a, b, c, d] = corners
                .map(&at)
                .map(|p| pos2(p.x.floor() + 0.5, p.y.floor() + 0.5));
            painter.add(egui::Shape::closed_line(
                vec![a, b, c, d],
                Stroke::new(1., ink),
            ));
            let half = |p: egui::Pos2, q: egui::Pos2| p + (q - p) / 2.;
            for p in [a, b, c, d, half(a, b), half(b, c), half(c, d), half(d, a)] {
                let handle = egui::Rect::from_center_size(p, vec2(8., 8.));
                painter.rect_filled(handle, 1.5, ink);
            }
        }
    }
}
