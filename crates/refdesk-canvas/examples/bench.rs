//! Frame costs offscreen: `cargo run --release -p refdesk-canvas --example bench`.
#[path = "../tests/common/mod.rs"]
mod common;

use anyhow::Result;
use common::*;
use image::{Rgb, RgbImage, imageops};
use refdesk_canvas::{Frame, Options};
use refdesk_core::{AssetKind, Assets, Item, Shape, View, bounds};
use std::{
    collections::HashMap,
    io::Cursor,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const FRAMES: usize = 200;

struct Random(u64);
impl Random {
    fn next(&mut self, n: f64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % (n as u64).max(1)) as f64
    }
}

/// Every image has its own file name but one of 16 contents.
struct Pool {
    originals: Vec<Vec<u8>>,
    thumbs: Vec<Vec<u8>>,
}
impl Pool {
    fn pick(key: &str) -> usize {
        key.bytes().map(usize::from).sum::<usize>() % 16
    }
    fn new() -> Self {
        let images: Vec<_> = (0..16).map(|n| photo(n, 800, 600)).collect();
        Self {
            thumbs: images
                .iter()
                .map(|i| jpeg(&imageops::thumbnail(i, 128, 96)))
                .collect(),
            originals: images.iter().map(jpeg).collect(),
        }
    }
}
impl Assets for Pool {
    fn bytes(&self, _: AssetKind, key: &str) -> Result<Vec<u8>> {
        Ok(self.originals[Self::pick(key)].clone())
    }
    fn thumb(&self, key: &str) -> Option<Vec<u8>> {
        Some(self.thumbs[Self::pick(key)].clone())
    }
}

/// Smooth color with grain, so that JPEG sizes are like a photograph's.
fn photo(seed: u32, w: u32, h: u32) -> RgbImage {
    let mut random = Random(u64::from(seed) * 2654435761 + 1);
    RgbImage::from_fn(w, h, |x, y| {
        let grain = random.next(24.) as u32;
        Rgb([
            ((x * 200 / w + seed * 37 + grain) % 256) as u8,
            ((y * 200 / h + seed * 91 + grain) % 256) as u8,
            (((x + y) * 100 / (w + h) + seed * 13 + grain) % 256) as u8,
        ])
    })
}
fn jpeg(image: &RgbImage) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

/// 40% images, 30% strokes, 15% notes, 10% frames, 5% arrows on a loose grid.
fn board(count: usize) -> Vec<Item> {
    let mut random = Random(99);
    let columns = (count as f64 * 1.6).sqrt().ceil() as usize;
    (0..count)
        .map(|n| {
            let id = n as u64 + 1;
            let x = (n % columns) as f64 * 130. + random.next(40.);
            let y = (n / columns) as f64 * 130. + random.next(40.);
            match n * 7 % 20 {
                0..8 => picture(id, &format!("{n}.jpg"), [x, y, 120., 90.]),
                8..14 => {
                    let mut p = vec![[x, y]];
                    let mut heading: f64 = random.next(6.);
                    for _ in 0..10 + random.next(60.) as usize {
                        heading += (random.next(100.) - 50.) / 200.;
                        let last = p[p.len() - 1];
                        p.push([last[0] + 3. * heading.cos(), last[1] + 3. * heading.sin()]);
                    }
                    let mut s = stroke(id, &p, "#ff855e", 2. + random.next(5.));
                    // Some highlighter strokes, which need the coverage mask.
                    if n % 60 == 2 {
                        s.opacity = 0.4;
                    }
                    s
                }
                14..17 => note(id, &format!("note {n}"), [x, y, 110., 50.], "#ffe4a1"),
                17..19 => rect(id, [x, y, 100., 80.], "#3399ff", 3.),
                _ => {
                    let points = [[x, y], [x + 90., y + 40.]];
                    Item::path(id, Shape::Arrow { points }, "#22cc66", 3.)
                }
            }
        })
        .collect()
}

struct Timing {
    query: Option<wgpu::QuerySet>,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
}
impl Timing {
    fn new(gpu: &Gpu) -> Self {
        let wanted =
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        let query = gpu.device.features().contains(wanted).then(|| {
            gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: None,
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            })
        });
        let buffer = |usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            query,
            resolve: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            read: buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
        }
    }
}

