//! Align a moving selection to visible items, independently on each axis.
use crate::board::{Board, Pt, Rect};

/// Vertical and horizontal line segments in board coordinates.
pub(super) type Guides = [Option<[Pt; 2]>; 2];

pub(super) fn align(board: &Board, moving: &[usize], rect: Rect) -> (Pt, Guides) {
    let view = board.doc.view;
    let screen = view.region(board.screen);
    let radius = 5. / view.zoom;
    let mut shift = [0.; 2];
    let mut guides = [None; 2];
    let mut best = [(radius, f64::INFINITY); 2];
    for (n, item) in board.doc.items.iter().enumerate() {
        let target = item.bounds;
        // Board::chosen returns indices in stacking order.
        if target[0] > screen[0] + screen[2]
            || target[1] > screen[1] + screen[3]
            || target[0] + target[2] < screen[0]
            || target[1] + target[3] < screen[1]
            || moving.binary_search(&n).is_ok()
        {
            continue;
        }
        for axis in 0..2 {
            let cross = 1 - axis;
            let (a, b) = (rect[axis], rect[axis] + rect[axis + 2]);
            let (l, r) = (target[axis], target[axis] + target[axis + 2]);
            // Edges meet edges; centers meet centers. Prefer the nearer item on ties.
            let gap = (target[cross] - rect[cross] - rect[cross + 2])
                .max(rect[cross] - target[cross] - target[cross + 2])
                .max(0.);
            for (from, to) in [(a, l), (b, r), (a, r), (b, l), ((a + b) / 2., (l + r) / 2.)] {
                let delta = to - from;
                let score = (delta.abs(), gap);
                if score >= best[axis] || to < screen[axis] || to > screen[axis] + screen[axis + 2]
                {
                    continue;
                }
                best[axis] = score;
                shift[axis] = delta;
                let mut start = [target[0], target[1]];
                let mut end = [target[0] + target[2], target[1] + target[3]];
                start[axis] = to;
                end[axis] = to;
                guides[axis] = Some([start, end]);
            }
        }
    }
    // Extend each guide over the selection after applying both corrections.
    for (axis, guide) in guides.iter_mut().enumerate() {
        if let Some([start, end]) = guide {
            let cross = 1 - axis;
            let pos = rect[cross] + shift[cross];
            start[cross] = start[cross].min(pos);
            end[cross] = end[cross].max(pos + rect[cross + 2]);
        }
    }
    (shift, guides)
}
