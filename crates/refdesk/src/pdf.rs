//! The pages of a PDF as pictures, drawn by a process of their own (`drawing`).
//! It says how many pages there are, and then gives the pictures of those it was
//! asked for. When it ends early, a new one goes on with the next page.

use crate::drawing::{self, Drawing, TIME};
use anyhow::{Context, Result, ensure};
use hayro::{
    PixmapSettings, RenderCache, RenderSettings,
    hayro_interpret::{InterpreterSettings, InterpreterWarning},
    hayro_syntax::{
        DecryptionError, LoadPdfError, Pdf as Parsed, object::dict::keys::CONTENTS, page::Page,
    },
    vello_cpu::color::palette::css::WHITE,
};
use image::{
    DynamicImage, RgbImage,
    codecs::{jpeg::JpegEncoder, png, png::PngEncoder},
};
use refdesk_core::{FileKind, Item, sniff};
use refdesk_engine::{archive::Storage, assets};
use std::{
    collections::BTreeSet,
    fs::File,
    io::Read,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// This many pages are added without asking which.
pub const UNASKED: usize = 40;
/// The most pages of one PDF that are added at once.
pub const MOST: usize = 200;
/// Said to someone who adds a PDF that only opens with a password.
pub const LOCKED: &str = "This PDF has a password.";
/// The argument that makes this program draw pages.
pub const COMMAND: &str = "pdf-pages";

/// The longer side of a page, in pixels.
const SIDE: f32 = 2000.;
/// How much time pages that fail may cost together before the rest is left out.
const PATIENCE: Duration = TIME.saturating_mul(2);

/// The pages that `text` names, such as `1-12, 15`, in the order of the PDF.
/// `None` when it cannot be read or names a page that is not there.
pub fn parse(text: &str, count: usize) -> Option<Vec<usize>> {
    let mut pages = BTreeSet::new();
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (from, to) = part.split_once(['-', '–']).unwrap_or((part, part));
        let (from, to): (usize, usize) = (from.trim().parse().ok()?, to.trim().parse().ok()?);
        if from == 0 || from > to || to > count {
            return None;
        }
        pages.extend(from..=to);
    }
    (!pages.is_empty()).then(|| pages.into_iter().collect())
}

/// What [`parse`] reads as `pages`, which are in order.
fn name(pages: &[usize]) -> String {
    let runs = pages.chunk_by(|a, b| a + 1 == *b);
    let runs = runs.map(|run| match run {
        [one] => one.to_string(),
        _ => format!("{}-{}", run[0], run[run.len() - 1]),
    });
    runs.collect::<Vec<_>>().join(", ")
}

/// A PDF that can be opened.
pub struct Pdf {
    file: File,
    /// The file's name without its ending.
    stem: String,
    pub pages: usize,
}

/// What became of the pages that were asked for.
pub struct Pages {
    pub items: Vec<Item>,
    /// Which pages are missing, for the person.
    pub failed: Option<String>,
}

impl Pdf {
    /// `None` for a file of another kind.
    pub fn open(path: &Path, open: &assets::Open, cancel: &AtomicBool) -> Result<Option<Self>> {
        let file = open(path)?;
        let mut head = Vec::new();
        (&file).take(1024).read_to_end(&mut head)?;
        let full = path.file_name().unwrap_or_default().to_string_lossy();
        if sniff(&head, &full) != Some(FileKind::Pdf) {
            return Ok(None);
        }
        ensure!(
            file.metadata()?.len() <= drawing::FILE_LIMIT,
            "file is over 1 GB"
        );
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let count = Drawing::start([COMMAND, ""], &file)?.next(cancel);
        let count = count.context("it could not be read")?;
        ensure!(count != LOCKED.as_bytes(), LOCKED);
        let pages = str::from_utf8(&count)?.parse()?;
        // What is left of a damaged file may still be a PDF, but an empty one.
        ensure!(pages > 0, "it could not be read");
        Ok(Some(Self {
            stem: stem.into_owned(),
            pages,
            file,
        }))
    }

