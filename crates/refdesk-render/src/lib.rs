//! Draws boards on the CPU: exports, headless jobs, MCP pictures and project
//! previews. The window's GPU canvas has to look the same.
mod draw;
mod media;

use anyhow::{Context, Result, bail, ensure};
use draw::Camera;
use image::{ExtendedColorType, ImageEncoder, RgbaImage};
use media::{Failed, Loader, Variant};
use refdesk_core::{Assets, BG, Item, Pt, Rect, Shape, View, document::Document};
use tiny_skia::{Pixmap, PixmapMut};

/// Finished bitmaps held at the same moment.
const BATCH_BUDGET: usize = 256 << 20;

/// No window goes nearer than half of this, but a damaged file can say anything,
/// and what is larger still cannot be drawn.
const CLOSEST: f64 = 64.;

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

impl Scene<'_> {
    fn page(&self) -> Page<'_> {
        Page {
            view: self.view,
            size: self.size,
            background: self.background,
            max_side: self.max_side,
        }
    }
}

/// A [`Scene`] without its items, which are chosen apart.
struct Page<'a> {
    view: View,
    size: [u32; 2],
    background: Option<&'a str>,
    max_side: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Purpose {
    Picture,
    /// The project preview, where stored thumbnails are good enough.
    Preview,
    /// Picking a colour: no grayscale, and nothing where a file is missing.
    Sample,
}

/// Straight-alpha RGBA. Missing files draw a labelled placeholder; they are
/// not an error.
pub fn render(scene: &Scene, assets: &dyn Assets) -> Result<RgbaImage> {
    let items: Vec<&Item> = scene.items.iter().collect();
    compose(&items, &scene.page(), assets, Purpose::Picture).map(straight)
}

fn compose(items: &[&Item], page: &Page, assets: &dyn Assets, purpose: Purpose) -> Result<Pixmap> {
    let [w, h] = page.size;
    ensure!(
        w > 0 && h > 0 && w <= 16384 && h <= 16384,
        "invalid picture size"
    );
    let View { center, zoom } = page.view;
    ensure!(
        zoom > 0. && zoom.is_finite() && center.into_iter().all(f64::is_finite),
        "invalid view"
    );
    let zoom = zoom.min(CLOSEST);
    let mut canvas = Pixmap::new(w, h).context("This picture is too large")?;
    if let Some(color) = page.background {
        canvas.fill(draw::background(color));
    }
    let camera = Camera {
        zoom,
        offset: [
            f64::from(w) / 2. - center[0] * zoom,
            f64::from(h) / 2. - center[1] * zoom,
        ],
    };
    let [left, top, width, height] = View { center, zoom }.region([w.into(), h.into()]);
    let visible: Vec<&Item> = items
        .iter()
        .copied()
        .filter(|i| {
            let [x, y, iw, ih] = i.ink_bounds();
            !i.hidden && x <= left + width && y <= top + height && x + iw >= left && y + ih >= top
        })
        .collect();
    let loader = Loader {
        items: &visible,
        assets,
        max_side: page.max_side,
        thumbs: purpose == Purpose::Preview,
    };
    let gray = purpose != Purpose::Sample;
    let needs: Vec<Option<Variant>> = visible
        .iter()
        .enumerate()
        .map(|(n, i)| Variant::of(n, i, zoom, gray))
        .collect();
    // Load the files of as many items as fit the budget, draw them, repeat.
    let mut from = 0;
    while from < visible.len() {
        let mut wanted: Vec<Variant> = Vec::new();
        let mut slots = Vec::new();
        let (mut to, mut bytes) = (from, 0);
        while to < visible.len() {
            let slot = needs[to].map(|v| {
                wanted.iter().position(|w| *w == v).unwrap_or_else(|| {
                    bytes += v.bytes(page.max_side);
                    wanted.push(v);
                    wanted.len() - 1
                })
            });
            slots.push(slot);
            to += 1;
            if bytes >= BATCH_BUDGET {
                break;
            }
        }
        let loaded = loader.load(&wanted);
        for (item, slot) in visible[from..to].iter().zip(slots) {
            let bitmap = slot.map(|n| loaded[n].as_ref());
            paint(&mut canvas.as_mut(), item, camera, bitmap, purpose);
        }
        from = to;
    }
    Ok(canvas)
}

