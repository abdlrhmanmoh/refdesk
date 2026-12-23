//! Points of drawn lines.
use super::{Pt, Rect, segment};

/// Ellipses are stored as closed strokes, so every version of Refdesk can show them.
pub fn ellipse([x, y, w, h]: Rect) -> Vec<Pt> {
    const STEPS: u32 = 72;
    (0..=STEPS)
        .map(|k| {
            let a = f64::from(k) / f64::from(STEPS) * 2. * std::f64::consts::PI;
            [x + w / 2. + a.cos() * w / 2., y + h / 2. + a.sin() * h / 2.]
        })
        .collect()
}

/// Drops points that move the line less than `tolerance` (Douglas-Peucker).
/// `pressure` is empty or has one value per point, and stays matched.
pub fn simplify(points: &[Pt], pressure: &[f32], tolerance: f64) -> (Vec<Pt>, Vec<f32>) {
    let n = points.len();
    if n < 3 {
        return (points.to_vec(), pressure.to_vec());
    }
    let mut keep = vec![false; n];
    (keep[0], keep[n - 1]) = (true, true);
    let mut spans = vec![(0, n - 1)];
    while let Some((a, b)) = spans.pop() {
        let mut far = (0., 0);
        for k in a + 1..b {
            let d = segment(points[k], points[a], points[b]);
            if d > far.0 {
                far = (d, k);
            }
        }
        if far.0 > tolerance {
            keep[far.1] = true;
            spans.push((a, far.1));
            spans.push((far.1, b));
        }
    }
    let kept = |k: &usize| keep[*k];
    (
        (0..n).filter(kept).map(|k| points[k]).collect(),
        (0..pressure.len().min(n))
            .filter(kept)
            .map(|k| pressure[k])
            .collect(),
    )
}
