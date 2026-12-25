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
#[path = "../../refdesk-core/tests/hostile_input/mod.rs"]
pub mod hostile_input;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svg::hostile_input::{Random, alone, damage};
    use refdesk_engine::{assets, board::Board};
    use std::{fmt::Write, time::Instant};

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

    /// Drawn or refused, in little more than the time and memory that the process
    /// has for it.
    fn survives(what: &str, drawing: &str) -> bool {
        let since = Instant::now();
        let drawn = to_png(drawing.as_bytes());
        let took = since.elapsed();
        assert!(took < drawing::TIME * 2, "{what}: {took:?}");
        if let Ok(png) = &drawn {
            let picture = image::load_from_memory(png).unwrap();
            assert!(picture.width().max(picture.height()) <= 4096, "{what}");
        }
        println!("{what}: {took:?}, {}", drawn.is_ok());
        drawn.is_ok()
    }

    #[test]
    fn drawings_that_ask_for_too_much() {
        let deep = 100_000;
        // Each shape is ten of the one before.
        let doubled: String = (1..12)
            .map(|n| {
                let ten = format!("<use href='#u{}'/>", n - 1).repeat(10);
                format!("<g id='u{n}'>{ten}</g>")
            })
            .collect();
        let entities: String = (1..12)
            .map(|n| format!("<!ENTITY e{n} \"{}\">", format!("&e{};", n - 1).repeat(10)))
            .collect();
        let sized = |size: &str| format!("<svg xmlns='http://www.w3.org/2000/svg' {size}/>");
        let cases = [
            ("nesting", svg(&("<g>".repeat(deep) + &"</g>".repeat(deep)))),
            ("not closed", "<svg xmlns='http://www.w3.org/2000/svg'><g>".repeat(deep)),
            (
                "copies of copies",
                svg(&format!("<path id='u0' d='M0 0h9v9z'/>{doubled}<use href='#u11'/>")),
            ),
            (
                "entities",
                format!("<!DOCTYPE svg [<!ENTITY e0 \"x\">{entities}]>{}", svg("<text>&e11;</text>")),
            ),
            ("itself", svg("<g id='a'><use href='#a'/></g><pattern id='p' width='1' height='1'><rect width='9' height='9' fill='url(#p)'/></pattern><rect width='9' height='9' fill='url(#p)'/>")),
            ("a huge size", sized("width='1e30' height='1e30'")),
            ("a long side", sized("width='1e30' height='1'")),
            ("no size", sized("width='0' height='-5'")),
            ("no number", sized("width='NaN' height='inf' viewBox='1e308 1e308 -1 1e999'")),
            (
                "tiny dashes",
                svg("<path d='M0 0L1e7 1e7' stroke='red' stroke-dasharray='1e-6'/>"),
            ),
            (
                "tiny tiles",
                svg("<pattern id='p' width='1e-6' height='1e-6' patternUnits='userSpaceOnUse'><rect width='1' height='1'/></pattern><rect width='90' height='60' fill='url(#p)'/>"),
            ),
            (
                "filters",
                svg(&format!(
                    "<filter id='f' x='-1e6' y='-1e6' width='1e9' height='1e9'>{}</filter><rect width='90' height='60' filter='url(#f)'/>",
                    "<feGaussianBlur stdDeviation='1e6'/><feMorphology operator='dilate' radius='1e4'/><feTurbulence baseFrequency='9' numOctaves='100000'/>".repeat(100)
                )),
            ),
            ("far away", svg("<path d='M1e38 -1e38L-1e38 1e38 1e300 5 C1e30 1 2 1e30 4 4z' stroke='red' stroke-width='1e30'/>")),
            ("many points", svg(&format!("<path fill='none' stroke='red' d='M0 0{}'/>", "L90 60L0 1".repeat(300_000)))),
        ];
        // Side by side, as those that never end take all of their time.
        std::thread::scope(|all| {
            for some in cases.chunks(cases.len().div_ceil(4)) {
                all.spawn(move || {
                    for (what, svg) in some {
                        survives(what, svg);
                    }
                });
            }
        });
    }

    /// The process itself ends well with all of them. More seeds with
    /// `REFDESK_FUZZ`.
    #[test]
    fn damaged_drawings() {
        const DRAWING: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='90' height='60' viewBox='0 0 90 60'>\
            <defs><linearGradient id='g'><stop offset='0' stop-color='red'/><stop offset='1'/></linearGradient>\
            <clipPath id='c'><circle cx='30' cy='30' r='20'/></clipPath>\
            <filter id='f'><feGaussianBlur stdDeviation='2'/></filter>\
            <pattern id='p' width='9' height='9' patternUnits='userSpaceOnUse'><rect width='5' height='5'/></pattern></defs>\
            <g transform='rotate(10) scale(1.5)' opacity='0.5'><rect width='40' height='30' fill='url(#g)' clip-path='url(#c)'/></g>\
            <path d='M5 5C10 20 30 1 50 50A5 9 0 0 1 9 9z' stroke='blue' stroke-dasharray='3 2' fill='url(#p)'/>\
            <use href='#p' filter='url(#f)'/><ellipse cx='50' cy='20' rx='9' ry='4' filter='url(#f)'/></svg>";
        assert!(survives("sound", DRAWING));
        let test = alone();
        let damage = |svg: &&str, random: &mut Random| damage_svg(svg, random);
        test.survive("drawings", 64, &[DRAWING], 40, damage, |_, svg| {
            to_png(svg).is_ok()
        });
    }

    fn damage_svg(svg: &str, random: &mut Random) -> Vec<u8> {
        const ODD: [&str; 12] = [
            "0", "-1", "1e9", "1e30", "-1e-30", "1e999", "NaN", "", "#c", "url(#p)", "url(#f)",
            "9 9 9 9",
        ];
        let mut parts: Vec<&str> = svg.split_inclusive('\'').collect();
        for _ in 0..1 + random.below(4) {
            // The text in quotes, with the quote after it.
            let at = random.below(parts.len() / 2) * 2 + 1;
            match random.below(6) {
                0 => {
                    let to = random.below(parts.len() / 2) * 2 + 1;
                    parts.swap(at, to);
                }
                1 => {
                    let end = (at + 2 * random.below(12)).min(parts.len());
                    let part = parts[at..end].to_vec();
                    parts.splice(at..at, part);
                }
                _ => {
                    parts[at] = random.pick(&ODD);
                    parts.insert(at + 1, "'");
                    // Whoever counts two parts to a value is only wrong later on.
                    parts.insert(at + 2, "");
                }
            }
        }
        let svg = parts.concat();
        match random.below(4) {
            0 => damage(svg.as_bytes(), &[], random),
            _ => svg.into_bytes(),
        }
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