    /// Items for `pages`. `progress` hears how many are done.
    pub fn import(
        &self,
        storage: &Storage,
        pages: &[usize],
        width: Option<f64>,
        cancel: &AtomicBool,
        progress: impl Fn(usize),
    ) -> Result<Pages> {
        let (mut items, mut failed) = (Vec::new(), Vec::new());
        let mut patience = PATIENCE;
        let mut drawing = None;
        for (n, &page) in pages.iter().enumerate() {
            progress(n);
            let since = Instant::now();
            if drawing.is_none() {
                let mut fresh = Drawing::start([COMMAND, &name(&pages[n..])], &self.file)?;
                // The number of pages again.
                drawing = fresh.next(cancel).map(|_| fresh);
            }
            let picture = drawing.as_mut().and_then(|d| d.next(cancel));
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            let Some(picture) = picture else {
                // It has ended, or will never get anywhere.
                drawing = None;
                patience = patience.saturating_sub(since.elapsed());
                if patience.is_zero() {
                    failed.extend(&pages[n..]);
                    break;
                }
                failed.push(page);
                continue;
            };
            let title = format!("{}, page {page}", self.stem);
            match assets::import_bytes(storage, &title, &picture, width) {
                Ok(added) => items.extend(added),
                Err(e) => {
                    assets::discard(storage, &items);
                    return Err(e);
                }
            }
        }
        let failed = match &failed[..] {
            [] => None,
            all if all.len() == pages.len() => Some("it could not be read".into()),
            [one] => Some(format!("page {one} could not be read")),
            _ => Some(format!("pages {} could not be read", name(&failed))),
        };
        Ok(Pages { items, failed })
    }
}

/// Items for a file of any kind, where nobody can be asked which pages of a PDF
/// they want: all of them, up to `most`.
pub fn import_any(
    storage: &Storage,
    path: &Path,
    width: Option<f64>,
    open: &assets::Open,
    most: usize,
) -> Result<Pages> {
    let go_on = AtomicBool::new(false);
    let Some(pdf) = Pdf::open(path, open, &go_on)? else {
        let items = assets::import_with(storage, path, width, open)?;
        return Ok(Pages {
            items,
            failed: None,
        });
    };
    ensure!(
        pdf.pages <= most,
        "This PDF has {} pages, and only {most} can be added at once this way. The window lets \
         the person choose which",
        pdf.pages
    );
    let all: Vec<usize> = (1..=pdf.pages).collect();
    let mut pages = pdf.import(storage, &all, width, &go_on, |_| {})?;
    if let Some(why) = pages.failed.take() {
        ensure!(!pages.items.is_empty(), why);
        pages.failed = Some(format!("Not added: {}.pdf ({why})", pdf.stem));
    }
    Ok(pages)
}

/// What the second process does: draw `pages` of the PDF on standard input.
pub fn draw(pages: &str) -> Result<()> {
    let pages = parse(pages, usize::MAX).unwrap_or_default();
    drawing::draw(move |data, parts| {
        let pdf = match Parsed::new(data) {
            Ok(pdf) => pdf,
            Err(LoadPdfError::Decryption(DecryptionError::PasswordProtected)) => {
                return drop(parts.send(LOCKED.into()));
            }
            _ => return,
        };
        let all = pdf.pages();
        let mut sent = parts.send(all.len().to_string().into_bytes());
        let cache = RenderCache::new();
        for page in pages.into_iter().map_while(|n| all.get(n - 1)) {
            match picture(page, &cache) {
                Some(picture) if sent.is_ok() => sent = parts.send(picture),
                _ => return,
            }
        }
    })
}