/// One frame: CPU time of prepare and paint, and GPU time, in milliseconds.
fn measure(
    h: &mut Harness,
    timing: &Timing,
    target: &wgpu::TextureView,
    frame: &Frame,
) -> [f64; 2] {
    let start = Instant::now();
    let mut encoder = h.gpu.device.create_command_encoder(&Default::default());
    if let Some(q) = &timing.query {
        encoder.write_timestamp(q, 0);
    }
    h.canvas.render(&mut encoder, target, frame);
    if let Some(q) = &timing.query {
        encoder.write_timestamp(q, 1);
        encoder.resolve_query_set(q, 0..2, &timing.resolve, 0);
        encoder.copy_buffer_to_buffer(&timing.resolve, 0, &timing.read, 0, 16);
    }
    let commands = encoder.finish();
    let cpu = start.elapsed().as_secs_f64() * 1e3;
    let submitted = Instant::now();
    h.gpu.queue.submit([commands]);
    h.gpu
        .device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mut gpu = submitted.elapsed().as_secs_f64() * 1e3;
    if timing.query.is_some() {
        timing.read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        h.gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let data = timing.read.slice(..).get_mapped_range().unwrap();
        let t: &[u64] = bytemuck::cast_slice(&data);
        gpu = (t[1].saturating_sub(t[0])) as f64 * f64::from(h.gpu.queue.get_timestamp_period())
            / 1e6;
        drop(data);
        timing.read.unmap();
    }
    [cpu, gpu]
}

fn percentiles(mut v: Vec<f64>) -> (f64, f64) {
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2], v[(v.len() * 95 / 100).min(v.len() - 1)])
}
fn report(name: &str, samples: &[[f64; 2]], extra: &str) {
    let (a, b) = percentiles(samples.iter().map(|s| s[0]).collect());
    let (c, d) = percentiles(samples.iter().map(|s| s[1]).collect());
    println!("  {name:22} cpu {a:6.3} / {b:6.3}   gpu {c:6.3} / {d:6.3}  {extra}");
}

fn harness(gpu: &Gpu, assets: Arc<dyn Assets>) -> Harness {
    let options = Options {
        notes: test_notes(),
        ..Options::default()
    };
    Harness::new(gpu.clone(), assets, options, FORMAT)
}

fn boards(gpu: &Gpu, timing: &Timing) {
    let pool: Arc<dyn Assets> = Arc::new(Pool::new());
    for size in [[1920u32, 1080], [3840, 2160]] {
        for count in [1000, 5000, 20000] {
            let items = Arc::new(board(count));
            let all = bounds(items.iter().map(|i| i.ink_bounds())).unwrap();
            let screen = size.map(f64::from);
            let overview = View::fit(all, screen, 10.);
            let near = View {
                center: overview.center,
                zoom: 1.5,
            };
            println!("{count} items at {}x{}", size[0], size[1]);
            for (name, view) in [("overview", overview), ("close", near)] {
                let mut h = harness(gpu, pool.clone());
                let target = h.target(size, FORMAT);
                let target_view = target.create_view(&Default::default());
                let start = Instant::now();
                h.canvas.set_items(&items);
                let built = start.elapsed().as_secs_f64() * 1e3;
                let mut frame = Frame::new(view, size, 1.);
                frame.background = Some("#181a1f");
                frame.grid = true;
                h.settle(&target, &frame);
                let loaded = start.elapsed().as_secs_f64() * 1e3;
                let s = h.canvas.stats();
                let note = format!(
                    "({} instances, {} draws, {} masks, {:.0} MiB; set_items {built:.1} ms, complete {loaded:.0} ms)",
                    s.instances,
                    s.draws,
                    s.masks,
                    s.texture_bytes as f64 / f64::from(1 << 20),
                );
                let still: Vec<_> = (0..FRAMES)
                    .map(|_| measure(&mut h, timing, &target_view, &frame))
                    .collect();
                report(&format!("{name} still"), &still, &note);
                let pan: Vec<_> = (0..FRAMES)
                    .map(|n| {
                        let step = if n < FRAMES / 2 { 7. } else { -7. };
                        frame.view.center[0] += step / view.zoom;
                        frame.view.center[1] += step / 2. / view.zoom;
                        measure(&mut h, timing, &target_view, &frame)
                    })
                    .collect();
                report(&format!("{name} pan"), &pan, "");
                let zoom: Vec<_> = (0..FRAMES)
                    .map(|n| {
                        frame.view.zoom *= if n < FRAMES / 2 { 1.01 } else { 1. / 1.01 };
                        measure(&mut h, timing, &target_view, &frame)
                    })
                    .collect();
                report(&format!("{name} zoom"), &zoom, "");

                h.settle(&target, &frame);
                let mut list = items.to_vec();
                let edit: Vec<_> = (0..FRAMES)
                    .map(|n| {
                        let k = list.len() / 2 + n % 40;
                        list[k].bounds[0] += 1.;
                        if let Shape::Stroke { points, .. } = &mut list[k].shape {
                            points.iter_mut().for_each(|p| p[0] += 1.);
                        }
                        let next = Arc::new(list.clone());
                        let start = Instant::now();
                        h.canvas.set_items(&next);
                        let set = start.elapsed().as_secs_f64() * 1e3;
                        let [cpu, gpu] = measure(&mut h, timing, &target_view, &frame);
                        [set + cpu, gpu]
                    })
                    .collect();
                report(&format!("{name} one edit"), &edit, "(set_items + frame)");

                h.canvas.set_items(&items);
                h.settle(&target, &frame);
                let chosen: Vec<usize> = (0..500.min(count))
                    .map(|n| n * (count / 500).max(1))
                    .collect();
                let mut moved: HashMap<u64, Item> = HashMap::new();
                let drag: Vec<_> = (0..FRAMES)
                    .map(|_| {
                        for &k in &chosen {
                            let item = moved.entry(items[k].id).or_insert_with(|| items[k].clone());
                            let [x, y, ..] = item.bounds;
                            item.transform(x + 1., y, 1.);
                        }
                        let mut dragging = frame;
                        dragging.moved = Some(&moved);
                        measure(&mut h, timing, &target_view, &dragging)
                    })
                    .collect();
                report(&format!("{name} drag 500"), &drag, "");
            }
        }
    }
}

