//! SVG drawings become PNG pictures, since boards only hold pixels. They are drawn
//! by a process of their own (`drawing`).

use crate::drawing::{self, Drawing};
use anyhow::{Context, Result};
use resvg::{tiny_skia, usvg};
use std::{
    io::{Cursor, Write},
    sync::{Arc, OnceLock, atomic::AtomicBool},
};

/// The argument that makes this program draw an SVG.
pub const COMMAND: &str = "svg-picture";
/// Longest side of the picture. Smaller drawings keep their own size.
const MAX_SIDE: f32 = 4096.;

/// A PNG of the drawing, for `assets::draw_svgs_with`.
pub fn to_png(data: &[u8]) -> Result<Vec<u8>> {
    let mut file = tempfile::tempfile()?;
    file.write_all(data)?;
    let png = Drawing::start([COMMAND, ""], &file)?.next(&AtomicBool::new(false));
    png.context("The drawing could not be read")
}

/// What the second process does: draw the SVG on standard input.
pub fn draw() -> Result<()> {
    drawing::draw(|data, parts| {
        if let Ok(png) = rasterize(&data) {
            let _ = parts.send(png);
        }
    })
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use refdesk_engine::{assets, board::Board};
    use std::fmt::Write;

    fn svg(contents: &str) -> String {
        format!("<svg xmlns='http://www.w3.org/2000/svg' width='90' height='60'>{contents}</svg>")
    }

    /// Clip paths that each name the next, which the parser follows by calling
    /// itself.
    fn chain(length: usize) -> String {
        let mut paths = String::new();
        for n in 0..length {
            let next = n + 1;
            write!(
                paths,
                "<clipPath id='c{n}' clip-path='url(#c{next})'><path d='M0 0h9v9z'/></clipPath>"
            )
            .unwrap();
        }
        svg(&format!(
            "{paths}<rect width='9' height='9' clip-path='url(#c0)'/>"
        ))
    }

    #[test]
    fn a_drawing_becomes_a_picture_with_its_text() {
        // A computer without any of these has nothing to write it with here.
        let known = ["Arial", "DejaVu Sans", "Liberation Sans", "Noto Sans"];
        let fonts = fonts();
        let mut names = fonts.faces().flat_map(|f| &f.families).map(|f| &f.0);
        let font = names.find(|name| known.contains(&name.as_str()));
        let drawing = svg(&format!(
            "<rect width='45' height='60' fill='red'/>\
             <text x='50' y='50' font-size='60' font-family='{}' fill='blue'>H</text>",
            font.map_or("none", String::as_str)
        ));
        let png = to_png(drawing.as_bytes()).unwrap();
        let picture = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(picture.dimensions(), (90, 60));
        assert_eq!(picture.get_pixel(20, 30).0, [255, 0, 0, 255]);
        assert_eq!(picture.get_pixel(48, 2).0, [0; 4]);
        assert!(font.is_none() || picture.pixels().any(|p| p.0 == [0, 0, 255, 255]));
    }

    #[test]
    fn a_drawing_that_would_end_the_program_is_only_refused() {
        let error = to_png(chain(150_000).as_bytes()).unwrap_err();
        assert_eq!(error.to_string(), "The drawing could not be read");
    }

    /// Unpacked, a few megabytes can be more than the computer has.
    #[test]
    fn a_compressed_drawing_is_not_unpacked() {
        // A square as large as the drawing.
        let packed = include_bytes!("../tests/small.svgz");
        assert!(to_png(packed).is_err());
        let inside = format!(
            "<image width='90' height='60' href='data:image/svg+xml;base64,{}'/>",
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, packed)
        );
        let picture = to_png(svg(&inside).as_bytes()).unwrap();
        let picture = image::load_from_memory(&picture).unwrap().into_rgba8();
        assert!(picture.pixels().all(|p| p.0 == [0; 4]));
    }

    #[test]
    fn a_drawing_in_a_zip_is_drawn_the_same_way() {
        assets::draw_svgs_with(to_png);
        let dir = tempfile::tempdir().unwrap();
        let board = Board::open(dir.path().join("board")).unwrap();
        // ZIPs are searched for pictures by name, and this is one that lies.
        let add = |drawing: &str| {
            let zip = stored_zip("drawing.png", drawing.as_bytes());
            assets::import_bytes(&board.storage, "a.zip", &zip, None)
        };
        assert_eq!(add(&svg("<rect width='9' height='9'/>")).unwrap().len(), 1);
        assert!(add(&chain(150_000)).is_err());
    }

    /// A ZIP of one file, by hand.
    fn stored_zip(name: &str, data: &[u8]) -> Vec<u8> {
        let mut crc = !0_u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            }
        }
        let size = (data.len() as u32).to_le_bytes();
        let about = [&[0; 8], &(!crc).to_le_bytes()[..], &size, &size].concat();
        let length = [name.len() as u8, 0, 0, 0];
        let local = [
            b"PK\x03\x04\x0a\0",
            &about[..],
            &length,
            name.as_bytes(),
            data,
        ]
        .concat();
        let central = [
            b"PK\x01\x02\x0a\0\x0a\0",
            &about[..],
            &length,
            &[0; 14],
            name.as_bytes(),
        ]
        .concat();
        let end = [
            b"PK\x05\x06\0\0\0\0\x01\0\x01\0",
            &(central.len() as u32).to_le_bytes()[..],
            &(local.len() as u32).to_le_bytes(),
            &[0; 2],
        ]
        .concat();
        [local, central, end].concat()
    }
}
