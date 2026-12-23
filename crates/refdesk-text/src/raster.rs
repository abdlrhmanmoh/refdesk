//! Glyphs as pixels, for whoever paints a layout.
use crate::layout::{Glyph, Layout, Line};
use cosmic_text::{Font, fontdb};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
};
pub use swash::zeno::Command;
use swash::{
    scale::{Render, ScaleContext, Scaler, Source, StrikeWith, image::Content},
    zeno::{Format, PathData, Vector},
};

/// Larger letters are drawn from their outlines rather than kept as pixels.
const MAX_BITMAP: f32 = 256.;
const MAX_CACHE: usize = 24 << 20;

pub struct GlyphImage {
    /// From the pen position to the top left pixel, y up.
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// `data` is RGBA with straight alpha (emoji), otherwise one coverage byte a pixel.
    pub color: bool,
    pub data: Vec<u8>,
}

pub enum Raster {
    /// Pixels with their top left at `at`, each one `zoom` target pixels wide.
    Image {
        image: Arc<GlyphImage>,
        at: [f32; 2],
        zoom: f32,
    },
    /// An outline to fill, in target pixels from `at` with y pointing up.
    Path {
        commands: Vec<Command>,
        at: [f32; 2],
    },
}

type Key = (fontdb::ID, u16, u16, u32, u8);
#[derive(Default)]
struct Cache {
    images: HashMap<Key, Option<Arc<GlyphImage>>>,
    bytes: usize,
}
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);
thread_local!(static CONTEXT: RefCell<ScaleContext> = RefCell::new(ScaleContext::new()));

fn with_scaler<T>(font: &Font, weight: u16, size: f32, f: impl FnOnce(&mut Scaler) -> T) -> T {
    CONTEXT.with_borrow_mut(|context| {
        let face = font.as_swash();
        let mut builder = context.builder(face).size(size).hint(false);
        if let Some(axis) = face
            .variations()
            .find_by_tag(swash::Tag::from_be_bytes(*b"wght"))
        {
            let value = f32::from(weight).clamp(axis.min_value(), axis.max_value());
            builder = builder.variations([(axis.tag(), value)]);
        }
        f(&mut builder.build())
    })
}

fn bitmap(font: &Font, weight: u16, id: u16, size: f32, shift: f32) -> Option<GlyphImage> {
    let image = with_scaler(font, weight, size, |scaler| {
        Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(Format::Alpha)
        .offset(Vector::new(shift, 0.))
        .render(scaler, id)
    })?;
    let p = image.placement;
    (p.width > 0 && p.height > 0).then(|| GlyphImage {
        left: p.left,
        top: p.top,
        width: p.width,
        height: p.height,
        color: image.content == Content::Color,
        data: image.data,
    })
}

impl Layout {
    /// How to paint a glyph when the layout's top left is at `origin` and one
    /// layout unit is `scale` pixels. None for blanks.
    pub fn raster(
        &self,
        line: &Line,
        glyph: &Glyph,
        origin: [f32; 2],
        scale: f32,
    ) -> Option<Raster> {
        if glyph.blank {
            return None;
        }
        let font = self.fonts.get(usize::from(glyph.font))?;
        let x = origin[0] + (glyph.x + glyph.offset[0]) * scale;
        let y = origin[1] + (line.baseline() + glyph.offset[1]) * scale;
        let size = glyph.size * scale;
        if !(size > 0. && size.is_finite()) {
            return None;
        }
        if size > MAX_BITMAP {
            let commands = with_scaler(font, glyph.weight, size, |s| {
                s.scale_outline(glyph.id)
                    .map(|o| o.path().commands().collect::<Vec<_>>())
            });
            if let Some(commands) = commands {
                return Some(Raster::Path {
                    commands,
                    at: [x, y],
                });
            }
        }
        let zoom = (size / MAX_BITMAP).max(1.);
        let size = (size / zoom * 64.).round() / 64.;
        // Quarter pixel steps across, whole pixels down, which keeps baselines sharp.
        let (x, y) = ((x * 4. / zoom).round() / 4., (y / zoom).round());
        let shift = x - x.floor();
        let key = (
            font.id(),
            glyph.weight,
            glyph.id,
            size.to_bits(),
            (shift * 4.) as u8,
        );
        let lock = || CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let found = lock().images.get(&key).cloned();
        let image = found.unwrap_or_else(|| {
            let image = bitmap(font, glyph.weight, glyph.id, size, shift).map(Arc::new);
            let mut cache = lock();
            if cache.bytes > MAX_CACHE {
                *cache = Cache::default();
            }
            cache.bytes += image.as_ref().map_or(0, |i| i.data.len()) + 64;
            cache.images.insert(key, image.clone());
            image
        })?;
        Some(Raster::Image {
            at: [
                (x.floor() + image.left as f32) * zoom,
                (y - image.top as f32) * zoom,
            ],
            image,
            zoom,
        })
    }
}
