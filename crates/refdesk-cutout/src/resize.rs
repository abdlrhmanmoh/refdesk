//! Scaling with a triangle filter that widens when shrinking, so that nothing
//! aliases. Colour is weighted by alpha, as a canvas does it: what hides under
//! transparent pixels does not bleed into the result.

use image::RgbaImage;
use rayon::prelude::*;

/// The source pixels and weights behind one output pixel.
struct Tap {
    start: usize,
    weights: Vec<f32>,
}

fn taps(from: u32, to: u32) -> Vec<Tap> {
    let scale = from as f64 / to as f64;
    let support = scale.max(1.0);
    (0..to)
        .map(|i| {
            let center = (i as f64 + 0.5) * scale - 0.5;
            let first = (center - support).ceil().max(0.0) as usize;
            let last = (center + support).floor().min(from as f64 - 1.0) as usize;
            let weight = |j: usize| (1.0 - (j as f64 - center).abs() / support).max(0.0);
            let sum: f64 = (first..=last).map(weight).sum();
            Tap {
                start: first,
                weights: (first..=last).map(|j| (weight(j) / sum) as f32).collect(),
            }
        })
        .collect()
}

/// `image` must not be empty.
pub fn resize(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    if image.dimensions() == (width, height) {
        let mut same = image.clone();
        for p in same.pixels_mut().filter(|p| p[3] == 0) {
            p.0 = [0; 4];
        }
        return same;
    }
    let (columns, rows) = (taps(image.width(), width), taps(image.height(), height));
    let stride = image.width() as usize * 4;
    let source = image.as_raw();
    let mut out = RgbaImage::new(width, height);
    out.par_chunks_exact_mut(width as usize * 4)
        .zip(&rows)
        .for_each_init(
            // One source row, squeezed vertically, in premultiplied colour.
            || vec![0f32; stride],
            |line, (out, row)| {
                line.fill(0.0);
                for (k, weight) in row.weights.iter().enumerate() {
                    let from = &source[(row.start + k) * stride..][..stride];
                    for (sum, p) in line
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(from.chunks_exact(4))
                    {
                        let alpha = p[3] as f32 * weight;
                        let colour = alpha / 255.0;
                        sum[0] += p[0] as f32 * colour;
                        sum[1] += p[1] as f32 * colour;
                        sum[2] += p[2] as f32 * colour;
                        sum[3] += alpha;
                    }
                }
                for (out, column) in out.as_chunks_mut::<4>().0.iter_mut().zip(&columns) {
                    let mut sum = [0f32; 4];
                    let from = line[column.start * 4..].chunks_exact(4);
                    for (p, weight) in from.zip(&column.weights) {
                        for c in 0..4 {
                            sum[c] += p[c] * weight;
                        }
                    }
                    let alpha = sum[3];
                    if alpha < 0.5 {
                        out.fill(0);
                        continue;
                    }
                    for c in 0..3 {
                        out[c] = (sum[c] * 255.0 / alpha).round().min(255.0) as u8;
                    }
                    out[3] = alpha.round().min(255.0) as u8;
                }
            },
        );
    out
}
