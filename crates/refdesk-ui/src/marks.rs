//! Lines a gesture draws over the board with the egui painter, in board units.

use egui::{Color32, Stroke, StrokeKind, pos2, vec2};
use refdesk_core::{Pt, Rect, View};

/// What the shell has the widget draw in. The default is that of a dark window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    /// The board where it has no color of its own.
    pub board: Color32,
    /// Around what is selected or typed, and to grab it by.
    pub mark: Color32,
    /// Lines that a moving selection has snapped to.
    pub guide: Color32,
    /// Light in every shell: what is drawn over dimmed pictures.
    pub pale: Color32,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            board: Color32::from_rgb(0x18, 0x1a, 0x1f),
            mark: Color32::from_rgb(0xff, 0x85, 0x5e),
            guide: Color32::from_rgb(0x68, 0xe1, 0xff),
            pale: Color32::from_rgb(0xf4, 0xf4, 0xf1),
        }
    }
}

/// `#rrggbb`, as boards name their colors.
pub(crate) fn hex(color: Color32) -> String {
    let [r, g, b, _] = color.to_array();
    format!("#{r:02x}{g:02x}{b:02x}")
}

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
pub(crate) fn paint(
    painter: &egui::Painter,
    area: egui::Rect,
    view: View,
    colors: &Colors,
    mark: &Mark,
) {
    let size = [f64::from(area.width()), f64::from(area.height())];
    let at = |p: Pt| {
        let [x, y] = view.screen(p, size);
        area.min + vec2(x as f32, y as f32)
    };
    match *mark {
        Mark::Marquee([x, y, w, h]) => {
            painter.rect(
                egui::Rect::from_min_max(at([x, y]), at([x + w, y + h])),
                0.,
                colors.mark.gamma_multiply_u8(31),
                Stroke::new(1., colors.mark),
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
            painter.line_segment(line, Stroke::new(1., colors.guide));
        }
        Mark::Handle { at: p, size } => {
            let center = at(p);
            let rect = egui::Rect::from_center_size(center, vec2(size[0], size[1]));
            painter.rect_filled(rect, 3., colors.mark);
        }
        Mark::Ring { at: p, radius } => {
            painter.circle_stroke(
                at(p),
                radius,
                Stroke::new(1., colors.pale.gamma_multiply_u8(200)),
            );
        }
        Mark::Crop(corners) => {
            let [a, b, c, d] = corners
                .map(&at)
                .map(|p| pos2(p.x.floor() + 0.5, p.y.floor() + 0.5));
            painter.add(egui::Shape::closed_line(
                vec![a, b, c, d],
                Stroke::new(1., colors.pale),
            ));
            let half = |p: egui::Pos2, q: egui::Pos2| p + (q - p) / 2.;
            for p in [a, b, c, d, half(a, b), half(b, c), half(c, d), half(d, a)] {
                let handle = egui::Rect::from_center_size(p, vec2(8., 8.));
                painter.rect_filled(handle, 1.5, colors.pale);
            }
        }
    }
}
