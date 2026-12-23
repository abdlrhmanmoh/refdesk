//! SVG drawings become PNG pictures, since boards only hold pixels.
use anyhow::{Context, Result, anyhow, ensure};
use resvg::{tiny_skia, usvg};
use std::{
    io::Cursor,
    sync::{Arc, OnceLock},
};

const MAX_SOURCE: usize = 16 << 20;
/// Longest side of the picture. Smaller drawings keep their own size.
const MAX_SIDE: f32 = 4096.;

/// Reading the fonts of the computer is slow, so it waits for a drawing with text.
fn fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        })
        .clone()
}

fn rasterize(data: &[u8]) -> Result<Vec<u8>> {
    let options = usvg::Options::default();
    let font = if data.windows(5).any(|w| w == b"<text") {
        usvg::FontdbResolver::new(fonts)
    } else {
        usvg::FontdbResolver::default()
    };
    let resolvers = usvg::Resolvers {
        // A drawing must not pull in other files of this computer.
        image_href: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _, _| None),
            ..Default::default()
        },
        font: &font,
    };
    let tree = usvg::Tree::from_data(data, &options, &resolvers)
        .context("Could not read the SVG drawing")?;
    let size = tree.size();
    let scale = (MAX_SIDE / size.width().max(size.height())).min(1.);
    let side = |v: f32| (v * scale).round().max(1.) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(side(size.width()), side(size.height()))
        .context("Could not draw the SVG drawing")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let (w, h) = (pixmap.width(), pixmap.height());
    let pixels = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    let image = image::RgbaImage::from_raw(w, h, pixels).context("invalid picture size")?;
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

pub(super) fn to_png(data: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len() <= MAX_SOURCE, "The SVG drawing is over 16 MB");
    // The renderer is not written for hostile input; a panic must stay here.
    std::panic::catch_unwind(|| rasterize(data))
        .map_err(|_| anyhow!("Could not draw the SVG drawing"))?
}
