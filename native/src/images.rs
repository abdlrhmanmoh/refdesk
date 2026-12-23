//! Decode off the event loop. Only a few requests can be outstanding: panning
//! to another part of a large project must not leave thousands of stale jobs.
use crate::gpu::Canvas;
use anyhow::Result;
use eframe::{egui, egui_wgpu, wgpu};
use refdesk_core::{PackedBoard, decode};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, mpsc},
    thread,
};

const BUDGET: usize = 256 << 20;
const IN_FLIGHT: usize = 3;

struct Job {
    key: String,
    tier: u32,
}
struct Pixels {
    size: [u32; 2],
    bytes: Vec<u8>,
}
struct Texture {
    tier: u32,
    binding: wgpu::BindGroup,
}

fn load(board: Option<&PackedBoard>, job: &Job) -> Result<Pixels> {
    let image = if let Some(board) = board {
        let thumb = (job.tier <= 128).then(|| board.thumb(&job.key)).flatten();
        match thumb.and_then(|bytes| decode(&bytes).ok()) {
            Some(image) => image,
            None => decode(&board.image(&job.key)?)?,
        }
    } else {
        decode(include_bytes!("../../examples/camera.png"))?
    };
    let scaled = if image.width().max(image.height()) > job.tier {
        image.thumbnail(job.tier, job.tier)
    } else {
        image
    };
    Ok(Pixels {
        size: [scaled.width(), scaled.height()],
        bytes: scaled.into_rgba8().into_raw(),
    })
}

pub struct Images {
    requests: mpsc::Sender<Job>,
    results: mpsc::Receiver<(Job, Result<Pixels>)>,
    loading: HashSet<String>,
    failed: HashSet<String>,
    ready: HashMap<String, Texture>,
}

/// Bound resident RGBA storage even if every visible image is square.
fn ceiling(count: usize, device_limit: u32) -> u32 {
    let mut tier = 4096.min(device_limit);
    while tier > 1 && 4 * (tier as usize).pow(2) > BUDGET / count.max(1) {
        tier /= 2;
    }
    tier
}

impl Images {
    pub fn new(board: Option<Arc<PackedBoard>>, ctx: egui::Context) -> Self {
        let (requests, jobs) = mpsc::channel();
        let (tx, results) = mpsc::channel();
        thread::spawn(move || {
            for job in jobs {
                let result = load(board.as_deref(), &job);
                if tx.send((job, result)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            requests,
            results,
            loading: HashSet::new(),
            failed: HashSet::new(),
            ready: HashMap::new(),
        }
    }

    pub fn get(&self, key: &str) -> Option<&wgpu::BindGroup> {
        self.ready.get(key).map(|entry| &entry.binding)
    }
    pub fn failed(&self, key: &str) -> bool {
        self.failed.contains(key)
    }
    pub fn loading(&self) -> bool {
        !self.loading.is_empty()
    }

    pub fn update(
        &mut self,
        wanted: &HashMap<&str, u32>,
        canvas: &Canvas,
        rs: &egui_wgpu::RenderState,
    ) {
        let cap = ceiling(wanted.len(), rs.device.limits().max_texture_dimension_2d);
        self.ready
            .retain(|key, tex| wanted.contains_key(key.as_str()) && tex.tier <= cap);
        while let Ok((job, result)) = self.results.try_recv() {
            self.loading.remove(&job.key);
            if !wanted.contains_key(job.key.as_str()) || job.tier > cap {
                continue;
            }
            match result {
                Ok(pixels) => {
                    let binding = canvas.upload(rs, pixels.size, &pixels.bytes);
                    self.ready.insert(
                        job.key,
                        Texture {
                            tier: job.tier,
                            binding,
                        },
                    );
                }
                Err(error) => {
                    eprintln!("{}: {error:#}", job.key);
                    self.failed.insert(job.key);
                }
            }
        }
        // Give every visible asset a preview before upgrading to sharper levels.
        for preview in [true, false] {
            for (&key, &pixels) in wanted {
                if self.loading.len() >= IN_FLIGHT {
                    return;
                }
                if self.failed(key) || self.loading.contains(key) {
                    continue;
                }
                let tier = if preview {
                    cap.min(128)
                } else {
                    pixels.clamp(1, cap).next_power_of_two().min(cap)
                };
                if self.ready.get(key).is_some_and(|tex| tex.tier >= tier) {
                    continue;
                }
                if self
                    .requests
                    .send(Job {
                        key: key.into(),
                        tier,
                    })
                    .is_ok()
                {
                    self.loading.insert(key.into());
                }
            }
        }
    }
}

#[test]
fn preview_budget_accounts_for_visible_images() {
    assert_eq!(ceiling(1, 8192), 4096);
    assert_eq!(ceiling(1, 2048), 2048);
    for count in [2, 64, 5000, 20000] {
        let side = ceiling(count, 8192) as usize;
        assert!(side.is_power_of_two() && count * side * side * 4 <= BUDGET);
    }
}
