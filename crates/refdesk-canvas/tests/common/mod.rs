//! Offscreen rendering for tests and benchmarks: no window, no surface.
#![allow(dead_code)]
use anyhow::{Context as _, Result};
use image::{Rgba, RgbaImage};
use refdesk_canvas::{Canvas, Frame, Options};
use refdesk_core::{AssetKind, Assets, Item, Picture, Rect, Shape, View};
use std::{
    collections::HashMap,
    io::Cursor,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[derive(Clone)]
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
}

pub fn try_gpu(features: wgpu::Features) -> Option<Gpu> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: adapter.features() & features,
        // What eframe asks for.
        required_limits: wgpu::Limits {
            max_texture_dimension_2d: 8192,
            ..wgpu::Limits::default()
        },
        ..Default::default()
    }))
    .ok()?;
    Some(Gpu {
        device,
        queue,
        info: adapter.get_info(),
    })
}
/// None, with a message, on a computer without a usable adapter.
pub fn gpu() -> Option<Gpu> {
    static GPU: std::sync::OnceLock<Option<Gpu>> = std::sync::OnceLock::new();
    let gpu = GPU.get_or_init(|| try_gpu(wgpu::Features::empty())).clone();
    if gpu.is_none() {
        eprintln!("skipped: no GPU adapter");
    }
    gpu
}

/// Files in memory, with a count of what was read.
#[derive(Default)]
pub struct Files {
    pub files: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    pub thumbs: HashMap<String, Arc<Vec<u8>>>,
    pub posters: HashMap<u64, Vec<u8>>,
    pub reads: AtomicUsize,
}
impl Files {
    pub fn add(&self, key: &str, image: &RgbaImage) {
        self.files
            .lock()
            .unwrap()
            .insert(key.into(), Arc::new(png(image)));
    }
}
impl Assets for Files {
    fn bytes(&self, _: AssetKind, key: &str) -> Result<Vec<u8>> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        let files = self.files.lock().unwrap();
        Ok(files.get(key).context("no such file")?.to_vec())
    }
    fn thumb(&self, key: &str) -> Option<Vec<u8>> {
        self.thumbs.get(key).map(|t| t.to_vec())
    }
    fn poster(&self, item: &Item, _: u32) -> Option<Vec<u8>> {
        self.posters.get(&item.id).cloned()
    }
}
pub fn png(image: &RgbaImage) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}
pub fn solid(color: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(64, 64, Rgba(color))
}

pub fn picture(id: u64, asset: &str, bounds: Rect) -> Item {
    let p = Picture {
        asset: asset.into(),
        ..Picture::default()
    };
    Item::new(id, Shape::Image(p), bounds, "#ffffff", 1.)
}
pub fn stroke(id: u64, points: &[[f64; 2]], color: &str, size: f64) -> Item {
    let shape = Shape::Stroke {
        points: points.to_vec(),
        pressure: vec![],
    };
    Item::path(id, shape, color, size)
}
pub fn rect(id: u64, bounds: Rect, color: &str, size: f64) -> Item {
    Item::new(id, Shape::Rect, bounds, color, size)
}
pub fn note(id: u64, text: &str, bounds: Rect, color: &str) -> Item {
    let shape = Shape::Note {
        text: text.into(),
        min_height: None,
    };
    Item::new(id, shape, bounds, color, 10.)
}

/// A view with board (0, 0) at the top left, one unit to a pixel at zoom 1.
pub fn view(size: [u32; 2], zoom: f64) -> View {
    View {
        center: size.map(|v| f64::from(v) / 2. / zoom),
        zoom,
    }
}

pub struct Harness {
    pub gpu: Gpu,
    pub canvas: Canvas,
    pub wakes: Arc<AtomicUsize>,
}

/// Stands in for the note renderer: paper with a darker left half.
pub fn test_notes() -> refdesk_canvas::NoteRenderer {
    Arc::new(|item: &Item, scale: f64| {
        let [_, _, w, h] = item.bounds;
        let px = |v: f64| (v * scale).ceil().max(1.) as u32;
        let v = u32::from_str_radix(&item.color[1..], 16)?;
        let paper = Rgba([(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]);
        Ok(RgbaImage::from_fn(px(w), px(h), |x, _| {
            if x < px(w) / 2 {
                Rgba([0, 0, 0, 255])
            } else {
                paper
            }
        }))
    })
}
pub fn options() -> Options {
    Options {
        workers: 3,
        notes: test_notes(),
        ..Options::default()
    }
}

impl Harness {
    pub fn new(
        gpu: Gpu,
        assets: Arc<dyn Assets>,
        options: Options,
        format: wgpu::TextureFormat,
    ) -> Self {
        let wakes = Arc::new(AtomicUsize::new(0));
        let count = wakes.clone();
        let canvas = Canvas::new(
            &gpu.device,
            &gpu.queue,
            format,
            assets,
            Arc::new(move || {
                count.fetch_add(1, Ordering::Relaxed);
            }),
            options,
        );
        Self { gpu, canvas, wakes }
    }

    pub fn target(&self, [width, height]: [u32; 2], format: wgpu::TextureFormat) -> wgpu::Texture {
        self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    pub fn frame(&mut self, target: &wgpu::Texture, frame: &Frame) {
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        let view = target.create_view(&Default::default());
        self.canvas.render(&mut encoder, &view, frame);
        self.gpu.queue.submit([encoder.finish()]);
        self.gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    }

    /// Frames until everything wanted has arrived.
    pub fn settle(&mut self, target: &wgpu::Texture, frame: &Frame) {
        let start = Instant::now();
        loop {
            self.frame(target, frame);
            if !self.canvas.busy() && !self.canvas.needs_repaint() {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "never settled");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn draw(&mut self, frame: &Frame) -> RgbaImage {
        let target = self.target(frame.size, FORMAT);
        self.settle(&target, frame);
        self.read(&target)
    }

    pub fn read(&self, texture: &wgpu::Texture) -> RgbaImage {
        let [w, h] = [texture.width(), texture.height()];
        let row = (4 * w).next_multiple_of(256);
        let buffer = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        self.gpu.queue.submit([encoder.finish()]);
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        self.gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let data = buffer.slice(..).get_mapped_range().unwrap();
        let pixels = data
            .chunks(row as usize)
            .flat_map(|line| &line[..4 * w as usize])
            .copied()
            .collect();
        RgbaImage::from_raw(w, h, pixels).unwrap()
    }
}

#[track_caller]
pub fn assert_pixel(image: &RgbaImage, [x, y]: [u32; 2], want: [u8; 3]) {
    let got = image.get_pixel(x, y).0;
    let close = (0..3).all(|c| got[c].abs_diff(want[c]) <= 2);
    assert!(close, "pixel {x},{y} is {got:?}, expected {want:?}");
}
/// Largest channel difference, and how many pixels differ by more than 2.
pub fn difference(a: &RgbaImage, b: &RgbaImage) -> (u8, usize) {
    assert_eq!(a.dimensions(), b.dimensions());
    let mut most = 0;
    let mut count = 0;
    for (p, q) in a.pixels().zip(b.pixels()) {
        let d = (0..4).map(|c| p[c].abs_diff(q[c])).max().unwrap();
        most = most.max(d);
        count += usize::from(d > 2);
    }
    (most, count)
}
