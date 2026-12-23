//! Turns the files behind visible items into bitmaps of the size they are
//! drawn at, several at a time and within a memory budget.
use fast_image_resize as fir;
use image::{DynamicImage, ImageReader};
use refdesk_core::{AssetKind, Assets, Item, Rect, Shape, decode};
use std::{
    collections::HashMap,
    io::Cursor,
    sync::{
        Condvar, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tiny_skia::{IntSize, Pixmap};

/// Decoded originals held at the same moment. One larger than this is decoded alone.
const DECODE_BUDGET: usize = 512 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Source<'a> {
    Image(&'a str),
    /// The still of a video or the picture of a model, by item.
    Poster(usize),
}

/// One bitmap to make from a source.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Variant<'a> {
    pub source: Source<'a>,
    /// Shown part as fractions of the file, before turns and mirror.
    pub crop: Rect,
    pub turns: u8,
    pub mirror: bool,
    pub gray: bool,
    /// Pixels the item covers, along the file's own axes.
    pub size: [u32; 2],
}

impl<'a> Variant<'a> {
    /// What `item` needs when drawn at `zoom`; None if it has no file.
    pub fn of(n: usize, item: &'a Item, zoom: f64, gray: bool) -> Option<Self> {
        let [_, _, w, h] = item.bounds;
        let picture = item.picture();
        let source = match &item.shape {
            Shape::Image(p) => Source::Image(&p.asset),
            Shape::Video(_) | Shape::Model(_) => Source::Poster(n),
            _ => return None,
        };
        let turns = picture.map_or(0, |p| p.turns % 4);
        let px = |v: f64| (v * zoom - 1e-6).ceil().clamp(1., 1e9) as u32;
        let size = if turns % 2 == 1 {
            [px(h), px(w)]
        } else {
            [px(w), px(h)]
        };
        Some(Self {
            source,
            crop: picture.and_then(|p| p.crop).unwrap_or([0., 0., 1., 1.]),
            turns,
            mirror: picture.is_some_and(|p| p.mirror),
            gray: gray && item.gray,
            size,
        })
    }

    /// An upper bound on the size of the finished bitmap.
    pub fn bytes(&self, max_side: u32) -> usize {
        let cap = |v: u32| v.min(max_side.max(1)) as usize;
        cap(self.size[0]) * cap(self.size[1]) * 4
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Failed {
    Missing,
    Unreadable,
    /// A video or model for which there is no picture.
    NoPoster,
}

pub(crate) type Loaded = Result<Pixmap, Failed>;

struct Budget {
    free: Mutex<usize>,
    released: Condvar,
}
impl Budget {
    fn with<T>(&self, bytes: usize, f: impl FnOnce() -> T) -> T {
        let bytes = bytes.min(DECODE_BUDGET);
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        while *free < bytes {
            free = self.released.wait(free).unwrap_or_else(|e| e.into_inner());
        }
        *free -= bytes;
        drop(free);
        let out = f();
        *self.free.lock().unwrap_or_else(|e| e.into_inner()) += bytes;
        self.released.notify_all();
        out
    }
}

pub(crate) struct Loader<'a> {
    pub items: &'a [&'a Item],
    pub assets: &'a dyn Assets,
    pub max_side: u32,
    /// Small pictures may come from stored thumbnails.
    pub thumbs: bool,
}

impl Loader<'_> {
    /// Each file is read and decoded once, however often it is shown.
    pub fn load(&self, wanted: &[Variant]) -> Vec<Loaded> {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut group_of = HashMap::new();
        for (n, v) in wanted.iter().enumerate() {
            let g = *group_of.entry(v.source).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[g].push(n);
        }
        let budget = Budget {
            free: Mutex::new(DECODE_BUDGET),
            released: Condvar::new(),
        };
        let next = AtomicUsize::new(0);
        let work = || {
            let mut done = Vec::new();
            while let Some(group) = groups.get(next.fetch_add(1, Ordering::Relaxed)) {
                self.source(wanted, group, &budget, &mut done);
            }
            done
        };
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let threads = cores.min(16).min(groups.len());
        let mut done = if threads <= 1 {
            work()
        } else {
            std::thread::scope(|s| {
                let workers: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
                workers
                    .into_iter()
                    .flat_map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
                    .collect()
            })
        };
        done.sort_by_key(|d| d.0);
        done.into_iter().map(|d| d.1).collect()
    }

    fn source(
        &self,
        wanted: &[Variant],
        group: &[usize],
        budget: &Budget,
        done: &mut Vec<(usize, Loaded)>,
    ) {
        let first = &wanted[group[0]];
        let bytes = match first.source {
            Source::Image(key) => self
                .thumb(key, wanted, group)
                .map_or_else(|| self.assets.bytes(AssetKind::Image, key), Ok)
                .map_err(|_| Failed::Missing),
            Source::Poster(n) => {
                let side = group
                    .iter()
                    .flat_map(|&n| wanted[n].size)
                    .max()
                    .unwrap_or(1);
                self.assets
                    .poster(self.items[n], side.min(self.max_side))
                    .ok_or(Failed::NoPoster)
            }
        };
        let fail = |done: &mut Vec<_>, why| done.extend(group.iter().map(|&n| (n, Err(why))));
        let bytes = match bytes {
            Ok(b) => b,
            Err(why) => return fail(done, why),
        };
        let Some([w, h]) = dimensions(&bytes) else {
            return fail(done, Failed::Unreadable);
        };
        budget.with(w as usize * h as usize * 4, || match decode(&bytes) {
            Ok(image) => {
                let flat = Flat::new(image);
                for &n in group {
                    let out = flat.variant(&wanted[n], self.max_side);
                    done.push((n, out.ok_or(Failed::Unreadable)));
                }
            }
            Err(_) => fail(done, Failed::Unreadable),
        });
    }

    /// The thumbnail, when every use of the picture is no larger than it.
    fn thumb(&self, key: &str, wanted: &[Variant], group: &[usize]) -> Option<Vec<u8>> {
        if !self.thumbs {
            return None;
        }
        let bytes = self.assets.thumb(key)?;
        let [w, h] = dimensions(&bytes)?;
        let enough = group.iter().all(|&n| {
            let v = &wanted[n];
            f64::from(v.size[0]) <= f64::from(w) * v.crop[2]
                && f64::from(v.size[1]) <= f64::from(h) * v.crop[3]
        });
        enough.then_some(bytes)
    }
}

