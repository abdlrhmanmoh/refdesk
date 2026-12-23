//! Touching up a cut with a brush: erase what should have gone, keep what
//! should have stayed.
//!
//! The picture is changed in place, only where the brush is. Undo keeps the
//! tiles a stroke touched, and a stroke is always worked out from those, so the
//! segments of one stroke do not build up where they overlap.

use crate::{Rect, padded, scan};
use anyhow::{Result, ensure};
use image::RgbaImage;
use rayon::prelude::*;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

const TILE: usize = 64;
/// How much the undo steps may hold. The newest one is kept whatever its size.
const UNDO_BYTES: usize = 192 << 20;

/// One stroke: what was there before, tile by tile.
struct Step {
    tiles: HashMap<usize, Vec<u8>>,
    rect: Rect,
}

impl Step {
    fn bytes(&self) -> usize {
        self.tiles.values().map(Vec::len).sum()
    }
}

pub struct Mask {
    original: Arc<RgbaImage>,
    picture: RgbaImage,
    /// How fully the stroke being drawn has reached each pixel.
    cover: Vec<u8>,
    /// Whether the stroke being drawn keeps; `None` between strokes.
    drawing: Option<bool>,
    steps: VecDeque<Step>,
    /// Bytes in the finished steps.
    held: usize,
    budget: usize,
    /// Whether steps that changed the picture have been forgotten.
    forgot: bool,
}

impl Mask {
    /// `cut` is what the automatic cut made of `original`; both are the same
    /// size.
    pub fn new(original: Arc<RgbaImage>, cut: RgbaImage) -> Result<Self> {
        ensure!(
            original.dimensions() == cut.dimensions() && !cut.is_empty(),
            "The original picture does not match this one"
        );
        Ok(Self {
            cover: vec![0; cut.width() as usize * cut.height() as usize],
            original,
            picture: cut,
            drawing: None,
            steps: VecDeque::new(),
            held: 0,
            budget: UNDO_BYTES,
            forgot: false,
        })
    }

    /// The picture as it is now.
    pub fn picture(&self) -> &RgbaImage {
        &self.picture
    }

    /// Removes along a line. Places and `radius` are in picture pixels. Returns
    /// what changed, if the line touches the picture.
    pub fn erase(&mut self, from: (f32, f32), to: (f32, f32), radius: f32) -> Option<Rect> {
        self.paint(from, to, radius, false)
    }

    /// Brings the original back along a line.
    pub fn keep(&mut self, from: (f32, f32), to: (f32, f32), radius: f32) -> Option<Rect> {
        self.paint(from, to, radius, true)
    }

    /// The pointer was lifted: what follows is a new undo step.
    pub fn end_stroke(&mut self) {
        if self.drawing.take().is_none() {
            return;
        }
        let width = self.picture.width() as usize;
        let Some(step) = self.steps.back() else {
            return;
        };
        for &tile in step.tiles.keys() {
            let (x, y) = tile_origin(tile, width);
            for row in self.cover.chunks_exact_mut(width).skip(y).take(TILE) {
                row[x..(x + TILE).min(width)].fill(0);
            }
        }
        self.held += step.bytes();
        while self.held > self.budget && self.steps.len() > 1 {
            if let Some(old) = self.steps.pop_front() {
                self.held -= old.bytes();
                self.forgot = true;
            }
        }
    }

    /// Takes back the stroke being drawn, as when a second finger lands.
    pub fn cancel_stroke(&mut self) -> Option<Rect> {
        self.drawing?;
        self.undo()
    }

    /// Takes back the last stroke and returns what changed.
    pub fn undo(&mut self) -> Option<Rect> {
        self.end_stroke();
        let step = self.steps.pop_back()?;
        self.held -= step.bytes();
        let width = self.picture.width() as usize;
        let pixels: &mut [u8] = &mut self.picture;
        for (&tile, saved) in &step.tiles {
            let (x, y) = tile_origin(tile, width);
            let len = TILE.min(width - x) * 4;
            for (k, row) in saved.chunks_exact(len).enumerate() {
                pixels[((y + k) * width + x) * 4..][..len].copy_from_slice(row);
            }
        }
        Some(step.rect)
    }

    pub fn can_undo(&self) -> bool {
        !self.steps.is_empty()
    }

    /// Whether there is anything to save.
    pub fn changed(&self) -> bool {
        self.forgot || !self.steps.is_empty()
    }

