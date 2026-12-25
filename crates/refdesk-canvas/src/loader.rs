//! Workers that decode, draw notes and build mip chains. The window thread only
//! swaps the list of wanted pictures and copies finished ones to the GPU, so
//! whatever went off screen is dropped before anyone works on it.
use crate::{NoteRenderer, atlas};
use anyhow::{Context as _, Result};
use fast_image_resize as fir;
use image::RgbaImage;
use refdesk_core::{AssetKind, Assets, Item, decode, look};
use std::{
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Condvar, Mutex},
    thread,
};
use web_time::{Duration, Instant};

/// Finished pictures waiting for upload may take this much memory before the
/// workers pause.
const BACKLOG: usize = 96 << 20;
/// How long a frame decodes where there are no workers.
const SLICE: Duration = Duration::from_millis(10);
/// The stored preview's longer edge.
pub(crate) const THUMB: u32 = 128;

#[derive(Clone)]
pub(crate) enum Data {
    Image(Arc<str>),
    Note(Arc<Item>),
    Poster(Arc<Item>),
}
pub(crate) struct Job {
    pub id: u32,
    /// Tells a result apart from one for an older user of the same `id`.
    pub serial: u64,
    pub data: Data,
    /// Longest edge wanted, a power of two. Unused for notes.
    pub tier: u32,
    /// Anything quick will do; the full tier is asked for afterwards.
    pub preview: bool,
    /// Pixels per board unit of a note.
    pub scale: f64,
}
pub(crate) struct Pixels {
    pub size: [u32; 2],
    /// Premultiplied RGBA. For an atlas slot every level covers the whole slot,
    /// with the picture's edge repeated around it.
    pub levels: Vec<Vec<u8>>,
    pub slot: Option<u32>,
    /// The tier this satisfies.
    pub tier: u32,
    /// The original has no more detail than this.
    pub complete: bool,
    /// Pixels per board unit of a note.
    pub scale: f64,
}
impl Pixels {
    pub fn bytes(&self) -> usize {
        self.levels.iter().map(Vec::len).sum()
    }
}
pub(crate) struct Done {
    pub id: u32,
    pub serial: u64,
    /// `Ok(None)`: there is no poster to show, which is not a broken file.
    pub result: Result<Option<Pixels>>,
}

#[derive(Default)]
struct State {
    jobs: VecDeque<Job>,
    done: VecDeque<Done>,
    done_bytes: usize,
    active: usize,
    stop: bool,
}
struct Shared {
    state: Mutex<State>,
    /// Signalled when there is a job, or room for another result.
    work: Condvar,
    assets: Arc<dyn Assets>,
    notes: NoteRenderer,
    wake: Arc<dyn Fn() + Send + Sync>,
    max_side: u32,
}

impl Shared {
    fn next(&self, state: &mut State) -> Option<Job> {
        if state.done_bytes >= BACKLOG {
            return None;
        }
        let job = state.jobs.pop_front()?;
        state.active += 1;
        Some(job)
    }
}

pub(crate) struct Loader {
    shared: Arc<Shared>,
    /// There are no workers: see [`Loader::work_here`].
    alone: bool,
}

impl Loader {
    pub fn new(
        workers: usize,
        max_side: u32,
        assets: Arc<dyn Assets>,
        notes: NoteRenderer,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            work: Condvar::new(),
            assets,
            notes,
            wake,
            max_side,
        });
        let mut alone = true;
        for _ in 0..workers {
            let worker = shared.clone();
            // Without this thread the others still work; nothing to report.
            // In a browser none can start.
            let started = thread::Builder::new()
                .name("refdesk-canvas".into())
                .spawn(move || work(&worker));
            alone &= started.is_err();
        }
        Self { shared, alone }
    }
    /// Without workers, do some of the jobs now: at least one, so that they get
    /// done, but no more than a frame has time for.
    pub fn work_here(&self) {
        if !self.alone {
            return;
        }
        let start = Instant::now();
        loop {
            let job = self.shared.next(&mut self.shared.state.lock().unwrap());
            let Some(job) = job else {
                return;
            };
            finish(&self.shared, &job);
            if start.elapsed() >= SLICE {
                return;
            }
        }
    }
    /// Forget every job no worker has started, and hand them back.
    pub fn cancel(&self) -> VecDeque<Job> {
        std::mem::take(&mut self.shared.state.lock().unwrap().jobs)
    }
    pub fn push(&self, jobs: impl IntoIterator<Item = Job>) {
        let mut state = self.shared.state.lock().unwrap();
        state.jobs.extend(jobs);
        let some = !state.jobs.is_empty();
        drop(state);
        self.shared.work.notify_all();
        // The next frame does them.
        if self.alone && some {
            (self.shared.wake)();
        }
    }
    pub fn take(&self) -> Option<Done> {
        let mut state = self.shared.state.lock().unwrap();
        let done = state.done.pop_front()?;
        if let Ok(Some(p)) = &done.result {
            state.done_bytes -= p.bytes();
        }
        drop(state);
        self.shared.work.notify_all();
        Some(done)
    }
    /// Jobs queued or running.
    pub fn working(&self) -> usize {
        let state = self.shared.state.lock().unwrap();
        state.jobs.len() + state.active
    }
    /// Finished pictures waiting for upload.
    pub fn waiting(&self) -> usize {
        self.shared.state.lock().unwrap().done.len()
    }
}
impl Drop for Loader {
    fn drop(&mut self) {
        // Workers finish what they are decoding and leave on their own.
        let mut state = self.shared.state.lock().unwrap();
        state.stop = true;
        state.jobs.clear();
        state.done.clear();
        drop(state);
        self.shared.work.notify_all();
    }
}

