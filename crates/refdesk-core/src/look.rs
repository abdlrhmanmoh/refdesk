//! What the window's renderer and the one for exports have to do alike: how a
//! drawn line bends, and how colors are read and mixed.

use crate::Pt;

/// The thinnest that a line is drawn, in pixels, however far away it is.
pub const THINNEST: f64 = 1.;

/// `#rrggbb`; black if it is anything else.
pub fn rgb(color: &str) -> [u8; 3] {
    let v = color
        .get(1..)
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .unwrap_or_default();
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

/// Whether what is written on this color has to be dark.
pub fn is_light(color: &str) -> bool {
    let [r, g, b] = rgb(color).map(u32::from);
    r * 3 + g * 6 + b > 1377
}

/// Straight RGBA to premultiplied, in place.
pub fn premultiply(pixels: &mut [u8]) {
    for p in pixels.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a != 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
}

/// Round gentle bends as `strokePath` in the web painter does; real corners
/// stay sharp. The curves are split finely enough to look smooth at any zoom.
pub fn flatten(points: &[Pt], out: &mut Vec<Pt>) {
    out.clear();
    let Some((&first, rest)) = points.split_first() else {
        return;
    };
    out.push(first);
    for w in points.windows(3) {
        let [a, b, c] = [w[0], w[1], w[2]];
        let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
        let bend = (u[0] * v[1] - u[1] * v[0])
            .atan2(u[0] * v[0] + u[1] * v[1])
            .abs();
        let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
        let k = lu.min(lv) / 2.;
        // A curve that stays within a tenth of a unit of the corner is the corner.
        if bend > 0.6 || k * bend / 4. < 0.1 {
            out.push(b);
            continue;
        }
        let s = [b[0] - u[0] / lu * k, b[1] - u[1] / lu * k];
        let e = [b[0] + v[0] / lv * k, b[1] + v[1] / lv * k];
        let steps = (bend / 0.08).ceil().max(2.) as usize;
        out.push(s);
        for n in 1..=steps {
            let t = n as f64 / steps as f64;
            let q = |i: usize| (1. - t) * (1. - t) * s[i] + 2. * t * (1. - t) * b[i] + t * t * e[i];
            out.push([q(0), q(1)]);
        }
    }
    if let Some(&last) = rest.last() {
        out.push(last);
    }
}
