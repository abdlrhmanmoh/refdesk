//! Workers that decode, draw notes and build mip chains. The window thread only
//! swaps the list of wanted pictures and copies finished ones to the GPU, so
//! whatever went off screen is dropped before anyone works on it.
use crate::{NoteRenderer, atlas};
use anyhow::{Context as _, Result};
use image::{RgbaImage, imageops};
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
            let mut image = premultiply(image);
            if image.width().max(image.height()) > max {
                image = fit(&image, max);
            }
            let tier = image.width().max(image.height());
            pack(image, tier, true, job.scale)
        }
        Data::Poster(item) => {
            let Some(bytes) = shared.assets.poster(item, job.tier) else {
                return Ok(None);
            };
            let image = premultiply(decode(&bytes)?.into_rgba8());
            let complete = image.width().max(image.height()) < job.tier;
            pack(fit(&image, job.tier.min(max)), job.tier, complete, 0.)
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
            pack(fit(&image, tier.min(max)), tier, complete, 0.)
        }
    }))
}

fn premultiply(mut image: RgbaImage) -> RgbaImage {
    look::premultiply(&mut image);
    image
}
/// Shrink to at most `side` on the longer edge; never enlarge.
fn fit(image: &RgbaImage, side: u32) -> RgbaImage {
    let (w, h) = image.dimensions();
    let long = w.max(h);
    if long <= side {
        return image.clone();
    }
    let scale = |v: u32| ((u64::from(v) * u64::from(side) / u64::from(long)) as u32).max(1);
    imageops::thumbnail(image, scale(w), scale(h))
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
    let [a, b] = [w, h].map(|v| (v / 2).max(1));
    let mut out = vec![0; (a * b * 4) as usize];
    let at = |x: u32, y: u32| (y.min(h - 1) * w + x.min(w - 1)) as usize * 4;
    for y in 0..b {
        for x in 0..a {
            let [p, q, r, s] = [
                at(2 * x, 2 * y),
                at(2 * x + 1, 2 * y),
                at(2 * x, 2 * y + 1),
                at(2 * x + 1, 2 * y + 1),
            ];
            let o = (y * a + x) as usize * 4;
            for c in 0..4 {
                let sum = [p, q, r, s]
                    .map(|i| u32::from(src[i + c]))
                    .iter()
                    .sum::<u32>();
                out[o + c] = ((sum + 2) / 4) as u8;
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
}
