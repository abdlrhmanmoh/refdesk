use super::{ARROW_WING, Item, Pt, Shape, arrow_head, segment};

fn opposite_sides(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let side = |p: Pt| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    side(c) * side(d) < 0.
}

impl Item {
    /// Does a circular brush swept in board coordinates touch this item's ink?
    pub fn erased_by(&self, from: Pt, to: Pt, radius: f64) -> bool {
        // Stored arrow bounds cover only the shaft.
        let pad = match self.shape {
            Shape::Image { .. } | Shape::Note { .. } => return false,
            Shape::Arrow { .. } => self.size * ARROW_WING,
            _ => 0.,
        };
        let reach = radius + self.size / 2.;
        let left = from[0].min(to[0]) - reach;
        let top = from[1].min(to[1]) - reach;
        let right = from[0].max(to[0]) + reach;
        let bottom = from[1].max(to[1]) + reach;
        let [x, y, w, h] = self.bounds;
        if x - pad > right || y - pad > bottom || x + w + pad < left || y + h + pad < top {
            return false;
        }

        let hits = |a: Pt, b: Pt| {
            if a[0].min(b[0]) > right
                || a[1].min(b[1]) > bottom
                || a[0].max(b[0]) < left
                || a[1].max(b[1]) < top
            {
                return false;
            }
            // Unless the segments cross, a closest pair includes an endpoint.
            (opposite_sides(a, b, from, to) && opposite_sides(from, to, a, b))
                || segment(from, a, b) <= reach
                || segment(to, a, b) <= reach
                || segment(a, from, to) <= reach
                || segment(b, from, to) <= reach
        };
        let path = |pts: &[Pt]| pts.windows(2).any(|p| hits(p[0], p[1]));
        match &self.shape {
            Shape::Stroke { points } => match points.as_slice() {
                [p] => segment(*p, from, to) <= reach,
                pts => path(pts),
            },
            Shape::Arrow { points } => path(points) || path(&arrow_head(*points, self.size)),
            Shape::Rect => path(&[[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]]),
            Shape::Image { .. } | Shape::Note { .. } => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(shape: Shape) -> Item {
        Item::path(1, shape, crate::board::CORAL.into(), 4.)
    }

    #[test]
    fn sweep_crosses_between_endpoints_and_respects_width() {
        let line = item(Shape::Stroke {
            points: vec![[0., 0.], [100., 0.]],
        });
        assert!(line.erased_by([41., -100000.], [41., 100000.], 1.));
        assert!(line.erased_by([10., 3.], [90., 3.], 1.));
        assert!(!line.erased_by([10., 3.01], [90., 3.01], 1.));
        assert!(!line.erased_by([90., 20.], [120., -10.], 1.));
    }

    #[test]
    fn stroke_follows_each_segment_not_its_bounding_box() {
        let stroke = item(Shape::Stroke {
            points: vec![[0., 0.], [0., 40.], [40., 40.]],
        });
        assert!(stroke.erased_by([20., 20.], [20., 60.], 1.));
        assert!(!stroke.erased_by([10., 10.], [30., 30.], 1.));
    }

    #[test]
    fn dot_and_tap_use_round_boundaries() {
        let dot = item(Shape::Stroke {
            points: vec![[0., 0.]],
        });
        assert!(dot.erased_by([3., 4.], [3., 4.], 3.));
        assert!(!dot.erased_by([3., 4.01], [3., 4.01], 3.));
        assert!(dot.erased_by([-10., 3.], [10., 3.], 1.));
    }

    #[test]
    fn arrow_includes_both_wings_outside_shaft_bounds() {
        let arrow = item(Shape::Arrow {
            points: [[0., 0.], [100., 0.]],
        });
        assert!(arrow.erased_by([30., -10.], [30., 10.], 1.));
        for y in [-9., 9.] {
            let p = [85., y];
            assert!(arrow.erased_by(p, p, 1.));
            assert!(!arrow.hit(p, 1.));
        }
        assert!(!arrow.erased_by([70., 9.], [70., 9.], 1.));
    }

    #[test]
    fn frame_only_erases_at_its_outline() {
        let mut frame = item(Shape::Rect);
        frame.bounds = [0., 0., 100., 100.];
        assert!(!frame.erased_by([10., 10.], [90., 90.], 1.));
        assert!(frame.erased_by([10., 3.], [90., 3.], 1.));
        assert!(frame.erased_by([-10., 50.], [110., 50.], 1.));
        assert!(!frame.erased_by([-3., -3.], [-3., -3.], 1.));
    }

    #[test]
    fn notes_and_images_are_protected() {
        let note = Shape::Note {
            text: "note".into(),
            min_height: None,
        };
        let image = Shape::Image {
            asset: String::new(),
            name: String::new(),
            source: None,
            pixels: None,
            turns: 0,
            mirror: false,
            crop: None,
        };
        for shape in [note, image] {
            let mut i = item(shape);
            i.bounds = [0., 0., 100., 100.];
            assert!(!i.erased_by([-10., 50.], [110., 50.], 1.));
        }
    }
}