fn paint(
    canvas: &mut PixmapMut,
    item: &Item,
    camera: Camera,
    bitmap: Option<Result<&Pixmap, &Failed>>,
    purpose: Purpose,
) {
    match (&item.shape, bitmap) {
        (Shape::Note { .. }, _) => draw::boxed(canvas, item, camera, |canvas, at| {
            draw::note(canvas, item, at, [camera.zoom; 2])
        }),
        (_, Some(Ok(bitmap))) => draw::picture(canvas, item, camera, bitmap.as_ref()),
        (_, Some(Err(_))) if purpose == Purpose::Sample => draw::hole(canvas, item, camera),
        (_, Some(Err(why))) => {
            let (fill, label) = label(item, *why);
            draw::boxed(canvas, item, camera, |canvas, at| {
                draw::placeholder(canvas, item, at, camera.zoom, fill, &label)
            })
        }
        _ => draw::path_item(canvas, item, camera),
    }
}

/// Fill and words of a placeholder. Reddish when something is wrong.
fn label(item: &Item, why: Failed) -> (&'static str, String) {
    const PLAIN: &str = "#292d35";
    const WRONG: &str = "#4a3036";
    let name = match &item.shape {
        Shape::Video(p) => &p.name,
        Shape::Model(m) => &m.name,
        _ => "",
    };
    let named = |kind: &str| match name.trim() {
        "" => kind.to_owned(),
        name => format!("{kind}: {name}"),
    };
    match (why, &item.shape) {
        (Failed::Missing, _) => (WRONG, "Missing file".into()),
        (Failed::Unreadable, _) => (WRONG, "Cannot open this picture".into()),
        (Failed::NoPoster, Shape::Video(_)) => (PLAIN, named("Video")),
        (Failed::NoPoster, _) => (PLAIN, named("3D model")),
    }
}