    /// What the item should show now, with a little room, or `None` when
    /// nothing is left of the picture.
    pub fn bounds(&self) -> Option<Rect> {
        let (width, height) = self.picture.dimensions();
        let pad = (6.0 * (width.max(height) as f64 / 900.0).max(1.0)).round() as u32;
        scan(&self.picture, 20)
            .area
            .map(|r| padded(r, pad, width, height))
    }

    pub fn finish(self) -> RgbaImage {
        self.picture
    }

    fn paint(&mut self, from: (f32, f32), to: (f32, f32), radius: f32, keep: bool) -> Option<Rect> {
        let (width, height) = (
            self.picture.width() as usize,
            self.picture.height() as usize,
        );
        if ![from.0, from.1, to.0, to.1, radius]
            .iter()
            .all(|v| v.is_finite())
        {
            return None;
        }
        // The edge is softened more on larger pictures, so that it looks the
        // same at the size the picture is viewed at.
        let radius = radius.clamp(0.5, (width + height) as f32);
        let half = (2.0 * (width as f32 / 900.0).max(1.0)).min(radius);
        let line = Line::new(from, to, radius - half, radius + half);
        let outer = radius + half;
        let top = (from.1.min(to.1) - outer).floor().max(0.0) as usize;
        let bottom = ((from.1.max(to.1) + outer).ceil().max(0.0) as usize).min(height);
        let spans: Vec<(usize, usize)> = (top..bottom)
            .map(|y| line.span(y as f32 + 0.5, width))
            .collect();

        let mut left = width;
        let mut right = 0;
        let mut first = None;
        let mut last = 0;
        for (y, &(a, b)) in spans.iter().enumerate() {
            if a < b {
                (left, right) = (left.min(a), right.max(b));
                first.get_or_insert(top + y);
                last = top + y + 1;
            }
        }
        let first = first?;
        let rect = Rect {
            x: left as u32,
            y: first as u32,
            width: (right - left) as u32,
            height: (last - first) as u32,
        };

        if self.drawing != Some(keep) {
            self.end_stroke();
            self.drawing = Some(keep);
            self.steps.push_back(Step {
                tiles: HashMap::new(),
                rect,
            });
        }
        let step = self.steps.back_mut()?;
        step.rect = step.rect.union(rect);
        let across = width.div_ceil(TILE);
        let pixels: &[u8] = &self.picture;
        for (y, &(a, b)) in spans.iter().enumerate() {
            if a >= b {
                continue;
            }
            for column in a / TILE..=(b - 1) / TILE {
                let tile = (top + y) / TILE * across + column;
                step.tiles.entry(tile).or_insert_with(|| {
                    let (x, y) = tile_origin(tile, width);
                    let len = TILE.min(width - x) * 4;
                    (y..(y + TILE).min(height))
                        .flat_map(|y| &pixels[(y * width + x) * 4..][..len])
                        .copied()
                        .collect()
                });
            }
        }

        let tiles = &step.tiles;
        let original = self.original.as_raw();
        let paint_row = |(k, (row, cover)): (usize, (&mut [u8], &mut [u8]))| {
            let y = top + k;
            let (a, b) = spans[k];
            let mut x = a;
            while x < b {
                let column = x / TILE;
                let end = ((column + 1) * TILE).min(b);
                let saved = &tiles[&(y / TILE * across + column)];
                let tile_width = TILE.min(width - column * TILE);
                let saved = &saved[(y % TILE) * tile_width * 4..];
                for x in x..end {
                    let c = line.cover(x as f32 + 0.5, y as f32 + 0.5);
                    if c <= cover[x] {
                        continue;
                    }
                    cover[x] = c;
                    let before = &saved[(x % TILE) * 4..][..4];
                    let target = if keep {
                        &original[(y * width + x) * 4..][..4]
                    } else {
                        &[0; 4][..]
                    };
                    row[x * 4..x * 4 + 4].copy_from_slice(&blend(before, target, c));
                }
                x = end;
            }
        };
        let rows = top * width..bottom * width;
        let pixels: &mut [u8] = &mut self.picture;
        let pixels = &mut pixels[rows.start * 4..rows.end * 4];
        let cover = &mut self.cover[rows];
        // Threads cost more than they save on a small dab.
        if (right - left) * (bottom - top) > 1 << 16 {
            pixels
                .par_chunks_exact_mut(width * 4)
                .zip(cover.par_chunks_exact_mut(width))
                .enumerate()
                .for_each(paint_row);
        } else {
            pixels
                .chunks_exact_mut(width * 4)
                .zip(cover.chunks_exact_mut(width))
                .enumerate()
                .for_each(paint_row);
        }
        Some(rect)
    }
}

