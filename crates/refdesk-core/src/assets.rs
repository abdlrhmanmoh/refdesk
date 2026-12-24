use crate::{AssetKind, Item, PAPER, Picture, Shape, exif_orientation};
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageFormat};
use std::io::Cursor;

pub const MAX_IMAGE: u64 = 64 << 20;

pub fn decode(bytes: &[u8]) -> Result<DynamicImage> {
    ensure!(bytes.len() as u64 <= MAX_IMAGE, "image exceeds 64 MB");
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    limits.max_image_width = Some(20000);
    limits.max_image_height = Some(20000);
    reader.limits(limits);
    reader.decode().context("Could not decode image")
}
/// The small preview kept beside each picture.
pub fn thumbnail(image: &DynamicImage) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    let small = image.thumbnail(128, 128);
    small.write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

/// Width of an imported picture or video when none is asked for.
pub const IMPORT_WIDTH: f64 = 480.;

/// The item for a picture file stored as `asset`, the way up it was taken. It is
/// at the origin and has no id yet.
pub fn picture_item(
    asset: String,
    name: String,
    bytes: &[u8],
    pixels: [u32; 2],
    width: Option<f64>,
) -> Item {
    let (turns, mirror) = exif_orientation(bytes);
    let [w, h] = match turns % 2 {
        1 => [pixels[1], pixels[0]],
        _ => pixels,
    };
    let width = width.unwrap_or(f64::from(w).min(IMPORT_WIDTH));
    let shape = Shape::Image(Picture {
        asset,
        name,
        pixels: Some(pixels),
        turns,
        mirror,
        ..Picture::default()
    });
    let bounds = [0., 0., width, width * f64::from(h) / f64::from(w)];
    Item::new(0, shape, bounds, PAPER, 1.)
}

pub fn valid_asset(key: &str) -> bool {
    AssetKind::Image.valid(key)
}

/// Where renderers and exporters get bytes from: an open project, a read-only
/// file, or the window's own cache. Implementations are called from workers.
pub trait Assets: Send + Sync {
    /// The original file.
    fn bytes(&self, kind: AssetKind, key: &str) -> Result<Vec<u8>>;
    /// A small encoded preview of an image, if one is stored.
    fn thumb(&self, _key: &str) -> Option<Vec<u8>> {
        None
    }
    /// An encoded still of a video or a rendered model, if one is available.
    /// `side` is the wanted length of the longer edge in pixels.
    fn poster(&self, _item: &Item, _side: u32) -> Option<Vec<u8>> {
        None
    }
}
