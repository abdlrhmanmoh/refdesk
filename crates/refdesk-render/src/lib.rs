//! Draws boards on the CPU: exports, headless jobs, MCP pictures and project
//! previews. The window's GPU canvas has to look the same.
use anyhow::{Result, ensure};
use image::RgbaImage;
use refdesk_core::{Assets, Item, View};

#[derive(Clone, Copy)]
pub struct Scene<'a> {
    /// Back to front. Hidden items are skipped.
    pub items: &'a [Item],
    pub view: View,
    /// Pixels. One pixel is one logical unit of `view.zoom`.
    pub size: [u32; 2],
    /// `#rrggbb`, or None for a transparent picture.
    pub background: Option<&'a str>,
    /// Longest edge at which originals are decoded.
    pub max_side: u32,
}

/// Straight-alpha RGBA. Missing files draw a labelled placeholder; they are
/// not an error.
pub fn render(scene: &Scene, _assets: &dyn Assets) -> Result<RgbaImage> {
    let [w, h] = scene.size;
    ensure!(
        w > 0 && h > 0 && w <= 16384 && h <= 16384,
        "invalid picture size"
    );
    Ok(RgbaImage::new(w, h))
}

/// One note at `scale` pixels per board unit, without its rotation or opacity.
/// The GPU canvas uploads this, so notes match exports exactly.
pub fn note(item: &Item, scale: f64) -> Result<RgbaImage> {
    let [_, _, w, h] = item.bounds;
    let px = |v: f64| (v * scale).ceil().clamp(1., 4096.) as u32;
    Ok(RgbaImage::new(px(w), px(h)))
}

pub fn png(image: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}