/// The page as a PNG or JPEG, or `None` when nothing of it can be shown.
fn picture<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>) -> Option<Vec<u8>> {
    if page.page_stream().is_none() && page.raw().contains_key(CONTENTS) {
        return None;
    }
    let lost = Arc::new(AtomicBool::new(false));
    let lose = lost.clone();
    let settings = InterpreterSettings {
        warning_sink: Arc::new(move |warning| {
            if matches!(warning, InterpreterWarning::ImageDecodeFailure) {
                lose.store(true, Ordering::Relaxed);
            }
        }),
        ..InterpreterSettings::default()
    };
    let (width, height) = page.render_dimensions();
    let longer = width.max(height);
    // hayro rounds down, so a little more than whole pixels.
    let scale = |side: f32| ((side / longer * SIDE).round().max(1.) + 0.01) / side;
    let size = PixmapSettings {
        x_scale: scale(width),
        y_scale: scale(height),
        bg_color: WHITE,
    };
    let drawn = hayro::render(page, cache, &settings, &RenderSettings::default(), &size);
    let pixels = drawn.data_as_u8_slice().chunks_exact(4);
    let rgb: Vec<u8> = pixels.flat_map(|p| [p[0], p[1], p[2]]).collect();
    // A scan that cannot be read would look like an empty page.
    if lost.load(Ordering::Relaxed) && rgb.iter().all(|&v| v == 255) {
        return None;
    }
    let (width, height) = (drawn.width().into(), drawn.height().into());
    encode(RgbImage::from_raw(width, height, rgb)?).ok()
}

/// Text and lines stay exact as PNG. A photo or scan would be many times the size
/// of a good JPEG.
fn encode(page: RgbImage) -> Result<Vec<u8>> {
    let mut page = DynamicImage::from(page);
    let gray = page.as_rgb8().is_some_and(|p| {
        let mut pixels = p.pixels();
        pixels.all(|p| p[0] == p[1] && p[1] == p[2])
    });
    if gray {
        page = page.into_luma8().into();
    }
    let (mut png, mut jpeg) = (Vec::new(), Vec::new());
    let (level, filter) = (png::CompressionType::Default, png::FilterType::NoFilter);
    page.write_with_encoder(PngEncoder::new_with_quality(&mut png, level, filter))?;
    page.write_with_encoder(JpegEncoder::new_with_quality(&mut jpeg, 90))?;
    Ok(if png.len() <= 2 * jpeg.len() {
        png
    } else {
        jpeg
    })
}

#[cfg(test)]
#[path = "../tests/pdf/mod.rs"]
pub mod samples;

#[cfg(test)]
mod tests {
    use super::*;
    use refdesk_core::{AssetKind, Assets, Shape};
    use refdesk_engine::board::Board;
    use std::fs;

    /// A PDF, and a board for its pages.
    struct Desk {
        board: Board,
        path: std::path::PathBuf,
        _dir: tempfile::TempDir,
    }

    impl Desk {
        fn new(pdf: &[u8]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("anatomy.pdf");
            fs::write(&path, pdf).unwrap();
            Self {
                board: Board::open(dir.path().join("board")).unwrap(),
                path,
                _dir: dir,
            }
        }

        fn add(&self) -> Result<Pages> {
            let open = &assets::open_any;
            import_any(&self.board.storage, &self.path, None, open, MOST)
        }

        fn drawn(&self, item: &Item) -> (String, RgbImage) {
            let Shape::Image(picture) = &item.shape else {
                panic!("a picture")
            };
            let kind = AssetKind::Image;
            let bytes = self.board.storage.bytes(kind, &picture.asset).unwrap();
            let pixels = image::load_from_memory(&bytes).unwrap().into_rgb8();
            (picture.name.clone(), pixels)
        }
    }

    #[test]
    fn page_ranges_are_read_as_people_write_them() {
        let read = |text| parse(text, 30);
        assert_eq!(read("1-3"), Some(vec![1, 2, 3]));
        assert_eq!(
            read(" 20 – 22,5 , 1-2, 2,"),
            Some(vec![1, 2, 5, 20, 21, 22])
        );
        for wrong in [
            "", " , ", "0", "0-3", "3-1", "31", "1-31", "a", "1-2-3", "-3", "4-",
        ] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
        assert_eq!(parse("1-99999999999999999999", 30), None);
        assert_eq!(name(&[1, 2, 3, 5, 20, 21]), "1-3, 5, 20-21");
        assert_eq!(parse(&name(&[]), 30), None);
    }

