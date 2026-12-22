//! Original files stay portable. Only decoded pixels and disposable thumbnails
//! are cached. Workers never touch GTK widgets or Cairo surfaces.
use crate::{archive::Storage, board::*, render::ImageLevels};
use anyhow::{Context as _, Result, ensure};
use cairo::{Format, ImageSurface};
use image::{DynamicImage, ImageFormat};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const BUDGET: usize = 256 * 1024 * 1024;
fn decode(bytes: &[u8]) -> Result<DynamicImage> {
    ensure!(bytes.len() as u64 <= MAX_BYTES, "image exceeds 64 MB");
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    limits.max_image_width = Some(20000);
    limits.max_image_height = Some(20000);
    reader.limits(limits);
    reader.decode().context("Could not decode image")
}
pub fn valid_asset(key: &str) -> bool {
    key.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            && matches!(ext, "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp")
    })
}
pub fn read(path: &Path) -> Result<Vec<u8>> {
    let info = path.metadata()?;
    ensure!(
        info.is_file() && info.len() <= MAX_BYTES,
        "expected an image file up to 64 MB"
    );
    Ok(fs::read(path)?)
}
pub fn thumbnail(bytes: &[u8]) -> Result<Vec<u8>> {
    let img = decode(bytes)?;
    let mut out = Cursor::new(Vec::new());
    img.thumbnail(128, 128)
        .write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}