struct Folder(PathBuf);
impl Assets for Folder {
    fn bytes(&self, _: AssetKind, key: &str) -> Result<Vec<u8>> {
        Ok(std::fs::read(self.0.join(key))?)
    }
    fn thumb(&self, key: &str) -> Option<Vec<u8>> {
        std::fs::read(self.0.join(format!("thumb-{key}"))).ok()
    }
}

fn photos(gpu: &Gpu) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let start = Instant::now();
    std::thread::scope(|scope| {
        for t in 0..16 {
            let dir = dir.path();
            scope.spawn(move || {
                for n in (t..200).step_by(16) {
                    let image = photo(n, 3000, 2000);
                    std::fs::write(dir.join(format!("{n}.jpg")), jpeg(&image)).unwrap();
                    let small = imageops::thumbnail(&image, 128, 85);
                    std::fs::write(dir.join(format!("thumb-{n}.jpg")), jpeg(&small)).unwrap();
                }
            });
        }
    });
    println!(
        "200 photos of 3000x2000 (made in {:.1} s), {} decoding threads",
        start.elapsed().as_secs_f64(),
        Options::default().workers
    );
    let items: Vec<Item> = (0..200u32)
        .map(|n| {
            let (x, y) = (f64::from(n % 20), f64::from(n / 20));
            picture(
                u64::from(n) + 1,
                &format!("{n}.jpg"),
                [x * 310., y * 210., 300., 200.],
            )
        })
        .collect();
    let items = Arc::new(items);
    let assets: Arc<dyn Assets> = Arc::new(Folder(dir.path().into()));
    for size in [[1920u32, 1080], [3840, 2160]] {
        let all = bounds(items.iter().map(|i| i.bounds)).unwrap();
        let mut h = harness(gpu, assets.clone());
        let target = h.target(size, FORMAT);
        let view = target.create_view(&Default::default());
        let frame = Frame::new(View::fit(all, size.map(f64::from), 10.), size, 1.);
        let start = Instant::now();
        h.canvas.set_items(&items);
        let (mut previews, mut worst, mut frames) = (None, 0f64, 0);
        loop {
            let begun = Instant::now();
            let mut encoder = h.gpu.device.create_command_encoder(&Default::default());
            h.canvas.render(&mut encoder, &view, &frame);
            h.gpu.queue.submit([encoder.finish()]);
            worst = worst.max(begun.elapsed().as_secs_f64() * 1e3);
            frames += 1;
            if previews.is_none() && h.canvas.stats().resident == 200 {
                previews = Some(start.elapsed());
            }
            if !h.canvas.busy() && !h.canvas.needs_repaint() {
                break;
            }
            // A display's frame interval.
            std::thread::sleep(Duration::from_micros(16_667).saturating_sub(begun.elapsed()));
        }
        h.gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        let s = h.canvas.stats();
        println!(
            "  {}x{}: all previews {:.0} ms, complete {:.0} ms ({frames} frames, worst cpu {worst:.1} ms, {:.0} MiB, {} draws)",
            size[0],
            size[1],
            previews.unwrap_or_default().as_secs_f64() * 1e3,
            start.elapsed().as_secs_f64() * 1e3,
            s.texture_bytes as f64 / f64::from(1 << 20),
            s.draws,
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    let wanted = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
    let Some(gpu) = try_gpu(wanted) else {
        println!("no GPU adapter");
        return Ok(());
    };
    println!(
        "{} ({:?}); milliseconds, median / p95 of {FRAMES} frames",
        gpu.info.name, gpu.info.backend
    );
    let timing = Timing::new(&gpu);
    photos(&gpu)?;
    boards(&gpu, &timing);
    Ok(())
}
