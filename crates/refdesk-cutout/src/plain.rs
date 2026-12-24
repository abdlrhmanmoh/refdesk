//! A plain background: found from the border and removed from there inwards.

use crate::refine::byte;
use crate::{Cancel, Result};
use image::RgbaImage;
use rayon::prelude::*;

/// The colour of the border when nearly all of it is one colour.
pub fn color(image: &RgbaImage) -> Option<[u8; 3]> {
    let (w, h) = image.dimensions();
    let step = (((w as f64 + h as f64) / 700.0).round() as usize).max(1);
    let mut seen = Vec::new();
    let mut put = |x: u32, y: u32| {
        let p = image.get_pixel(x, y).0;
        if p[3] > 200 {
            seen.push([p[0], p[1], p[2]]);
        }
    };
    for x in (0..w).step_by(step) {
        put(x, 0);
        put(x, h - 1);
        put(x, (h - 1).min(2));
    }
    for y in (0..h).step_by(step) {
        put(0, y);
        put(w - 1, y);
        put((w - 1).min(2), y);
    }
    if seen.len() < 20 {
        return None;
    }
    let mut channel = Vec::with_capacity(seen.len());
    let mut middle = [0u8; 3];
    for (c, middle) in middle.iter_mut().enumerate() {
        channel.clear();
        channel.extend(seen.iter().map(|p| p[c]));
        channel.sort_unstable();
        *middle = channel[seen.len() / 2];
    }
    let far = seen.iter().filter(|p| distance(&p[..], middle) > 20.0);
    ((far.count() as f64 / seen.len() as f64) < 0.06).then_some(middle)
}

fn distance(p: &[u8], from: [u8; 3]) -> f32 {
    let d = |c: usize| (p[c] as i32 - from[c] as i32).pow(2);
    ((d(0) + d(1) + d(2)) as f64).sqrt() as f32
}

// What is known about each pixel.
const FAR: u8 = 0;
const NEAR: u8 = 1;
const REMOVED: u8 = 2;
const EDGE: u8 = 3;

/// The picture without the colour `background`. Soft pixels at the edge keep
/// only their own colour.
pub fn remove(source: &RgbaImage, background: [u8; 3], cancel: &Cancel) -> Result<RgbaImage> {
    let (w, h) = (source.width() as usize, source.height() as usize);
    let n = w * h;
    let pixels = source.as_raw();
    // How far a pixel is from the background colour.
    let off = |n: usize| {
        let p = &pixels[n * 4..n * 4 + 4];
        if p[3] < 8 {
            0.0
        } else {
            distance(p, background)
        }
    };
    let mut state = vec![FAR; n];
    state.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, s) in row.iter_mut().enumerate() {
            if off(y * w + x) < 26.0 {
                *s = NEAR;
            }
        }
    });
    cancel.check()?;
    flood(&mut state, w, h);
    cancel.check()?;

    let neighbours = |m: usize| {
        let x = m % w;
        [
            (x > 0).then(|| m - 1),
            (x + 1 < w).then(|| m + 1),
            (m >= w).then(|| m - w),
            (m + w < n).then(|| m + w),
        ]
        .into_iter()
        .flatten()
    };
    let mut ring: Vec<usize> = (0..h)
        .into_par_iter()
        .flat_map_iter(|y| {
            let state = &state;
            (y * w..(y + 1) * w)
                .filter(move |&m| state[m] != REMOVED && neighbours(m).any(|k| state[k] == REMOVED))
        })
        .collect();
    for &m in &ring {
        state[m] = EDGE;
    }

    let mut out = source.clone();
    out.par_chunks_exact_mut(w * 4)
        .zip(state.par_chunks(w))
        .for_each(|(row, state)| {
            for (p, &s) in row.as_chunks_mut::<4>().0.iter_mut().zip(state) {
                if s == REMOVED || p[3] == 0 {
                    p.fill(0);
                }
            }
        });

    // The three pixels next to what was removed may be mixed with it.
    let mut next = Vec::new();
    for _ in 0..3 {
        cancel.check()?;
        for &m in &ring {
            let x = m % w;
            let own = off(m) as f64;
            // The strongest pixel nearby shows how much of this one is subject.
            let (mut top, mut deep) = (own, None);
            for s in -3isize..=3 {
                if x.checked_add_signed(s).is_none_or(|x| x >= w) {
                    continue;
                }
                for t in -3isize..=3 {
                    let k = m as isize + s + t * w as isize;
                    if k >= 0 && (k as usize) < n && off(k as usize) as f64 > top {
                        top = off(k as usize) as f64;
                        deep = Some(k as usize);
                    }
                }
            }
            let t = ((own - 8.0) / (top - 8.0).max(20.0)).clamp(0.0, 1.0);
            if t >= 0.97 {
                continue;
            }
            let alpha = byte(t * 255.0);
            let p = &mut out.as_mut()[m * 4..m * 4 + 4];
            p[3] = byte(alpha as f64 * pixels[m * 4 + 3] as f64 / 255.0);
            for c in 0..3 {
                p[c] = if t > 0.06 {
                    byte((pixels[m * 4 + c] as f64 - background[c] as f64 * (1.0 - t)) / t)
                } else {
                    pixels[deep.unwrap_or(m) * 4 + c]
                };
            }
            if p[3] == 0 {
                p.fill(0);
            }
            for k in neighbours(m) {
                if state[k] < REMOVED {
                    state[k] = EDGE;
                    next.push(k);
                }
            }
        }
        std::mem::swap(&mut ring, &mut next);
        next.clear();
    }
    Ok(out)
}