fn tile_origin(tile: usize, width: usize) -> (usize, usize) {
    let across = width.div_ceil(TILE);
    (tile % across * TILE, tile / across * TILE)
}

/// `before` moved towards `target` by `c` out of 255, weighing colour by alpha.
fn blend(before: &[u8], target: &[u8], c: u8) -> [u8; 4] {
    let a = before[3] as u32 * (255 - c as u32);
    let b = target[3] as u32 * c as u32;
    let sum = a + b;
    let alpha = (sum + 127) / 255;
    if alpha == 0 {
        return [0; 4];
    }
    let mix = |n: usize| ((before[n] as u32 * a + target[n] as u32 * b + sum / 2) / sum) as u8;
    [mix(0), mix(1), mix(2), alpha as u8]
}

/// A line with a round brush: full within `inner` of it, nothing past `outer`.
struct Line {
    from: (f32, f32),
    along: (f32, f32),
    over_length: f32,
    inner: f32,
    outer: f32,
}

impl Line {
    fn new(from: (f32, f32), to: (f32, f32), inner: f32, outer: f32) -> Self {
        let along = (to.0 - from.0, to.1 - from.1);
        let length = along.0 * along.0 + along.1 * along.1;
        Self {
            from,
            along,
            over_length: if length > 0.0 { 1.0 / length } else { 0.0 },
            inner,
            outer,
        }
    }

    /// The pixels of the row at height `y` that the brush can reach.
    fn span(&self, y: f32, width: usize) -> (usize, usize) {
        // The part of the line that is within reach of this row.
        let (mut start, mut end) = (0f32, 1f32);
        let dy = y - self.from.1;
        if self.along.1.abs() > 1e-3 {
            let a = (dy - self.outer) / self.along.1;
            let b = (dy + self.outer) / self.along.1;
            (start, end) = (a.min(b).max(0.0), a.max(b).min(1.0));
        } else if dy.abs() > self.outer + 1e-3 {
            return (0, 0);
        }
        if start > end {
            return (0, 0);
        }
        let a = self.from.0 + self.along.0 * start;
        let b = self.from.0 + self.along.0 * end;
        let left = (a.min(b) - self.outer).floor().max(0.0) as usize;
        let right = (a.max(b) + self.outer).ceil().max(0.0) as usize;
        (left.min(width), right.min(width))
    }

    #[inline]
    fn cover(&self, x: f32, y: f32) -> u8 {
        let (px, py) = (x - self.from.0, y - self.from.1);
        let t = ((px * self.along.0 + py * self.along.1) * self.over_length).clamp(0.0, 1.0);
        let (dx, dy) = (px - self.along.0 * t, py - self.along.1 * t);
        let square = dx * dx + dy * dy;
        if square <= self.inner * self.inner {
            255
        } else if square >= self.outer * self.outer {
            0
        } else {
            let q = (self.outer - square.sqrt()) / (self.outer - self.inner);
            (q * q * (3.0 - 2.0 * q) * 255.0).round() as u8
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_steps_are_forgotten_to_stay_within_the_budget() {
        let picture = RgbaImage::from_pixel(640, 64, image::Rgba([10, 20, 30, 255]));
        let mut mask = Mask::new(Arc::new(picture.clone()), picture).unwrap();
        mask.budget = 3 * TILE * TILE * 4;
        for n in 0..8 {
            let at = (n as f32 * 64.0 + 32.0, 32.0);
            mask.erase(at, at, 10.0).unwrap();
            mask.end_stroke();
        }
        assert!(mask.held <= mask.budget && mask.steps.len() == 3);
        while mask.undo().is_some() {}
        assert_eq!(mask.held, 0);
        assert!(mask.changed(), "forgotten strokes are still in the picture");
        assert_eq!(mask.picture().get_pixel(32, 32)[3], 0);
        assert_eq!(mask.picture().get_pixel(7 * 64 + 32, 32)[3], 255);
    }
}
