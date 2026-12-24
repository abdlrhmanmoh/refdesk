use super::{ARROW_WING, Item, Pt, Shape, arrow_head, dist, segment};

fn opposite_sides(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let side = |p: Pt| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    side(c) * side(d) < 0.
}

impl Item {
    /// Does a circular brush swept in board coordinates touch this item's ink?
    pub fn erased_by(&self, from: Pt, to: Pt, radius: f64) -> bool {
        // Stored arrow bounds cover only the shaft.
        let pad = match self.shape {
            _ if self.is_media() => return false,
            Shape::Note { .. } => return false,
            Shape::Arrow { .. } => self.size * ARROW_WING,
            _ => 0.,
        };
        let reach = radius + self.size / 2.;
        let left = from[0].min(to[0]) - reach;
        let top = from[1].min(to[1]) - reach;
        let right = from[0].max(to[0]) + reach;
        let bottom = from[1].max(to[1]) + reach;
        let [x, y, w, h] = self.outline();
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
            Shape::Stroke { points, .. } => match points.as_slice() {
                [p] => segment(*p, from, to) <= reach,
                pts => path(pts),
            },
            Shape::Arrow { points } => path(points) || path(&arrow_head(*points, self.size)),
            Shape::Rect => {
                let [a, b, c, d] = self.corners();
                path(&[a, b, c, d, a])
            }
            _ => false,
        }
    }

    /// What such a brush leaves of this item, or `None` if it does not touch it.
    /// Out of a line it takes the part it went over. Arrows and rectangles are
    /// one thing and go as a whole.
    pub fn rubbed(&self, from: Pt, to: Pt, radius: f64) -> Option<Vec<Item>> {
        if !self.erased_by(from, to, radius) {
            return None;
        }
        let Shape::Stroke { points, pressure } = &self.shape else {
            return Some(vec![]);
        };
        // The round end of what stays reaches this far, up to the brush.
        let reach = radius + self.size / 2.;
        let mut parts = parts(points, pressure, |p| segment(p, from, to), reach);
        // A closed line that is cut is one line from cut to cut.
        if parts.len() > 1
            && dist(points[0], points[points.len() - 1]) < self.size * 1e-3
            && parts[0].points.first() == points.first()
            && parts.last().and_then(|p| p.points.last()) == points.last()
        {
            let start = parts.remove(0);
            if let Some(end) = parts.last_mut() {
                end.points.extend(start.points.into_iter().skip(1));
                end.pressure.extend(start.pressure.into_iter().skip(1));
            }
        }
        // Crumbs that would only be dots.
        let long = |part: &Part| {
            let length: f64 = part.points.windows(2).map(|p| dist(p[0], p[1])).sum();
            length > self.size / 2.
        };
        let left = parts
            .into_iter()
            .filter(long)
            .map(|Part { points, pressure }| {
                let shape = Shape::Stroke { points, pressure };
                let mut item = Item {
                    shape,
                    ..self.clone()
                };
                item.rebound();
                item
            });
        Some(left.collect())
    }
}

#[derive(Default)]
struct Part {
    points: Vec<Pt>,
    pressure: Vec<f32>,
}