/// Marks every `NEAR` pixel that is joined to the border as `REMOVED`, a row
/// stretch at a time.
fn flood(state: &mut [u8], w: usize, h: usize) {
    let mut seeds: Vec<usize> = (0..w)
        .flat_map(|x| [x, w * h - 1 - x])
        .chain((0..h).flat_map(|y| [y * w, y * w + w - 1]))
        .filter(|&m| state[m] == NEAR)
        .collect();
    while let Some(seed) = seeds.pop() {
        if state[seed] != NEAR {
            continue;
        }
        let row = seed / w * w;
        let (mut left, mut right) = (seed, seed + 1);
        while left > row && state[left - 1] == NEAR {
            left -= 1;
        }
        while right < row + w && state[right] == NEAR {
            right += 1;
        }
        state[left..right].fill(REMOVED);
        let above = (row > 0).then(|| left - w);
        let below = (row + w < w * h).then(|| left + w);
        for start in above.into_iter().chain(below) {
            let mut inside = false;
            for m in start..start + (right - left) {
                let near = state[m] == NEAR;
                if near && !inside {
                    seeds.push(m);
                }
                inside = near;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cancel, Method, cut};

    /// The same picture as `tests/reference/make.mjs`, whose output is what the
    /// web version gives for it: a disc with a soft edge and a hole, thin
    /// strands, and a slightly uneven background.
    #[test]
    fn same_as_the_web_version() {
        let source = RgbaImage::from_fn(97, 83, |x, y| {
            let (x, y) = (x as i64, y as i64);
            let ground = [240 - (x * 7 + y * 13) % 5, 238, 235 - x % 3];
            let square = (x - 48) * (x - 48) + (y - 41) * (y - 41);
            // Cover out of 256: a disc with a hole, with strands going up.
            let mut cover = ((625 - square) * 4 + 128).clamp(0, 256);
            cover = cover.min(((square - 64) * 12 + 128).clamp(0, 256));
            if y > 6 && y < 41 && (x + y / 3) % 9 == 0 && x > 30 && x < 66 {
                cover = cover.max(150);
            }
            let ink = [190, 50 + y, 30];
            let c = |n: usize| ((ink[n] * cover + ground[n] * (256 - cover)) / 256) as u8;
            image::Rgba([c(0), c(1), c(2), 255])
        });
        assert!(color(&source).is_some());
        let got = cut(&source, &Cancel::new()).unwrap();
        assert_eq!(got.method, Method::Plain);
        let want = image::load_from_memory(include_bytes!("../tests/fixtures/plain-js.png"))
            .unwrap()
            .to_rgba8();
        let differs = got
            .image
            .pixels()
            .zip(want.pixels())
            .filter(|(a, b)| a.0.iter().zip(b.0).any(|(&a, b)| a.abs_diff(b) > 1))
            .count();
        assert_eq!(differs, 0, "pixels that differ from the web version");
        let soft = want.pixels().filter(|p| p[3] > 0 && p[3] < 255).count();
        assert!(soft > 100, "the case has soft pixels: {soft}");
    }
}