fn dimensions(bytes: &[u8]) -> Option<[u32; 2]> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format();
    let (w, h) = reader.ok()?.into_dimensions().ok()?;
    Some([w, h])
}

/// A decoded picture, three channels or four with premultiplied alpha.
struct Flat {
    data: Vec<u8>,
    width: u32,
    height: u32,
    channels: usize,
}

impl Flat {
    fn new(image: DynamicImage) -> Self {
        let (width, height) = (image.width(), image.height());
        let (data, channels) = if image.color().has_alpha() {
            let mut data = image.into_rgba8().into_raw();
            for p in data.chunks_exact_mut(4) {
                let a = u16::from(p[3]);
                for c in &mut p[..3] {
                    *c = ((u16::from(*c) * a + 127) / 255) as u8;
                }
            }
            (data, 4)
        } else {
            (image.into_rgb8().into_raw(), 3)
        };
        Self {
            data,
            width,
            height,
            channels,
        }
    }

    /// Crop, scale down, grey, turn and mirror.
    fn variant(&self, v: &Variant, max_side: u32) -> Option<Pixmap> {
        let (iw, ih) = (f64::from(self.width), f64::from(self.height));
        let [cx, cy, cw, ch] = v.crop;
        let left = (cx * iw).clamp(0., iw);
        let top = (cy * ih).clamp(0., ih);
        let crop = [
            left,
            top,
            (cw * iw).min(iw - left).max(1e-3),
            (ch * ih).min(ih - top).max(1e-3),
        ];
        let cap = (f64::from(max_side.max(1)) / iw.max(ih)).min(1.);
        let fit = |want: u32, have: f64| want.min((have * cap - 1e-6).ceil().max(1.) as u32);
        let (w, h) = (fit(v.size[0], crop[2]), fit(v.size[1], crop[3]));
        let pixels = self.sample(crop, w, h)?;
        turned(pixels, w, h, v)
    }

