//! Moving, turning and mirroring one item, as the web version does it.
use super::{Item, Pt, Shape, rotate};

/// Degrees in `[0, 360)`, with rounding noise around a full turn removed.
pub fn tidy_angle(degrees: f64) -> f64 {
    let d = degrees.rem_euclid(360.);
    if d < 1e-6 || (d - 360.).abs() < 1e-6 {
        0.
    } else {
        d
    }
}

impl Item {
    fn points_mut(&mut self) -> &mut [Pt] {
        match &mut self.shape {
            Shape::Stroke { points, .. } => points,
            Shape::Arrow { points } => points,
            _ => &mut [],
        }
    }

    pub fn move_by(&mut self, dx: f64, dy: f64) {
        let [x, y, ..] = self.bounds;
        self.transform(x + dx, y + dy, 1.);
    }

    /// Scale by `k`, keeping `origin` fixed.
    pub fn scale_about(&mut self, [ox, oy]: Pt, k: f64) {
        let [cx, cy] = self.center();
        let [.., w, h] = self.bounds;
        self.transform(
            ox + (cx - ox) * k - w * k / 2.,
            oy + (cy - oy) * k - h * k / 2.,
            k,
        );
    }

    /// Turn clockwise about `origin`. Strokes and arrows move their points,
    /// everything else moves its centre and keeps the angle in `rot`.
    pub fn rotate_about(&mut self, origin: Pt, degrees: f64) {
        if self.is_path() {
            for p in self.points_mut() {
                *p = rotate(*p, origin, degrees);
            }
            self.rebound();
            return;
        }
        let c = self.center();
        let n = rotate(c, origin, degrees);
        self.move_by(n[0] - c[0], n[1] - c[1]);
        self.rot = tidy_angle(self.rot + degrees);
    }

    /// A quarter turn clockwise in place. Pictures change `turns`, which keeps
    /// a plain board in version 1.
    pub fn quarter_turn(&mut self) {
        let [x, y, w, h] = self.bounds;
        let Shape::Image(p) = &mut self.shape else {
            return self.rotate_about(self.center(), 90.);
        };
        // Turns are applied before the mirror, which reverses their direction.
        p.turns = (p.turns % 4 + if p.mirror { 3 } else { 1 }) % 4;
        self.bounds = [x + (w - h) / 2., y + (h - w) / 2., h, w];
    }

    /// Mirror left to right, or top to bottom. In place, or across `about` so
    /// that several items mirror as one.
    pub fn flip(&mut self, vertical: bool, about: Option<Pt>) {
        let axis = usize::from(vertical);
        let c = self.center();
        let mut n = c;
        if let Some(about) = about {
            n[axis] = 2. * about[axis] - c[axis];
        }
        self.move_by(n[0] - c[0], n[1] - c[1]);
        if self.is_path() {
            for p in self.points_mut() {
                p[axis] = 2. * n[axis] - p[axis];
            }
            self.rebound();
        }
        if let Some(p) = self.picture_mut() {
            p.mirror = !p.mirror;
            if vertical {
                p.turns = (p.turns % 4 + 2) % 4;
            }
        }
        if self.rot != 0. {
            self.rot = tidy_angle(-self.rot);
        }
    }
}