fn straight(canvas: Pixmap) -> RgbaImage {
    let (w, h) = (canvas.width(), canvas.height());
    let mut data = canvas.take();
    for p in data.chunks_exact_mut(4) {
        let a = u32::from(p[3]);
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    RgbaImage::from_raw(w, h, data).expect("a pixmap holds width by height pixels")
}

/// The colour under a pixel of the scene as `#rrggbb`, before grayscale.
pub fn sample(scene: &Scene, assets: &dyn Assets, pixel: [u32; 2]) -> Result<String> {
    ensure!(
        pixel[0] < scene.size[0] && pixel[1] < scene.size[1],
        "outside the picture"
    );
    let size = scene.size.map(f64::from);
    let center = scene.view.world(pixel.map(|v| f64::from(v) + 0.5), size);
    let one = Page {
        view: View {
            center,
            ..scene.view
        },
        size: [1, 1],
        ..scene.page()
    };
    let items: Vec<&Item> = scene.items.iter().collect();
    let p = compose(&items, &one, assets, Purpose::Sample)?.take();
    if p[3] != 255 {
        bail!("There is no colour to pick here");
    }
    Ok(format!("#{:02x}{:02x}{:02x}", p[0], p[1], p[2]))
}

/// One note at `scale` pixels per board unit, without its rotation or opacity.
/// The GPU canvas uploads this, so notes match exports exactly.
pub fn note(item: &Item, scale: f64) -> Result<RgbaImage> {
    ensure!(matches!(item.shape, Shape::Note { .. }), "not a note");
    let [_, _, w, h] = item.bounds;
    ensure!(
        scale > 0. && scale.is_finite() && w > 0. && h > 0.,
        "invalid note size"
    );
    let scale = scale.min(4096. / w.max(h));
    let px = |v: f64| (v * scale - 1e-6).ceil().clamp(1., 4096.) as u32;
    let (pw, ph) = (px(w), px(h));
    let mut canvas = Pixmap::new(pw, ph).context("invalid note size")?;
    // The picture covers the box exactly, so that it can be stretched over it.
    let fill = [f64::from(pw) / w, f64::from(ph) / h];
    draw::note(&mut canvas.as_mut(), item, [0., 0.], fill);
    Ok(straight(canvas))
}

/// Part of a note as it is being typed: drawn like [`note`], with the text as
/// it is, markup and all. `region` is in board units from the note's top left,
/// at `scale` pixels per unit; the picture covers it, rounded up to whole
/// pixels and at most 4096 a side.
pub fn note_source(item: &Item, scale: f64, region: Rect) -> Result<RgbaImage> {
    let Shape::Note { text, .. } = &item.shape else {
        bail!("not a note");
    };
    let [x, y, w, h] = region;
    ensure!(
        scale > 0. && scale.is_finite() && w > 0. && h > 0.,
        "invalid note size"
    );
    let px = |v: f64| (v * scale - 1e-6).ceil().clamp(1., 4096.) as u32;
    let mut canvas = Pixmap::new(px(w), px(h)).context("invalid note size")?;
    let width = refdesk_text::wrap_width(item.bounds[2], item.size);
    let layout = refdesk_text::source_layout(text, width);
    let at = [-x * scale, -y * scale];
    draw::note_as(&mut canvas.as_mut(), item, &layout, at, [scale; 2]);
    Ok(straight(canvas))
}

pub fn png(image: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

#[derive(Clone, Copy, Default)]
pub struct ExportOptions<'a> {
    /// Only these items; None for the whole board.
    pub only: Option<&'a [u64]>,
    /// JPG instead of PNG.
    pub jpeg: bool,
    /// Leave the background out. A JPG always has one.
    pub transparent: bool,
}

/// The picture of a board or of some of its items: the longest side at most
/// 3200 pixels plus a 48 pixel margin, and never more than twice board size.
pub fn export(
    document: &Document,
    assets: &dyn Assets,
    options: &ExportOptions,
) -> Result<Vec<u8>> {
    let chosen: std::collections::HashSet<u64>;
    let items: Vec<&Item> = match options.only {
        Some(ids) => {
            chosen = ids.iter().copied().collect();
            let items = document.items.iter();
            items.filter(|i| chosen.contains(&i.id)).collect()
        }
        None => document.items.iter().collect(),
    };
    let [x, y, w, h] = match area(&items) {
        Some(r) => r,
        None if options.only.is_some() => bail!("Nothing to export"),
        None => document.view.region([1200., 800.]),
    };
    let scale = (3200. / w.max(h).max(1.)).min(2.);
    let size = [w, h].map(|v| (v * scale + 96.).ceil().max(1.) as u32);
    let transparent = options.transparent && !options.jpeg;
    let page = Page {
        view: View {
            center: [x + w / 2., y + h / 2.],
            zoom: scale,
        },
        size,
        background: (!transparent).then(|| document.background.as_deref().unwrap_or(BG)),
        max_side: 16384,
    };
    let image = straight(compose(&items, &page, assets, Purpose::Picture)?);
    encode(image, options.jpeg, transparent)
}

fn encode(image: RgbaImage, jpeg: bool, transparent: bool) -> Result<Vec<u8>> {
    if transparent {
        return png(&image);
    }
    // Opaque pictures are smaller and quicker to write without an alpha channel.
    let (w, h) = image.dimensions();
    let rgb = image::DynamicImage::ImageRgba8(image).into_rgb8();
    let mut out = Vec::new();
    if jpeg {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92).write_image(
            &rgb,
            w,
            h,
            ExtendedColorType::Rgb8,
        )?;
    } else {
        image::codecs::png::PngEncoder::new(&mut out).write_image(
            &rgb,
            w,
            h,
            ExtendedColorType::Rgb8,
        )?;
    }
    Ok(out)
}

fn area(items: &[&Item]) -> Option<Rect> {
    let shown = items.iter().filter(|i| !i.hidden);
    refdesk_core::bounds(shown.map(|i| i.ink_bounds()))
}

const PREVIEW: Pt = [896., 600.];

/// The 896 by 600 PNG stored in project files.
pub fn preview(document: &Document, assets: &dyn Assets) -> Result<Vec<u8>> {
    let items: Vec<&Item> = document.items.iter().collect();
    let view = area(&items).map_or(View::new(), |r| View::fit(r, PREVIEW, 20.));
    let page = Page {
        view,
        size: PREVIEW.map(|v| v as u32),
        background: Some(document.background.as_deref().unwrap_or(BG)),
        max_side: 2048,
    };
    let image = straight(compose(&items, &page, assets, Purpose::Preview)?);
    encode(image, false, false)
}