fn work(shared: &Shared) {
    loop {
        let job = {
            let mut state = shared.state.lock().unwrap();
            loop {
                if state.stop {
                    return;
                }
                if let Some(job) = shared.next(&mut state) {
                    break job;
                }
                state = shared.work.wait(state).unwrap();
            }
        };
        finish(shared, &job);
    }
}

/// Decode one job and queue its result. The caller counted it active.
fn finish(shared: &Shared, job: &Job) {
    // A decoder that panics on a bad file must not take the worker with it.
    let result = catch_unwind(AssertUnwindSafe(|| load(shared, job)))
        .unwrap_or_else(|_| Err(anyhow::anyhow!("the decoder failed")));
    let mut state = shared.state.lock().unwrap();
    state.active -= 1;
    if state.stop {
        return;
    }
    if let Ok(Some(p)) = &result {
        state.done_bytes += p.bytes();
    }
    state.done.push_back(Done {
        id: job.id,
        serial: job.serial,
        result,
    });
    drop(state);
    (shared.wake)();
}

fn load(shared: &Shared, job: &Job) -> Result<Option<Pixels>> {
    let max = shared.max_side;
    Ok(Some(match &job.data {
        Data::Note(item) => {
            let image = (shared.notes)(item, job.scale)?;
            anyhow::ensure!(image.width() > 0 && image.height() > 0, "empty note");
            let image = fit(premultiply(image), max)?;
            let tier = image.width().max(image.height());
            pack(image, tier, true, job.scale)
        }
        Data::Poster(item) => {
            let Some(bytes) = shared.assets.poster(item, job.tier) else {
                return Ok(None);
            };
            let image = premultiply(decode(&bytes)?.into_rgba8());
            let complete = image.width().max(image.height()) < job.tier;
            pack(fit(image, job.tier.min(max))?, job.tier, complete, 0.)
        }
        Data::Image(key) => {
            let small = (job.preview || job.tier <= THUMB)
                .then(|| shared.assets.thumb(key))
                .flatten()
                .and_then(|bytes| decode(&bytes).ok());
            let (image, tier, complete) = match small {
                Some(thumb) => {
                    let side = thumb.width().max(thumb.height());
                    // A preview smaller than a preview can only be the original.
                    let tier = if job.preview { THUMB } else { job.tier };
                    (thumb, tier.min(job.tier), side < THUMB)
                }
                None => {
                    let original = decode(&shared.assets.bytes(AssetKind::Image, key)?)
                        .with_context(|| key.to_string())?;
                    let side = original.width().max(original.height());
                    (original, job.tier, side <= job.tier)
                }
            };
            let image = premultiply(image.into_rgba8());
            pack(fit(image, tier.min(max))?, tier, complete, 0.)
        }
    }))
}

