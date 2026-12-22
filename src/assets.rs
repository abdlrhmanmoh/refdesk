//! Original files stay portable. Only decoded pixels and disposable thumbnails
//! are cached, as Cairo surfaces or GTK textures depending on how the board is
//! drawn. Workers never touch GTK widgets, textures or Cairo surfaces.
use crate::{
    archive::Storage,
    board::*,
    render::{ImageLevels, halve, oversized},
};
use anyhow::{Context as _, Result, ensure};
use cairo::{Format, ImageSurface};
use gtk::{gdk, glib, prelude::*};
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
    fn texture(self) -> gdk::Texture {
        texture(self.w, self.h, glib::Bytes::from_owned(self.bytes))
    }
}
/// Wrap tightly packed Cairo ARGB32 pixels without copying them.
fn texture(w: i32, h: i32, bytes: glib::Bytes) -> gdk::Texture {
    let format = if cfg!(target_endian = "little") {
        gdk::MemoryFormat::B8g8r8a8Premultiplied
    } else {
        gdk::MemoryFormat::A8r8g8b8Premultiplied
    };
    gdk::MemoryTexture::new(w, h, format, &bytes, w as usize * 4).upcast()
}
/// A Cairo copy of pixels that were decoded for GTK.
pub fn surface(t: &gdk::Texture) -> Result<ImageSurface> {
    let (w, h) = (t.width(), t.height());
    let mut bytes = vec![0; 4 * w as usize * h as usize];
    t.download(&mut bytes, 4 * w as usize);
    Pixels { w, h, bytes }.surface()
}
/// Hand a finished drawing to GTK. Fails only if something still draws on it.
pub fn upload(surface: ImageSurface) -> Result<gdk::Texture> {
    let (w, h) = (surface.width(), surface.height());
    let bytes = glib::Bytes::from_owned(surface.take_data()?);
    Ok(texture(w, h, bytes))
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
/// Pixels live in one form at a time, except while the color picker needs
/// Cairo to read an image that GTK is drawing.
struct Entry {
    levels: Option<ImageLevels>,
    /// The same halved sizes as `levels`. GTK could filter one texture for every
    /// zoom, but some of its renderers then rebuild the mipmaps on every frame.
    textures: Vec<gdk::Texture>,
    tier: u32,
    used: u64,
}
impl Entry {
    fn bytes(&self) -> usize {
        self.levels.as_ref().map_or(0, ImageLevels::bytes)
            + self
                .textures
                .iter()
                .map(|t| 4 * t.width() as usize * t.height() as usize)
                .sum::<usize>()
    }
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
/// GTK uploads new textures while drawing the next frame. Spread them out.
const UPLOAD_BYTES: usize = 16 * 1024 * 1024;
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
    /// Decode straight to textures. Drawing with Cairo still works, but copies.
    pub gpu: bool,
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
        let img = img.and_then(|pixels| {
            Ok(if self.gpu {
                (None, vec![pixels.texture()])
            } else {
                (Some(ImageLevels::new(pixels.surface()?)), vec![])
            })
        });
        let Ok((levels, textures)) = img else {
            self.failed.insert(key);
            return;
        };
        self.clock += 1;
        let entry = Entry {
            levels,
            textures,
            tier,
            used: self.clock,
        };
        self.bytes += entry.bytes();
        if let Some(old) = self.entries.insert(key, entry) {
            self.bytes -= old.bytes()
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
                self.bytes -= e.bytes()
            }
        }
    }
    pub fn pump(&mut self) -> bool {
        let start = Instant::now();
        let mut changed = false;
        let mut uploads = 0;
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
                if let (true, Ok(pixels)) = (self.gpu, &img) {
                    uploads += pixels.bytes.len();
                }
                self.insert(job.key, job.tier, img);
            }
            changed = true;
            if start.elapsed().as_millis() >= 3 || uploads >= UPLOAD_BYTES {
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
    pub fn waiting(&self) -> bool {
        !self.pending.is_empty()
    }
    pub fn settled(&self) -> bool {
        self.pending.is_empty() && self.failed.is_empty()
    }
    pub fn failed(&self, key: &str) -> bool {
        self.failed.contains(key)
    }
    /// Ask for enough detail, then return whatever is resident now.
    fn fetch(&mut self, root: &Storage, key: &str, target: f64, ui: bool) -> Option<&mut Entry> {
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
        Some(entry)
    }
    pub fn get(
        &mut self,
        root: &Storage,
        key: &str,
        target: f64,
        ui: bool,
    ) -> Option<&ImageSurface> {
        let gpu = self.gpu;
        let entry = self.fetch(root, key, target, ui)?;
        let old = entry.bytes();
        if let (None, Some(full)) = (&entry.levels, entry.textures.first()) {
            entry.levels = Some(ImageLevels::new(surface(full).ok()?));
        }
        if !gpu {
            entry.textures.clear();
        }
        let index = entry.levels.as_mut()?.prepare(target);
        let new = entry.bytes();
        self.bytes = self.bytes + new - old;
        Some(self.entries.get(key)?.levels.as_ref()?.at(index))
    }
    /// For the GTK renderer, which uploads the texture and keeps that copy in
    /// video memory until the texture is dropped or has gone unused for a while.
    pub fn texture(&mut self, root: &Storage, key: &str, target: f64) -> Option<gdk::Texture> {
        let entry = self.fetch(root, key, target, true)?;
        let old = entry.bytes();
        if let Some(levels) = entry.levels.take()
            && entry.textures.is_empty()
        {
            entry.textures.extend(upload(levels.into_full()).ok());
        }
        let mut level = 0;
        while let Some(t) = entry.textures.get(level)
            && oversized(t.width(), t.height(), target)
        {
            if level + 1 == entry.textures.len() {
                let half = surface(t).and_then(|full| upload(halve(&full)?));
                let Ok(half) = half else { break };
                entry.textures.push(half);
            }
            level += 1;
        }
        let (new, texture) = (entry.bytes(), entry.textures.get(level).cloned());
        self.bytes = self.bytes + new - old;
        texture
    }
}

#[cfg(test)]
mod tests;