    /// The `crop` of the picture as `w` by `h` premultiplied RGBA.
    fn sample(&self, crop: Rect, w: u32, h: u32) -> Option<Vec<u8>> {
        let whole = |v: f64| (v - v.round()).abs() < 1e-6;
        let c = self.channels;
        let exact = crop.into_iter().all(whole)
            && crop[2].round() as u32 == w
            && crop[3].round() as u32 == h;
        let scaled = if exact {
            let (x, y) = (crop[0].round() as usize, crop[1].round() as usize);
            let stride = self.width as usize * c;
            let row = w as usize * c;
            let mut out = Vec::with_capacity(row * h as usize);
            for line in self.data.chunks_exact(stride).skip(y).take(h as usize) {
                out.extend_from_slice(&line[x * c..x * c + row]);
            }
            out
        } else {
            let kind = if c == 4 {
                fir::PixelType::U8x4
            } else {
                fir::PixelType::U8x3
            };
            let src = fir::images::ImageRef::new(self.width, self.height, &self.data, kind).ok()?;
            let mut dst = fir::images::Image::new(w, h, kind);
            let options = fir::ResizeOptions::new()
                .crop(crop[0], crop[1], crop[2], crop[3])
                .resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::CatmullRom))
                .use_alpha(false);
            fir::Resizer::new().resize(&src, &mut dst, &options).ok()?;
            dst.into_vec()
        };
        Some(if c == 4 {
            let mut out = scaled;
            // The filter may overshoot: color never exceeds alpha when premultiplied.
            for p in out.chunks_exact_mut(4) {
                let a = p[3];
                p[..3].iter_mut().for_each(|v| *v = (*v).min(a));
            }
            out
        } else {
            let mut out = Vec::with_capacity(scaled.len() / 3 * 4);
            for p in scaled.chunks_exact(3) {
                out.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
            out
        })
    }
}

fn turned(mut data: Vec<u8>, w: u32, h: u32, v: &Variant) -> Option<Pixmap> {
    if v.gray {
        // The weights of CSS grayscale(1), applied to sRGB values as browsers do.
        for p in data.chunks_exact_mut(4) {
            let y = 2126 * u32::from(p[0]) + 7152 * u32::from(p[1]) + 722 * u32::from(p[2]);
            p[..3].fill(((y + 5000) / 10000) as u8);
        }
    }
    let (w, h) = (w as usize, h as usize);
    let (dw, dh) = if v.turns % 2 == 1 { (h, w) } else { (w, h) };
    if v.turns != 0 || v.mirror {
        let mut out = vec![0; data.len()];
        for (n, to) in out.chunks_exact_mut(4).enumerate() {
            let (x, y) = (n % dw, n / dw);
            // Undo the mirror, then the clockwise turns.
            let x = if v.mirror { dw - 1 - x } else { x };
            let (sx, sy) = match v.turns {
                1 => (y, h - 1 - x),
                2 => (w - 1 - x, h - 1 - y),
                3 => (w - 1 - y, x),
                _ => (x, y),
            };
            let at = (sy * w + sx) * 4;
            to.copy_from_slice(&data[at..at + 4]);
        }
        data = out;
    }
    Pixmap::from_vec(data, IntSize::from_wh(dw as u32, dh as u32)?)
}