fn preview(root: &Path, key: &str) -> PathBuf {
    root.join(".previews").join(format!("{key}.png"))
}
fn save_preview(root: &Path, key: &str, img: &DynamicImage) {
    if img.width().max(img.height()) > 128 && fs::create_dir_all(root.join(".previews")).is_ok() {
        let path = preview(root, key);
        if let Ok(mut f) = fs::File::create_new(path) {
            let _ = img.thumbnail(128, 128).write_to(&mut f, ImageFormat::Png);
        }
    }
}
pub fn ingest(
    root: &Path,
    id: u64,
    bytes: &[u8],
    name: String,
    [x, y]: Pt,
    width: Option<f64>,
) -> Result<Item> {
    let img = decode(bytes)?;
    let ext = match image::guess_format(bytes)? {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Gif => "gif",
        ImageFormat::WebP => "webp",
        _ => anyhow::bail!("unsupported image"),
    };
    let w = width.unwrap_or((img.width() as f64).min(480.));
    let h = w * img.height() as f64 / img.width() as f64;
    let asset = format!(
        "{}-{id}.{ext}",
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    );
    let item = Item {
        id,
        shape: Shape::Image {
            asset: asset.clone(),
            name,
            source: None,
            pixels: Some([img.width(), img.height()]),
            turns: 0,
            mirror: false,
            crop: None,
        },
        color: "#ffe4a1".into(),
        size: 1.,
        bounds: [x, y, w, h],
    };
    item.valid()?;
    let path = root.join("images").join(&asset);
    fs::File::create_new(path)?.write_all(bytes)?;
    save_preview(root, &asset, &img);
    Ok(item)
}
pub fn from_path(root: &Path, id: u64, path: &Path, pt: Pt, width: Option<f64>) -> Result<Item> {
    ensure!(path.is_absolute(), "provide an absolute image path");
    let name = path
        .file_name()
        .context("missing filename")?
        .to_string_lossy()
        .into();
    ingest(root, id, &read(path)?, name, pt, width)
}
struct Pixels {
    w: i32,
    h: i32,
    bytes: Vec<u8>,
}
impl Pixels {
    fn surface(self) -> Result<ImageSurface> {
        Ok(ImageSurface::create_for_data(
            self.bytes,
            Format::ARgb32,
            self.w,
            self.h,
            self.w * 4,
        )?)
    }
}
fn load(root: &Storage, key: &str, tier: u32) -> Result<Pixels> {
    let small = if tier <= 128 {
        root.thumb(key).and_then(|t| decode(&t).ok())
    } else {
        None
    };
    let img = if let Some(img) = small {
        img
    } else {
        let img = decode(&root.image(key)?)?;
        if tier <= 128
            && let Storage::Folder(dir, _) = root
        {
            save_preview(dir, key, &img)
        }
        img
    };
    let img = if img.width().max(img.height()) > tier {
        img.thumbnail(tier, tier)
    } else {
        img
    };
    let (w, h) = (img.width() as i32, img.height() as i32);
    let mut bytes = img.into_rgba8().into_raw();
    for p in bytes.chunks_exact_mut(4) {
        let a = p[3] as u32;
        let premul = |v: u8| (v as u32 * a + 127) / 255;
        let argb = (a << 24) | (premul(p[0]) << 16) | (premul(p[1]) << 8) | premul(p[2]);
        p.copy_from_slice(&argb.to_ne_bytes());
    }
    Ok(Pixels { w, h, bytes })
}
struct Entry {
    levels: ImageLevels,
    tier: u32,
    used: u64,
}
struct Job {
    key: String,
    tier: u32,
    cancelled: Arc<AtomicBool>,
}
struct Pending {
    tier: u32,
    wanted: u32,
    cancelled: Arc<AtomicBool>,
}
fn tier_for(target: f64, interactive: bool) -> u32 {
    // Avoid a 16x pixel jump just above thumbnail size while navigating.
    // Keep the established source resolution for exports and MCP snapshots.
    if interactive && target > 128. && target <= 256. {
        return 256;
    }
    [48, 128, 512, 1024, 2048]
        .into_iter()
        .find(|&size| target <= f64::from(size))
        .unwrap_or(4096)
}
const QUEUE_LEN: usize = 256;
const QUEUE_BYTES: usize = 128 * 1024 * 1024;
fn cost(tier: u32) -> usize {
    4 * (tier as usize).pow(2)
}
struct Workers {
    tx: mpsc::SyncSender<Job>,
    rx: mpsc::Receiver<(Job, Option<Result<Pixels>>)>,
}
impl Workers {
    fn start(root: &Storage) -> Self {
        let (tx, jobs) = mpsc::sync_channel::<Job>(QUEUE_LEN);
        let jobs = Arc::new(Mutex::new(jobs));
        let (results, rx) = mpsc::sync_channel(QUEUE_LEN);
        for _ in 0..3 {
            let (jobs, results, root) = (jobs.clone(), results.clone(), root.to_owned());
            thread::spawn(move || {
                loop {
                    let job = jobs.lock().unwrap().recv();
                    let Ok(job) = job else { break };
                    // Even skipped jobs return a receipt to release their queue budget.
                    let pixels = (!job.cancelled.load(Ordering::Relaxed))
                        .then(|| load(&root, &job.key, job.tier));
                    if results.send((job, pixels)).is_err() {
                        break;
                    }
                }
            });
        }
        Self { tx, rx }
    }
}
#[derive(Default)]
pub struct Cache {
    entries: HashMap<String, Entry>,
    pending: HashMap<String, Pending>,
    queued_bytes: usize,
    failed: HashSet<String>,
    workers: Option<Workers>,
    clock: u64,
    bytes: usize,
}
impl Cache {
    pub fn background(&mut self, root: &Storage) {
        self.workers = Some(Workers::start(root))
    }
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    #[cfg(test)]
    pub fn resident_tier(&self, key: &str) -> u32 {
        self.entries.get(key).map_or(0, |entry| entry.tier)
    }
    fn insert(&mut self, key: String, tier: u32, img: Result<Pixels>) {
        let img = match img.and_then(Pixels::surface) {
            Ok(i) => i,
            Err(_) => {
                self.failed.insert(key);
                return;
            }
        };
        self.clock += 1;
        let levels = ImageLevels::new(img);
        self.bytes += levels.bytes();
        if let Some(old) = self.entries.insert(
            key,
            Entry {
                levels,
                tier,
                used: self.clock,
            },
        ) {
            self.bytes -= old.levels.bytes()
        }
        self.trim();
    }
    pub fn trim(&mut self) {
        if self.bytes <= BUDGET {
            return;
        }
        let mut order: Vec<_> = self
            .entries
            .iter()
            .map(|(k, e)| (e.used, k.clone()))
            .collect();
        order.sort_unstable();
        for (_, k) in order {
            if self.bytes <= BUDGET * 3 / 4 {
                break;
            }
            if let Some(e) = self.entries.remove(&k) {
                self.bytes -= e.levels.bytes()
            }
        }
    }
    pub fn pump(&mut self) -> bool {
        let start = Instant::now();
        let mut changed = false;
        while let Some((job, img)) = self
            .workers
            .as_ref()
            .and_then(|pool| pool.rx.try_recv().ok())
        {
            self.pending.remove(&job.key);
            self.queued_bytes -= cost(job.tier);
            if let Some(img) = img
                && !job.cancelled.load(Ordering::Relaxed)
                && self.entries.get(&job.key).is_none_or(|e| e.tier < job.tier)
            {
                self.insert(job.key, job.tier, img);
            }
            changed = true;
            if start.elapsed().as_millis() >= 3 {
                break;
            }
        }
        changed
    }
    /// Called after all canvas layers (including the crop overlay) have requested
    /// their images. Sampling a pixel or exporting must never cancel a canvas job.
    pub fn finish_frame(&mut self) {
        for job in self.pending.values_mut() {
            let wanted = std::mem::take(&mut job.wanted);
            if wanted == 0 || (job.tier > 128 && job.tier > wanted) {
                job.cancelled.store(true, Ordering::Relaxed);
            }
        }
    }

