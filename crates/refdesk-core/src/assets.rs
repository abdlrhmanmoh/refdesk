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
    key.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            && matches!(ext, "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp")
    })
}
