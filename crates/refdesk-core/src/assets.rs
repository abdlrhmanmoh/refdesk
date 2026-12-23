use crate::{AssetKind, Item};
use anyhow::{Context, Result, ensure};
use image::DynamicImage;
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