fn premultiply(mut image: RgbaImage) -> RgbaImage {
    look::premultiply(&mut image);
    image
}
/// Shrink to at most `side` on the longer edge; never enlarge.
fn fit(image: RgbaImage, side: u32) -> Result<RgbaImage> {
    let (w, h) = image.dimensions();
    let long = w.max(h);
    if long <= side {
        return Ok(image);
    }
    let scale = |v: u32| ((u64::from(v) * u64::from(side) / u64::from(long)) as u32).max(1);
    let (to_w, to_h) = (scale(w), scale(h));
    let kind = fir::PixelType::U8x4;
    let src = fir::images::ImageRef::new(w, h, image.as_raw(), kind)?;
    // Of the filters here this one comes closest to the mean of the area a pixel
    // covers. It has no negative weights, so color stays within alpha.
    let options = fir::ResizeOptions::new()
        .resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Hamming))
        .use_alpha(false);
    // Between its two passes it keeps rows as wide as the original. Done in bands,
    // they take less than the mip levels do later, when the original is gone. Not
    // in ever smaller ones: each works out all its weights again.
    let part = if side <= atlas::MAX_SLOT { 1 } else { 6 };
    let rows = (u64::from(to_w) * u64::from(to_h) / u64::from(w) / part).max(8) as u32;
    let top = |row: u32| f64::from(row) * f64::from(h) / f64::from(to_h);
    let mut resizer = fir::Resizer::new();
    let mut out = RgbaImage::new(to_w, to_h);
    let bands = out.chunks_mut((to_w * rows * 4) as usize);
    for (from, band) in (0..to_h).step_by(rows as usize).zip(bands) {
        let to = (from + rows).min(to_h);
        let mut dst = fir::images::Image::from_slice_u8(to_w, to - from, band, kind)?;
        let options = options.crop(0., top(from), f64::from(w), top(to) - top(from));
        resizer.resize(&src, &mut dst, &options)?;
    }
    Ok(out)
}