    fn request(&mut self, key: &str, wanted: u32, cold: bool) {
        let Some(pool) = &self.workers else { return };
        if let Some(job) = self.pending.get_mut(key) {
            // Several placements can share one asset at different sizes.
            job.wanted = job.wanted.max(wanted);
            return;
        }
        // Read the small embedded preview before decoding an original. The next
        // repaint upgrades it if the reference is still visible at this zoom.
        let tier = if cold { wanted.min(128) } else { wanted };
        if self.pending.len() >= QUEUE_LEN || self.queued_bytes + cost(tier) > QUEUE_BYTES {
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let job = Job {
            key: key.into(),
            tier,
            cancelled: cancelled.clone(),
        };
        if pool.tx.try_send(job).is_ok() {
            self.queued_bytes += cost(tier);
            self.pending.insert(
                key.into(),
                Pending {
                    tier,
                    wanted,
                    cancelled,
                },
            );
        }
    }

    pub fn loading(&self) -> bool {
        self.pending
            .values()
            .any(|job| !job.cancelled.load(Ordering::Relaxed))
    }
    pub fn settled(&self) -> bool {
        self.pending.is_empty() && self.failed.is_empty()
    }
    pub fn failed(&self, key: &str) -> bool {
        self.failed.contains(key)
    }
    pub fn get(
        &mut self,
        root: &Storage,
        key: &str,
        target: f64,
        ui: bool,
    ) -> Option<&ImageSurface> {
        let tier = tier_for(target, ui);
        let resident = self.entries.get(key).map_or(0, |e| e.tier);
        if resident < tier && !self.failed.contains(key) {
            if ui && self.workers.is_some() {
                self.request(key, tier, resident == 0);
            } else {
                self.insert(key.into(), tier, load(root, key, tier))
            }
        }
        self.clock += 1;
        let entry = self.entries.get_mut(key)?;
        entry.used = self.clock;
        let old = entry.levels.bytes();
        let index = entry.levels.prepare(target);
        self.bytes += entry.levels.bytes() - old;
        Some(entry.levels.at(index))
    }
}

#[cfg(test)]
mod tests;
