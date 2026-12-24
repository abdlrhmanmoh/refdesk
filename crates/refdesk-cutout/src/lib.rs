//! Takes the background out of a picture, on this computer.
//!
//! A plain background is removed by its colour. For photos a small network
//! finds the subject and the edge is then fitted to the picture at full size.
//! [`Mask`] is the brush that touches the result up.
//!
//! Everything here takes from milliseconds to a few hundred of them, so call it
//! from a worker.

mod brush;
mod network;
mod plain;
mod refine;
mod resize;

pub use brush::Mask;

use anyhow::{Result, bail};
use image::RgbaImage;
use rayon::prelude::*;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Asks a running cut to stop. Clones share the request.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            bail!(CutError::Cancelled);
        }
        Ok(())
    }
}

/// Why there is no cut. The text is meant for the person; use
/// `error.downcast_ref::<CutError>()` to tell the cases apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutError {
    NoSubject,
    NothingToRemove,
    Cancelled,
}

impl fmt::Display for CutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoSubject => "No clear subject was found in this picture",
            Self::NothingToRemove => "There is no background to remove here",
            Self::Cancelled => "Cancelled",
        })
    }
}

impl std::error::Error for CutError {}

/// A rectangle in picture pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    fn union(self, other: Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Self {
            x,
            y,
            width: (self.x + self.width).max(other.x + other.width) - x,
            height: (self.y + self.height).max(other.y + other.height) - y,
        }
    }

    fn within(self, width: u32, height: u32) -> Self {
        let (x, y) = (self.x.min(width), self.y.min(height));
        Self {
            x,
            y,
            width: self.width.min(width - x),
            height: self.height.min(height - y),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// The background was one colour and was removed by it.
    Plain,
    /// The network found the subject.
    Subject,
}

/// How the board shows the picture that is being cut.
#[derive(Debug, Clone, Copy, Default)]
pub struct View {
    /// The cropped part. Everything outside it comes out transparent.
    pub within: Option<Rect>,
    /// Quarter turns clockwise. The network sees the picture as it is shown,
    /// since it knows subjects the right way up.
    pub turns: u8,
}

#[derive(Debug)]
pub struct Cut {
    /// The picture at its own size, with the background transparent. Fully
    /// transparent pixels are black, so nothing of the background is left in
    /// the file.
    pub image: RgbaImage,
    pub method: Method,
    /// The subject with a little room around it: what the item should show.
    pub rect: Rect,
}

/// Takes the background out of a whole picture.
pub fn cut(image: &RgbaImage, cancel: &Cancel) -> Result<Cut> {
    cut_view(image, View::default(), cancel)
}

/// Like [`cut`], for a picture that is shown cropped or turned.
pub fn cut_view(image: &RgbaImage, view: View, cancel: &Cancel) -> Result<Cut> {
    cancel.check()?;
    let (width, height) = image.dimensions();
    let whole = Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    let part = view.within.map_or(whole, |r| r.within(width, height));
    // Nothing in a single row or column can be told apart from its background.
    if part.width < 2 || part.height < 2 {
        bail!(CutError::NoSubject);
    }
    let cropped;
    let source = if part == whole {
        image
    } else {
        cropped =
            image::imageops::crop_imm(image, part.x, part.y, part.width, part.height).to_image();
        &cropped
    };

    let (mut out, method) = match plain::color(source) {
        Some(color) => (plain::remove(source, color, cancel)?, Method::Plain),
        None => (subject(source, view.turns, cancel)?, Method::Subject),
    };
    cancel.check()?;

    let kept = scan(&out, 24);
    let share = kept.total as f64 / 255.0 / (part.width as f64 * part.height as f64);
    let area = match kept.area {
        Some(area) if share >= 0.003 && area.width > 1 && area.height > 1 => area,
        _ => bail!(CutError::NoSubject),
    };
    if share > 0.995 {
        bail!(CutError::NothingToRemove);
    }
    let pad = (part.width.max(part.height) as f64 * 0.012).round() as u32;
    let mut rect = padded(area, pad, part.width, part.height);
    rect.x += part.x;
    rect.y += part.y;

    if part != whole {
        let mut full = RgbaImage::new(width, height);
        image::imageops::replace(&mut full, &out, part.x as i64, part.y as i64);
        out = full;
    }
    Ok(Cut {
        image: out,
        method,
        rect,
    })
}

fn subject(source: &RgbaImage, turns: u8, cancel: &Cancel) -> Result<RgbaImage> {
    let (width, height) = source.dimensions();
    let side = network::SIDE as u32;
    let small = resize::resize(source, side, side);
    cancel.check()?;
    let rough = network::find(&small, turns)?;
    cancel.check()?;
    // The edge is fitted on a copy of at most 1000 pixels and then applied at
    // full size.
    let k = (1000.0 / width.max(height) as f64).min(1.0);
    let scaled = |v: u32| (v as f64 * k).max(2.0).round() as u32;
    let guide = resize::resize(source, scaled(width), scaled(height));
    let rough = refine::Plane {
        data: rough,
        width: network::SIDE,
        height: network::SIDE,
    };
    refine::refine(source, &rough, &guide, cancel)
}

fn padded(r: Rect, pad: u32, width: u32, height: u32) -> Rect {
    let (x, y) = (r.x.saturating_sub(pad), r.y.saturating_sub(pad));
    Rect {
        x,
        y,
        width: (r.x + r.width + pad).min(width) - x,
        height: (r.y + r.height + pad).min(height) - y,
    }
}

struct Kept {
    /// Around the pixels that are more than barely there.
    area: Option<Rect>,
    /// The sum of all alpha.
    total: u64,
}

/// Where the pixels with alpha over `over` are.
fn scan(image: &RgbaImage, over: u8) -> Kept {
    let width = image.width() as usize;
    let none = (usize::MAX, 0, usize::MAX, 0, 0u64);
    let (l, r, t, b, total) = image
        .as_raw()
        .par_chunks_exact(width.max(1) * 4)
        .enumerate()
        .map(|(y, row)| {
            let mut found = none;
            for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
                found.4 += p[3] as u64;
                if p[3] > over {
                    found = (found.0.min(x), found.1.max(x + 1), y, y + 1, found.4);
                }
            }
            found
        })
        .reduce(
            || none,
            |a, b| {
                (
                    a.0.min(b.0),
                    a.1.max(b.1),
                    a.2.min(b.2),
                    a.3.max(b.3),
                    a.4 + b.4,
                )
            },
        );
    Kept {
        area: (l < r).then(|| Rect {
            x: l as u32,
            y: t as u32,
            width: (r - l) as u32,
            height: (b - t) as u32,
        }),
        total,
    }
}