fn pack(image: RgbaImage, tier: u32, complete: bool, scale: f64) -> Pixels {
    let (w, h) = image.dimensions();
    let long = w.max(h).next_power_of_two().max(atlas::MIN_SLOT);
    let slot = (long <= atlas::MAX_SLOT).then_some(long);
    let (mut size, mut levels) = match slot {
        Some(side) => ([side, side], vec![pad(&image, side)]),
        None => ([w, h], vec![image.into_raw()]),
    };
    let count = match slot {
        Some(_) => atlas::LEVELS,
        None => size[0].max(size[1]).ilog2() + 1,
    };
    for _ in 1..count {
        let (next, half) = halve(levels.last().unwrap(), size);
        levels.push(next);
        size = half;
    }
    Pixels {
        size: [w, h],
        levels,
        slot,
        tier,
        complete,
        scale,
    }
}
/// Repeat the right and bottom edges to fill the slot, so that no mip level
/// mixes the picture with whatever was there before.
fn pad(image: &RgbaImage, side: u32) -> Vec<u8> {
    let (w, h) = image.dimensions();
    let (w, h, side) = (w as usize, h as usize, side as usize);
    let src = image.as_raw();
    let mut out = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        let row = &src[y.min(h - 1) * w * 4..][..w * 4];
        out.extend_from_slice(row);
        let edge = &row[(w - 1) * 4..];
        for _ in w..side {
            out.extend_from_slice(edge);
        }
    }
    out
}
/// The next mip level, a plain box filter.
fn halve(src: &[u8], [w, h]: [u32; 2]) -> (Vec<u8>, [u32; 2]) {
    if w == 1 {
        // The only column stands in for the second one.
        let twice = src.chunks_exact(4).flat_map(|p| [p, p]).flatten();
        return halve(&twice.copied().collect::<Vec<_>>(), [2, h]);
    }
    let [a, b] = [w / 2, (h / 2).max(1)];
    let mut out = vec![0; (a * b * 4) as usize];
    let row = |y: u32| &src[(y.min(h - 1) * w * 4) as usize..][..(a * 8) as usize];
    for (y, to) in (0..b).zip(out.chunks_exact_mut((a * 4) as usize)) {
        let pairs = row(2 * y)
            .chunks_exact(8)
            .zip(row(2 * y + 1).chunks_exact(8));
        for (to, (p, q)) in to.chunks_exact_mut(4).zip(pairs) {
            for c in 0..4 {
                let sum = [p[c], p[c + 4], q[c], q[c + 4]].map(u16::from);
                to[c] = ((sum.iter().sum::<u16>() + 2) / 4) as u8;
            }
        }
    }
    (out, [a, b])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::AtomicUsize, atomic::Ordering, mpsc};

    /// Every read waits until the test lets it through.
    struct Gate {
        read: Mutex<Vec<String>>,
        open: Mutex<mpsc::Receiver<()>>,
    }
    impl Assets for Gate {
        fn bytes(&self, _: AssetKind, key: &str) -> Result<Vec<u8>> {
            self.read.lock().unwrap().push(key.into());
            self.open.lock().unwrap().recv()?;
            anyhow::bail!("nothing here")
        }
    }
    fn job(id: u32, key: &str) -> Job {
        Job {
            id,
            serial: 0,
            data: Data::Image(key.into()),
            tier: 256,
            preview: false,
            scale: 0.,
        }
    }
    fn wait(until: impl Fn() -> bool) {
        let start = Instant::now();
        while !until() {
            assert!(start.elapsed() < Duration::from_secs(10), "worker stuck");
            thread::yield_now();
        }
    }

    #[test]
    fn cancelled_jobs_are_never_read() {
        let (open, gate) = mpsc::channel();
        let assets = Arc::new(Gate {
            read: Mutex::default(),
            open: Mutex::new(gate),
        });
        let loader = Loader::new(
            1,
            4096,
            assets.clone(),
            Arc::new(|_, _| anyhow::bail!("no notes")),
            Arc::new(|| {}),
        );
        loader.push((0..100).map(|n| job(n, &format!("{n}.png"))));
        wait(|| !assets.read.lock().unwrap().is_empty());
        let dropped = loader.cancel();
        assert_eq!(dropped.len(), 99);
        loader.push([job(7, "wanted.png")]);
        open.send(()).unwrap();
        open.send(()).unwrap();
        wait(|| loader.waiting() == 2);
        assert_eq!(*assets.read.lock().unwrap(), ["0.png", "wanted.png"]);
        assert!(loader.take().unwrap().result.is_err());
        assert_eq!((loader.working(), loader.waiting()), (0, 1));
    }

    #[test]
    fn without_workers_each_frame_does_some_and_asks_for_the_next() {
        struct Slow(AtomicUsize);
        impl Assets for Slow {
            fn bytes(&self, _: AssetKind, _: &str) -> Result<Vec<u8>> {
                self.0.fetch_add(1, Ordering::Relaxed);
                thread::sleep(SLICE);
                anyhow::bail!("nothing here")
            }
        }
        let assets = Arc::new(Slow(AtomicUsize::new(0)));
        let woken = Arc::new(AtomicUsize::new(0));
        let wake = woken.clone();
        let loader = Loader::new(
            0,
            4096,
            assets.clone(),
            Arc::new(|_, _| anyhow::bail!("no notes")),
            Arc::new(move || {
                wake.fetch_add(1, Ordering::Relaxed);
            }),
        );
        let count = |n: &AtomicUsize| n.load(Ordering::Relaxed);
        loader.push([1, 2, 3].map(|n| job(n, "a.png")));
        assert_eq!((count(&assets.0), count(&woken)), (0, 1));
        loader.work_here();
        assert_eq!((count(&assets.0), count(&woken)), (1, 2));
        assert_eq!((loader.working(), loader.waiting()), (2, 1));
        loader.work_here();
        loader.work_here();
        loader.work_here();
        assert_eq!((loader.working(), loader.waiting()), (0, 3));
    }

    #[test]
    fn slots_are_padded_and_mipmapped() {
        let image = RgbaImage::from_fn(40, 10, |x, _| {
            image::Rgba(if x < 20 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            })
        });
        let p = pack(image, 64, true, 0.);
        assert_eq!((p.size, p.slot, p.levels.len()), ([40, 10], Some(64), 6));
        assert_eq!(p.levels[0].len(), 64 * 64 * 4);
        // Right and bottom of the slot continue the edge; so does the last mip.
        assert_eq!(p.levels[0][(63 * 64 + 63) * 4..][..4], [0, 0, 255, 255]);
        assert_eq!(p.levels[0][(63 * 64) * 4..][..4], [255, 0, 0, 255]);
        assert_eq!(p.levels[5].len(), 2 * 2 * 4);
        let large = pack(RgbaImage::new(600, 300), 1024, false, 0.);
        assert_eq!((large.slot, large.levels.len()), (None, 10));
        assert_eq!(large.levels[9].len(), 4);
    }

    #[test]
    fn transparency_is_premultiplied() {
        let image = RgbaImage::from_pixel(1, 1, image::Rgba([200, 100, 0, 128]));
        assert_eq!(premultiply(image).as_raw()[..], [100, 50, 0, 128]);
    }

    /// Every pixel by a rule of its own, with hard edges and see-through parts.
    fn noise(w: u32, h: u32) -> RgbaImage {
        let mut n = 1u32;
        let mut image = RgbaImage::from_fn(w, h, |x, y| {
            n = n.wrapping_mul(1664525).wrapping_add(1013904223);
            let [r, g, b, a] = n.to_be_bytes();
            image::Rgba(if (x / 90 + y / 70) % 2 == 0 {
                [r, g, b, 255]
            } else {
                [255, g / 8, 0, a]
            })
        });
        look::premultiply(&mut image);
        image
    }

    #[test]
    fn halving_is_the_plain_mean_of_four() {
        let plain = |src: &[u8], [w, h]: [u32; 2]| {
            let [a, b] = [w, h].map(|v| (v / 2).max(1));
            let mut out = Vec::new();
            for (y, x) in (0..b).flat_map(|y| (0..a).map(move |x| (y, x))) {
                for c in 0..4 {
                    let at = |x: u32, y: u32| {
                        u32::from(src[((y.min(h - 1) * w + x.min(w - 1)) * 4 + c) as usize])
                    };
                    let (x, y) = (2 * x, 2 * y);
                    let sum = at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1);
                    out.push(((sum + 2) / 4) as u8);
                }
            }
            (out, [a, b])
        };
        let small = (1..20).flat_map(|w| (1..20).map(move |h| [w, h]));
        for size in small.chain([[333, 1], [1, 333], [257, 130], [256, 131]]) {
            let image = noise(size[0], size[1]);
            assert!(
                halve(&image, size) == plain(&image, size),
                "{size:?} differs"
            );
        }
    }

    #[test]
    fn shrinking_stays_close_to_the_mean_of_the_area() {
        // How much of each original pixel lies under one of the result.
        let cover = |from: u32, to: u32, n: u32| {
            let step = f64::from(from) / f64::from(to);
            let (a, b) = (f64::from(n) * step, f64::from(n + 1) * step);
            (a as u32..(b.ceil() as u32).min(from))
                .map(move |x| (x, (f64::from(x + 1).min(b) - f64::from(x).max(a)) / step))
        };
        // Far smaller, in small bands, and only a little smaller, which is the
        // hardest for noise: `imageops::thumbnail` is off by 2, 13 and 38 there.
        for (w, h, side, most) in [
            (700, 500, 100, 4.),
            (900, 1300, 600, 5.),
            (640, 420, 600, 12.),
        ] {
            let image = noise(w, h);
            let small = fit(image.clone(), side).unwrap();
            let (to_w, to_h) = small.dimensions();
            assert_eq!(to_w.max(to_h), side);
            let mut off = 0.;
            for (x, y, p) in small.enumerate_pixels() {
                let mut mean = [0.; 4];
                for (v, part) in cover(h, to_h, y) {
                    for (u, more) in cover(w, to_w, x) {
                        for c in 0..4 {
                            mean[c] += part * more * f64::from(image.get_pixel(u, v)[c]);
                        }
                    }
                }
                for c in 0..4 {
                    off += (mean[c] - f64::from(p[c])).abs();
                }
            }
            let off = off / f64::from(to_w * to_h * 4);
            assert!(off < most, "{w}x{h} to {side}: off by {off:.2}");
        }
    }

    #[test]
    fn shrinking_leaves_no_fringe_and_takes_any_shape() {
        // White on nothing: anything but white shows as a dark or bright edge.
        let disc = RgbaImage::from_fn(1500, 1100, |x, y| {
            let inside = (x as i32 - 700).pow(2) + (y as i32 - 500).pow(2) < 400 * 400;
            image::Rgba([if inside { 255 } else { 0 }; 4])
        });
        for side in [33, 128, 600, 1400] {
            let small = fit(disc.clone(), side).unwrap();
            assert!(small.pixels().all(|p| p.0 == [p[3]; 4]), "{side}");
            let soft = small.pixels().any(|p| !matches!(p[3], 0 | 255));
            let full = small.pixels().any(|p| p[3] == 255);
            assert!(soft && full, "{side}");
        }
        for side in [100, 600] {
            let small = fit(noise(1300, 900), side).unwrap();
            let within = |p: &image::Rgba<u8>| p.0[..3].iter().all(|&c| c <= p[3]);
            assert!(small.pixels().all(within), "color beyond alpha at {side}");
        }
        for (w, h, to) in [
            (5000, 1, (1024, 1)),
            (1, 5000, (1, 1024)),
            (9000, 3, (1024, 1)),
            (3, 9000, (1, 1024)),
            (2000, 1999, (1024, 1023)),
            (1025, 1, (1024, 1)),
        ] {
            for color in [[90, 60, 30, 255], [40, 0, 7, 50], [0; 4]] {
                let small = fit(RgbaImage::from_pixel(w, h, image::Rgba(color)), 1024).unwrap();
                assert_eq!(small.dimensions(), to);
                assert!(small.pixels().all(|p| p.0 == color), "{w}x{h} {color:?}");
            }
        }
    }

    #[test]
    fn a_picture_that_fits_is_not_copied() {
        let image = noise(64, 40);
        let at = image.as_ptr();
        assert_eq!(fit(image, 64).unwrap().as_ptr(), at);
    }
}
