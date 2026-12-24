//! Fits the network's rough mask to the edges of the picture (a guided filter)
//! and takes the old background out of half see-through pixels.
//!
//! The filter runs on a small copy of the picture. At full size every value is
//! read from the small maps as it is needed, so no full-size buffer of numbers
//! is made.

use crate::{Cancel, Result};
use image::RgbaImage;
use rayon::prelude::*;

/// A rectangle of numbers, row by row.
pub struct Plane {
    pub data: Vec<f32>,
    pub width: usize,
    pub height: usize,
}

/// Reads a grid at the places of another one laid over it, between four cells.
struct Grid {
    columns: Vec<(u32, u32, f64)>,
    rows: Vec<(u32, u32, f64)>,
}

impl Grid {
    fn new(from: (usize, usize), to: (usize, usize)) -> Self {
        let axis = |from: usize, to: usize| {
            let k = from as f64 / to as f64;
            (0..to)
                .map(|x| {
                    let u = ((x as f64 + 0.5) * k - 0.5).clamp(0.0, from as f64 - 1.0);
                    let a = u as usize;
                    (a as u32, (a + 1).min(from - 1) as u32, u - a as f64)
                })
                .collect()
        };
        Self {
            columns: axis(from.0, to.0),
            rows: axis(from.1, to.1),
        }
    }

    #[inline]
    fn mix(&self, x: usize, y: usize, cell: impl Fn(usize, usize) -> f64) -> f64 {
        let (a, r, p) = self.columns[x];
        let (b, s, q) = self.rows[y];
        let (a, r, b, s) = (a as usize, r as usize, b as usize, s as usize);
        (cell(a, b) * (1.0 - p) + cell(r, b) * p) * (1.0 - q)
            + (cell(a, s) * (1.0 - p) + cell(r, s) * p) * q
    }

    #[inline]
    fn read(&self, plane: &Plane, x: usize, y: usize) -> f64 {
        self.mix(x, y, |a, b| plane.data[b * plane.width + a] as f64)
    }
}

/// The mean of a square around every cell, in one pass each way.
fn blur(source: &Plane, r: usize) -> Plane {
    let (w, h) = (source.width, source.height);
    let mut mid = vec![0f32; w * h];
    for (from, to) in source.data.chunks_exact(w).zip(mid.chunks_exact_mut(w)) {
        let (mut sum, mut n) = (0f64, 0usize);
        for &v in &from[..=r.min(w - 1)] {
            sum += v as f64;
            n += 1;
        }
        for x in 0..w {
            to[x] = (sum / n as f64) as f32;
            if x + r + 1 < w {
                sum += from[x + r + 1] as f64;
                n += 1;
            }
            if x >= r {
                sum -= from[x - r] as f64;
                n -= 1;
            }
        }
    }
    let mut out = vec![0f32; w * h];
    let mut sums = vec![0f64; w];
    let row = |y: usize| &mid[y * w..][..w];
    let mut n = 0usize;
    for y in 0..=r.min(h - 1) {
        n += 1;
        sums.iter_mut()
            .zip(row(y))
            .for_each(|(s, &v)| *s += v as f64);
    }
    for (y, to) in out.chunks_exact_mut(w).enumerate() {
        to.iter_mut()
            .zip(&sums)
            .for_each(|(o, &s)| *o = (s / n as f64) as f32);
        if y + r + 1 < h {
            n += 1;
            sums.iter_mut()
                .zip(row(y + r + 1))
                .for_each(|(s, &v)| *s += v as f64);
        }
        if y >= r {
            n -= 1;
            sums.iter_mut()
                .zip(row(y - r))
                .for_each(|(s, &v)| *s -= v as f64);
        }
    }
    Plane {
        data: out,
        width: w,
        height: h,
    }
}

fn grey(p: &[u8]) -> f64 {
    (p[0] as f64 * 0.299 + p[1] as f64 * 0.587 + p[2] as f64 * 0.114) / 255.0
}

/// A canvas stores bytes by rounding halves to even; so does this, to give the
/// same numbers as the web version.
pub fn byte(v: f64) -> u8 {
    v.round_ties_even().clamp(0.0, 255.0) as u8
}

