//! Lining a moving selection up with the items around it, one axis at a time.
use super::{Item, Pt, Rect};
use std::collections::HashSet;

pub struct Snap {
    /// Add to the moved rectangle.
    pub shift: Pt,
    /// Lines in board coordinates to draw while dragging.
    pub guides: Vec<[Pt; 2]>,
}

/// `rect` is where the selection would land, `screen` the visible board region
/// and `zoom` screen units per board unit. Items off screen do not attract.
pub fn align(items: &[Item], moving: &HashSet<u64>, rect: Rect, screen: Rect, zoom: f64) -> Snap {
    let radius = 5. / zoom;
    let mut shift = [0.; 2];
    let mut guides: [Option<[Pt; 2]>; 2] = [None; 2];
    let mut best = [(radius, f64::INFINITY); 2];
    for item in items {
        if item.hidden || moving.contains(&item.id) {
            continue;
        }
        let t = item.outline();
        if t[0] > screen[0] + screen[2]
            || t[1] > screen[1] + screen[3]
            || t[0] + t[2] < screen[0]
            || t[1] + t[3] < screen[1]
        {
            continue;
        }
        for x in 0..2 {
            let c = 1 - x;
            let (a, b) = (rect[x], rect[x] + rect[x + 2]);
            let (l, r) = (t[x], t[x] + t[x + 2]);
            // Among equally close edges the nearer neighbour wins.
            let gap = (t[c] - rect[c] - rect[c + 2])
                .max(rect[c] - t[c] - t[c + 2])
                .max(0.);
            for (from, to) in [(a, l), (b, r), (a, r), (b, l), ((a + b) / 2., (l + r) / 2.)] {
                let d = (to - from).abs();
                // A line off screen would be a snap to nothing the person sees.
                if d > best[x].0
                    || (d == best[x].0 && gap >= best[x].1)
                    || to < screen[x]
                    || to > screen[x] + screen[x + 2]
                {
                    continue;
                }
                best[x] = (d, gap);
                shift[x] = to - from;
                let mut start = [t[0], t[1]];
                let mut end = [t[0] + t[2], t[1] + t[3]];
                (start[x], end[x]) = (to, to);
                guides[x] = Some([start, end]);
            }
        }
    }
    // Each guide reaches over the selection after both corrections.
    for (x, guide) in guides.iter_mut().enumerate() {
        if let Some([start, end]) = guide {
            let c = 1 - x;
            let p = rect[c] + shift[c];
            start[c] = start[c].min(p);
            end[c] = end[c].max(p + rect[c + 2]);
        }
    }
    Snap {
        shift,
        guides: guides.into_iter().flatten().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Shape;

    #[test]
    fn five_screen_pixels_and_only_lines_on_screen() {
        let items = [Item::new(
            1,
            Shape::Rect,
            [100., 0., 80., 60.],
            "#ffffff",
            1.,
        )];
        let x = |at: f64, screen_width: f64, zoom: f64| {
            let screen = [0., -500., screen_width, 1000.];
            let rect = [at, 200., 20., 20.];
            align(&items, &HashSet::new(), rect, screen, zoom).shift[0]
        };
        // The left edge against the target's: 5 pixels, then 6.
        assert_eq!(x(95., 1000., 1.), 5.);
        assert_eq!(x(94., 1000., 1.), 0.);
        assert_eq!(x(97.5, 1000., 2.), 2.5);
        // The target's right edge at 180 is off a screen 150 wide.
        assert_eq!(x(178., 1000., 1.), 2.);
        assert_eq!(x(178., 150., 1.), 0.);
    }
}