/// The parts of a line where `far` from the brush is more than `reach`. The brush
/// is convex, so that along each straight piece `far` falls and then rises.
fn parts(points: &[Pt], pressure: &[f32], far: impl Fn(Pt) -> f64, reach: f64) -> Vec<Part> {
    let mut out: Vec<Part> = vec![];
    let mut part = Part::default();
    for n in 0..points.len().saturating_sub(1) {
        let (a, b) = (points[n], points[n + 1]);
        let at = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        let width = |t: f64| {
            let (a, b) = (pressure.get(n)?, pressure.get(n + 1)?);
            Some(a + (b - a) * t as f32)
        };
        let add = |part: &mut Part, t: f64| {
            // Exactly the point that is there, which `at` misses by a hair.
            part.points.push(if t == 1. { b } else { at(t) });
            part.pressure.extend(width(t));
        };
        if part.points.is_empty() && far(a) > reach {
            add(&mut part, 0.);
        }
        // No nearer than its ends and its length allow: most pieces.
        if far(a) + far(b) - dist(a, b) > 2. * reach {
            add(&mut part, 1.);
            continue;
        }
        let (mut low, mut high) = (0., 1.);
        for _ in 0..50 {
            let third = (high - low) / 3.;
            match far(at(low + third)) < far(at(high - third)) {
                true => high -= third,
                false => low += third,
            }
        }
        let nearest = (low + high) / 2.;
        if far(at(nearest)) > reach && far(b) > reach {
            add(&mut part, 1.);
            continue;
        }
        // Where the line gets to the brush, from a point outside to one inside.
        let edge = |mut outside: f64, mut inside: f64| {
            for _ in 0..40 {
                let middle = (outside + inside) / 2.;
                match far(at(middle)) > reach {
                    true => outside = middle,
                    false => inside = middle,
                }
            }
            outside
        };
        if far(a) > reach {
            add(&mut part, edge(0., nearest));
        }
        out.push(std::mem::take(&mut part));
        if far(b) > reach {
            add(&mut part, edge(1., nearest));
            add(&mut part, 1.);
        }
    }
    out.push(part);
    out.retain(|part| part.points.len() > 1);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(shape: Shape) -> Item {
        Item::path(1, shape, crate::board::CORAL, 4.)
    }

    #[test]
    fn sweep_crosses_between_endpoints_and_respects_width() {
        let line = item(Shape::Stroke {
            points: vec![[0., 0.], [100., 0.]],
            pressure: vec![],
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
            pressure: vec![],
        });
        assert!(stroke.erased_by([20., 20.], [20., 60.], 1.));
        assert!(!stroke.erased_by([10., 10.], [30., 30.], 1.));
    }

    #[test]
    fn dot_and_tap_use_round_boundaries() {
        let dot = item(Shape::Stroke {
            points: vec![[0., 0.]],
            pressure: vec![],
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
        let image = Shape::Image(Default::default());
        for shape in [note, image] {
            let mut i = item(shape);
            i.bounds = [0., 0., 100., 100.];
            assert!(!i.erased_by([-10., 50.], [110., 50.], 1.));
        }
    }

    fn line(points: Vec<Pt>, pressure: Vec<f32>) -> Item {
        let mut item = item(Shape::Stroke { points, pressure });
        item.size = 2.;
        item.rebound();
        item
    }
    fn ends(items: &[Item]) -> Vec<[f64; 2]> {
        let x = |p: Option<&Pt>| (p.unwrap()[0] * 10.).round() / 10.;
        let of = |i: &Item| [x(i.points().first()), x(i.points().last())];
        items.iter().map(of).collect()
    }

    #[test]
    fn only_what_the_brush_went_over_is_taken_from_a_line() {
        let long = line(vec![[0., 0.], [100., 0.]], vec![1., 3.]);
        // 4 around x = 50, and half the line's width.
        let left = long.rubbed([50., -20.], [50., 20.], 4.).unwrap();
        assert_eq!(ends(&left), [[0., 45.], [55., 100.]]);
        let Shape::Stroke { pressure, .. } = &left[0].shape else {
            unreachable!()
        };
        assert!((pressure[1] - 1.9).abs() < 1e-3, "{pressure:?}");
        assert_eq!(left[1].bounds[0].round(), 55.);
        assert!(left.iter().all(|i| i.valid().is_ok() && i.size == 2.));
        assert_eq!(left[0].rubbed([50., -20.], [50., 20.], 4.), None, "done");

        assert_eq!(
            ends(&long.rubbed([0., 0.], [0., 0.], 4.).unwrap()),
            [[5., 100.]]
        );
        assert_eq!(long.rubbed([0., 0.], [100., 0.], 4.), Some(vec![]));
        assert_eq!(long.rubbed([50., 9.], [50., 20.], 4.), None);
        // Nothing but a dot would be left at the start.
        let left = long.rubbed([5.5, 0.], [5.5, 0.], 4.).unwrap();
        assert_eq!(ends(&left), [[10.5, 100.]]);
    }

    #[test]
    fn a_line_of_many_points_is_cut_between_and_across_them() {
        let points: Vec<Pt> = (0..=100).map(|n| [f64::from(n), 0.]).collect();
        let left = line(points, vec![]).rubbed([30.5, 0.], [70.5, 0.], 4.);
        assert_eq!(ends(&left.unwrap()), [[0., 25.5], [75.5, 100.]]);
        // Twice through the same line.
        let bent = line(vec![[0., 0.], [100., 0.], [100., 9.], [0., 9.]], vec![]);
        let left = bent.rubbed([50., -5.], [50., 15.], 4.).unwrap();
        assert_eq!(ends(&left), [[0., 45.], [55., 55.], [45., 0.]]);
    }

    #[test]
    fn a_circle_with_a_gap_is_one_line() {
        let circle = line(super::super::ellipse([-10., -10., 20., 20.]), vec![]);
        let left = circle.rubbed([-20., 0.], [-10., 0.], 1.).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].rubbed([10., 0.], [20., 0.], 1.).unwrap().len(), 2);
    }

    #[test]
    fn arrows_and_rectangles_go_as_a_whole() {
        let mut arrow = item(Shape::Arrow {
            points: [[0., 0.], [100., 0.]],
        });
        arrow.rebound();
        assert_eq!(arrow.rubbed([50., 0.], [50., 0.], 4.), Some(vec![]));
    }
}