/// The picture with the alpha the rough mask stands for. `guide` is the picture
/// scaled down, at most about 1000 pixels a side.
pub fn refine(
    source: &RgbaImage,
    rough: &Plane,
    guide: &RgbaImage,
    cancel: &Cancel,
) -> Result<RgbaImage> {
    let (width, height) = (source.width() as usize, source.height() as usize);
    let (gw, gh) = (guide.width() as usize, guide.height() as usize);
    let cells = gw * gh;
    let small = |data: Vec<f32>| Plane {
        data,
        width: gw,
        height: gh,
    };
    let r = ((gw.max(gh) as f64 / 110.0).round() as usize).max(3);
    let eps = 4e-4;
    let guide = guide.as_raw();

    let into_guide = Grid::new((rough.width, rough.height), (gw, gh));
    let (mut i, mut p) = (vec![0f32; cells], vec![0f32; cells]);
    for n in 0..cells {
        i[n] = grey(&guide[n * 4..]) as f32;
        p[n] = into_guide.read(rough, n % gw, n / gw) as f32;
    }
    let ii = i.iter().map(|&v| (v as f64 * v as f64) as f32).collect();
    let ip = i
        .iter()
        .zip(&p)
        .map(|(&i, &p)| (i as f64 * p as f64) as f32)
        .collect();
    let means: Vec<Plane> = [small(i), small(p), small(ii), small(ip)]
        .par_iter()
        .map(|v| blur(v, r))
        .collect();
    let [mi, mp, mii, mip]: [Plane; 4] = means.try_into().ok().expect("four in, four out");
    let (mut a, mut b) = (vec![0f32; cells], vec![0f32; cells]);
    for n in 0..cells {
        let (mi, mp) = (mi.data[n] as f64, mp.data[n] as f64);
        a[n] = ((mip.data[n] as f64 - mi * mp) / (mii.data[n] as f64 - mi * mi + eps)) as f32;
        b[n] = (mp - a[n] as f64 * mi) as f32;
    }
    let (a, b) = rayon::join(|| blur(&small(a), r), || blur(&small(b), r));
    cancel.check()?;

    let out_of_guide = Grid::new((gw, gh), (width, height));
    let pixels = source.as_raw();
    let alpha_at = |x: usize, y: usize| -> u8 {
        let near = out_of_guide.read(&mp, x, y);
        let q = if near < 0.015 {
            0.0
        } else if near > 0.985 {
            1.0
        } else {
            out_of_guide.read(&a, x, y) * grey(&pixels[(y * width + x) * 4..])
                + out_of_guide.read(&b, x, y)
        };
        let q = ((q - 0.12) / 0.76).clamp(0.0, 1.0);
        byte(q * q * (3.0 - 2.0 * q) * 255.0)
    };

    // Colours of the subject spread outwards, to replace the background showing
    // through hair and soft edges.
    let from_full = Grid::new((width, height), (gw, gh));
    let mut known = vec![0f32; cells];
    let [mut red, mut green, mut blue] = [(); 3].map(|()| vec![0f32; cells]);
    (&mut known, &mut red, &mut green, &mut blue)
        .into_par_iter()
        .enumerate()
        .for_each(|(n, (known, red, green, blue))| {
            let alpha = from_full.mix(n % gw, n / gw, |x, y| alpha_at(x, y) as f64);
            let k = (alpha / 255.0 - 0.85).max(0.0) / 0.15;
            *known = k as f32;
            for (c, colour) in [red, green, blue].into_iter().enumerate() {
                *colour = (guide[n * 4 + c] as f64 * k) as f32;
            }
        });
    let known = blur(&small(known), r);
    let colours: Vec<Plane> = [red, green, blue]
        .into_par_iter()
        .map(|v| {
            let mut q = blur(&small(v), r);
            for (v, &k) in q.data.iter_mut().zip(&known.data) {
                *v = if k as f64 > 0.01 {
                    (*v as f64 / k as f64) as f32
                } else {
                    -1.0
                };
            }
            q
        })
        .collect();
    cancel.check()?;

    let mut out = source.clone();
    out.par_chunks_exact_mut(width * 4)
        .enumerate()
        .for_each(|(y, row)| {
            if cancel.is_cancelled() {
                return;
            }
            for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let alpha = alpha_at(x, y);
                if alpha > 4 && alpha < 250 && out_of_guide.read(&known, x, y) > 0.06 {
                    let t = (1.0 - alpha as f64 / 255.0) * 0.9;
                    for c in 0..3 {
                        let v = out_of_guide.read(&colours[c], x, y);
                        if v >= 0.0 {
                            p[c] = byte(p[c] as f64 + (v - p[c] as f64) * t);
                        }
                    }
                }
                p[3] = byte(alpha as f64 * p[3] as f64 / 255.0);
                if p[3] == 0 {
                    p.fill(0);
                }
            }
        });
    cancel.check()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same inputs as `tests/reference/make.mjs`, whose output is what the
    /// web version's `refine` gives for them.
    #[test]
    fn same_as_the_web_version() {
        let (w, h, gw, gh) = (120u32, 80u32, 60u32, 40u32);
        let inside = |x: i64, y: i64| (x - 60) * (x - 60) + (y - 40) * (y - 40) < 900;
        let source = RgbaImage::from_fn(w, h, |x, y| {
            let noise = (x * 7 + y * 13) % 11;
            let c = if inside(x as i64, y as i64) {
                [180 + noise, 90, 40]
            } else {
                [30, 60 + noise, 110]
            };
            image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, 255])
        });
        let guide = RgbaImage::from_fn(gw, gh, |x, y| *source.get_pixel(x * 2, y * 2));
        let rough = Plane {
            data: (0..32 * 32)
                .map(|n| {
                    let (x, y) = (n % 32, n / 32);
                    let d = (x * 4 - 64i64).pow(2) * 10 / 16 + (y * 4 - 64i64).pow(2) * 10 / 25;
                    (((1000 - d) as f64 / 500.0).clamp(0.0, 1.0)) as f32
                })
                .collect(),
            width: 32,
            height: 32,
        };
        let got = refine(&source, &rough, &guide, &Cancel::new()).unwrap();
        let want = image::load_from_memory(include_bytes!("../tests/fixtures/refine-js.png"))
            .unwrap()
            .to_rgba8();
        assert_eq!(got.dimensions(), want.dimensions());
        let worst = got
            .as_raw()
            .iter()
            .zip(want.as_raw())
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap();
        assert!(worst <= 1, "differs by {worst}");
        let soft = want.pixels().filter(|p| p[3] > 0 && p[3] < 255).count();
        assert!(soft > 50, "the case has an edge to fit: {soft}");
    }
}