    #[test]
    fn pages_come_in_order_and_the_way_up_they_are_read() {
        let turned = samples::Page {
            entries: "/Rotate 90".into(),
            ..samples::page(120)
        };
        let flat = samples::Page {
            entries: "/MediaBox[0 0 9000 1]".into(),
            ..samples::page(0)
        };
        let all = [samples::page(60), turned, samples::page(180), flat];
        let desk = Desk::new(&samples::file(&all, ""));
        let pages = desk.add().unwrap();
        assert_eq!(pages.failed, None);
        let drawn: Vec<_> = pages.items.iter().map(|i| desk.drawn(i)).collect();
        let names: Vec<&str> = drawn.iter().map(|d| d.0.as_str()).collect();
        assert_eq!(
            names,
            [
                "anatomy, page 1",
                "anatomy, page 2",
                "anatomy, page 3",
                "anatomy, page 4"
            ]
        );
        let sizes: Vec<_> = drawn.iter().map(|d| d.1.dimensions()).collect();
        assert_eq!(sizes, [(1333, 2000), (2000, 1333), (1333, 2000), (2000, 1)]);
        // Red below and white above; clockwise that is red at the left.
        for (n, red, white) in [
            (0, (600, 1900), (600, 20)),
            (1, (100, 600), (1980, 600)),
            (2, (600, 1900), (600, 20)),
        ] {
            let page = &drawn[n].1;
            assert_eq!(page.get_pixel(red.0, red.1).0, [60 * (n as u8 + 1), 0, 0]);
            assert_eq!(page.get_pixel(white.0, white.1).0, [255; 3]);
        }
    }

    #[test]
    fn a_font_that_is_not_in_the_pdf_is_shown() {
        let desk = Desk::new(&samples::pages(1));
        let (_, page) = desk.drawn(&desk.add().unwrap().items[0]);
        let ink = page.pixels().filter(|p| p.0 == [0, 0, 255]).count();
        assert!(ink > 10_000, "{ink} pixels of letters");
    }

    #[test]
    fn a_pdf_that_cannot_be_opened_says_why() {
        let why = |pdf: &[u8]| match Desk::new(pdf).add() {
            Ok(_) => panic!("opened"),
            Err(e) => format!("{e:#}"),
        };
        assert_eq!(why(&samples::locked()), LOCKED);
        assert_eq!(why(b"%PDF-1.4\nnothing"), "it could not be read");
        assert_eq!(why(b""), "it could not be read");
        assert_eq!(why(&samples::file(&[], "")), "it could not be read");
    }

    #[test]
    fn a_page_that_takes_all_memory_or_is_damaged_is_left_out() {
        let damaged = samples::Page {
            filters: "/RunLengthDecode".into(),
            drawing: vec![129],
            ..samples::page(0)
        };
        let [one, three, five] = [1, 3, 5].map(samples::page);
        let all = [one, samples::bomb(), three, damaged, five];
        let desk = Desk::new(&samples::file(&all, ""));
        let pages = desk.add().unwrap();
        let names: Vec<_> = pages.items.iter().map(|i| desk.drawn(i).0).collect();
        assert_eq!(
            names,
            ["anatomy, page 1", "anatomy, page 3", "anatomy, page 5"]
        );
        assert_eq!(
            pages.failed.unwrap(),
            "Not added: anatomy.pdf (pages 2, 4 could not be read)"
        );
    }

    #[test]
    fn pages_that_never_end_are_given_up_on() {
        let endless = samples::endless;
        let all = [
            samples::page(1),
            endless(),
            endless(),
            endless(),
            samples::page(5),
        ];
        let desk = Desk::new(&samples::file(&all, ""));
        let since = Instant::now();
        let pages = desk.add().unwrap();
        assert_eq!(pages.items.len(), 1);
        assert_eq!(
            pages.failed.unwrap(),
            "Not added: anatomy.pdf (pages 2-5 could not be read)"
        );
        assert!(since.elapsed() < TIME * 5, "{:?}", since.elapsed());
    }

    #[test]
    fn a_photo_does_not_make_a_huge_file() {
        let lines = RgbImage::from_fn(900, 900, |x, _| image::Rgb([(x / 9 % 2 * 255) as u8; 3]));
        assert!(encode(lines).unwrap().starts_with(b"\x89PNG"));
        let mut seed = 1_u32;
        let grain = RgbImage::from_fn(900, 900, |x, y| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let light = (x + y) / 9 + (seed >> 28);
            image::Rgb([light as u8, light as u8 / 2, 30])
        });
        assert!(encode(grain).unwrap().starts_with(b"\xff\xd8"));
    }
}
