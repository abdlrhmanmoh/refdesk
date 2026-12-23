//! Which pictures are on the GPU, at what size, and which to ask for or drop.
//! One "source" per file, note text or poster, shared by all items showing it.
use crate::{
    atlas::{self, Slot, Slots},
    instance::{self, Shown, Tex},
    loader::{Data, Done, Job, Pixels, THUMB},
};
use std::collections::{HashMap, HashSet};

const MIN_TIER: u32 = atlas::MIN_SLOT;
const MAX_TIER: u32 = 4096;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A hash of what a picture is made from, so that looking one up allocates nothing.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Key(pub u64);

enum Resident {
    Slot(Slot, [u32; 2]),
    Large {
        bind: wgpu::BindGroup,
        size: [u32; 2],
        levels: u32,
        bytes: usize,
    },
}

pub(crate) struct Source {
    key: Key,
    data: Data,
    serial: u64,
    resident: Option<Resident>,
    tier: u32,
    scale: f64,
    complete: bool,
    /// Queued or being worked on. One request at a time.
    asked: bool,
    pub failed: bool,
    /// There is no poster for it, or it did not fit in the budget.
    nothing: bool,
    /// Changes whenever what it shows changes.
    pub version: u32,
    /// The last scan that saw it on screen.
    used: u64,
    /// Longer edge on screen in pixels, or for notes pixels per board unit.
    want: f64,
}

/// Longest edge worth keeping for this many pixels on screen.
pub(crate) fn tier_for(pixels: f64) -> u32 {
    (pixels.ceil().clamp(1., f64::from(MAX_TIER)) as u32)
        .next_power_of_two()
        .max(MIN_TIER)
}
/// Video memory for a square picture of this tier, mips included.
fn tier_bytes(tier: u32) -> usize {
    4 * tier as usize * tier as usize * 4 / 3
}
/// The largest tier at which everything on screen still fits in `budget`.
pub(crate) fn tier_cap(tiers: impl Iterator<Item = u32>, budget: usize) -> u32 {
    const STEPS: usize = (MAX_TIER.ilog2() - MIN_TIER.ilog2()) as usize + 1;
    let mut count = [0usize; STEPS];
    for t in tiers {
        count[(t.clamp(MIN_TIER, MAX_TIER).ilog2() - MIN_TIER.ilog2()) as usize] += 1;
    }
    let cost = |cap: usize| {
        (0..STEPS)
            .map(|n| count[n] * tier_bytes(MIN_TIER << n.min(cap)))
            .sum::<usize>()
    };
    let mut cap = STEPS - 1;
    while cap > 0 && cost(cap) > budget {
        cap -= 1;
    }
    MIN_TIER << cap
}

struct Atlas {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    layers: u32,
    /// 0 while the texture is only a stand-in for an empty atlas.
    size: u32,
}

pub(crate) struct Store {
    device: wgpu::Device,
    queue: wgpu::Queue,
    external: wgpu::BindGroupLayout,
    sources: Vec<Option<Source>>,
    free: Vec<u32>,
    by_key: HashMap<Key, u32>,
    serial: u64,
    slots: Slots,
    atlas: Atlas,
    /// The atlas view was replaced; bind groups holding it are stale.
    pub atlas_changed: bool,
    large_bytes: usize,
    budget: usize,
    /// Count of visibility scans, the clock for dropping the least recently seen.
    scan: u64,
    visible: Vec<u32>,
    /// Off-screen resident sources, most recently seen first; built when needed.
    victims: Option<Vec<u32>>,
    cap: u32,
    /// Something's picture changed, so instances have to be refreshed.
    pub changed: bool,
}

impl Store {
    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        external: wgpu::BindGroupLayout,
        budget: usize,
    ) -> Self {
        let atlas = atlas_texture(&device, 0, 2);
        let limit = device.limits().max_texture_dimension_2d;
        // Small budgets need small layers, or two of them would not fit.
        let size = [2048, 1024]
            .into_iter()
            .find(|&s| s <= limit && 4 * atlas::layer_bytes(s) <= budget)
            .unwrap_or(atlas::MAX_SLOT);
        Self {
            device,
            queue,
            external,
            sources: vec![],
            free: vec![],
            by_key: HashMap::new(),
            serial: 0,
            slots: Slots::new(size),
            atlas,
            atlas_changed: true,
            large_bytes: 0,
            budget,
            scan: 1,
            visible: vec![],
            victims: None,
            cap: MAX_TIER,
            changed: false,
        }
    }
    pub fn atlas_view(&self) -> &wgpu::TextureView {
        &self.atlas.view
    }
    fn atlas_bytes(&self) -> usize {
        if self.atlas.size == 0 {
            0
        } else {
            self.atlas.layers as usize * atlas::layer_bytes(self.atlas.size)
        }
    }
    pub fn bytes(&self) -> usize {
        self.atlas_bytes() + self.large_bytes
    }
    pub fn atlas_layers(&self) -> u32 {
        if self.atlas.size == 0 {
            0
        } else {
            self.atlas.layers
        }
    }
    /// (resident, resident in a texture of their own, failed)
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut n = (0, 0, 0);
        for s in self.sources.iter().flatten() {
            n.0 += usize::from(s.resident.is_some());
            n.1 += usize::from(matches!(s.resident, Some(Resident::Large { .. })));
            n.2 += usize::from(s.failed);
        }
        n
    }

    pub fn source(&mut self, key: Key, data: impl FnOnce() -> Data) -> u32 {
        if let Some(&id) = self.by_key.get(&key) {
            return id;
        }
        self.serial += 1;
        let source = Source {
            key,
            data: data(),
            serial: self.serial,
            resident: None,
            tier: 0,
            scale: 0.,
            complete: false,
            asked: false,
            failed: false,
            nothing: false,
            version: 0,
            used: 0,
            want: 0.,
        };
        let id = match self.free.pop() {
            Some(id) => {
                self.sources[id as usize] = Some(source);
                id
            }
            None => {
                self.sources.push(Some(source));
                self.sources.len() as u32 - 1
            }
        };
        self.by_key.insert(key, id);
        id
    }
    pub fn get(&self, id: u32) -> &Source {
        self.sources[id as usize]
            .as_ref()
            .expect("a referenced source")
    }
    fn get_mut(&mut self, id: u32) -> &mut Source {
        self.sources[id as usize]
            .as_mut()
            .expect("a referenced source")
    }
    /// Forget sources that no item refers to and that hold nothing. Failures are
    /// remembered.
    pub fn sweep(&mut self, referenced: &HashSet<u32>) {
        for (id, slot) in self.sources.iter_mut().enumerate() {
            if let Some(s) = slot
                && s.resident.is_none()
                && !s.asked
                && !s.failed
                && !referenced.contains(&(id as u32))
            {
                self.by_key.remove(&s.key);
                *slot = None;
                self.free.push(id as u32);
            }
        }
    }
    /// Ask again for what failed or was not available.
    pub fn retry(&mut self) {
        for s in self.sources.iter_mut().flatten() {
            if s.failed || s.nothing {
                (s.failed, s.nothing) = (false, false);
                s.version += 1;
                self.changed = true;
            }
        }
    }

    pub fn tex(&self, id: u32) -> Tex {
        let s = self.get(id);
        let covers = |[w, h]: [u32; 2]| {
            matches!(s.data, Data::Note(_))
                .then(|| [f64::from(w) / s.scale, f64::from(h) / s.scale])
        };
        match &s.resident {
            Some(Resident::Slot(slot, size)) => {
                let k = 1. / self.slots.size as f32;
                Tex::Shown(Shown {
                    kind: instance::ATLAS,
                    layer: slot.layer,
                    levels: atlas::LEVELS,
                    region: [slot.x, slot.y, size[0], size[1]].map(|v| v as f32 * k),
                    covers: covers(*size),
                })
            }
            Some(Resident::Large { size, levels, .. }) => Tex::Shown(Shown {
                kind: instance::EXTERNAL,
                layer: 0,
                levels: *levels,
                region: [0., 0., 1., 1.],
                covers: covers(*size),
            }),
            None if s.failed => Tex::Failed,
            None => Tex::Pending,
        }
    }
    /// The texture of a source too large for the atlas.
    pub fn bind(&self, id: u32) -> Option<&wgpu::BindGroup> {
        match &self.get(id).resident {
            Some(Resident::Large { bind, .. }) => Some(bind),
            _ => None,
        }
    }

    pub fn begin_scan(&mut self) {
        self.scan += 1;
        self.visible.clear();
        self.victims = None;
    }
    /// Note that a source is on screen at this size in this scan.
    pub fn want(&mut self, id: u32, want: f64) {
        let scan = self.scan;
        let s = self.get_mut(id);
        if s.used != scan {
            (s.used, s.want) = (scan, want);
            self.visible.push(id);
        } else {
            s.want = s.want.max(want);
        }
    }
    /// Decide what to load for what the scan saw, most urgent first. `queued`
    /// are the jobs that were cancelled before starting.
    pub fn plan(&mut self, queued: impl IntoIterator<Item = Job>, settled: bool) -> Vec<Job> {
        for job in queued {
            if let Some(s) = &mut self.sources[job.id as usize]
                && s.serial == job.serial
            {
                s.asked = false;
            }
        }
        let tiers = self.visible.iter().map(|&id| self.get(id));
        let tiers = tiers
            .filter(|s| !matches!(s.data, Data::Note(_)))
            .map(|s| tier_for(s.want));
        // Leave room for half-empty layers.
        self.cap = tier_cap(tiers, self.budget / 10 * 7);
        let mut order: Vec<(bool, u32, u32)> = self
            .visible
            .iter()
            .map(|&id| {
                let s = self.get(id);
                let long = match &s.data {
                    Data::Note(i) => i.bounds[2].max(i.bounds[3]),
                    _ => 1.,
                };
                (s.resident.is_some(), u32::MAX - tier_for(s.want * long), id)
            })
            .collect();
        order.sort_unstable();
        order
            .into_iter()
            .filter_map(|(.., id)| self.request(id, settled))
            .collect()
    }
    /// The job that would bring a visible source closer to what is wanted.
    fn request(&mut self, id: u32, settled: bool) -> Option<Job> {
        let cap = self.cap;
        let s = self.get_mut(id);
        if s.asked || s.failed || s.nothing {
            return None;
        }
        let have = s.resident.is_some();
        let (tier, scale, preview) = match &s.data {
            Data::Note(item) => {
                let long = item.bounds[2].max(item.bounds[3]).max(1e-9);
                let scale = s.want.min(f64::from(MAX_TIER) / long).max(4. / long);
                let ratio = s.scale / scale;
                // While zooming, the old picture scales well enough.
                let stale = if settled {
                    (ratio - 1.).abs() > 1e-3
                } else {
                    ratio < 0.5
                };
                if have && !stale {
                    return None;
                }
                (0, scale, false)
            }
            data => {
                let tier = tier_for(s.want).min(cap);
                let sharper = s.tier < tier && !s.complete;
                if have && !sharper && s.tier <= cap.max(tier) {
                    return None;
                }
                let preview = !have && tier > THUMB && matches!(data, Data::Image(_));
                (tier, 0., preview)
            }
        };
        s.asked = true;
        Some(Job {
            id,
            serial: s.serial,
            data: s.data.clone(),
            tier,
            preview,
            scale,
        })
    }

    /// Take a worker's result. Returns the bytes uploaded and what to ask next.
    pub fn arrived(&mut self, done: Done, settled: bool) -> (usize, Option<Job>) {
        let scan = self.scan;
        let Some(s) = &mut self.sources[done.id as usize] else {
            return (0, None);
        };
        if s.serial != done.serial {
            return (0, None);
        }
        s.asked = false;
        match done.result {
            Err(error) => {
                eprintln!("refdesk: cannot show a picture: {error:#}");
                s.failed = true;
                s.version += 1;
                self.changed = true;
                (0, None)
            }
            Ok(None) => {
                s.nothing = true;
                (0, None)
            }
            // It went off screen while being decoded.
            Ok(Some(_)) if s.used != scan => (0, None),
            Ok(Some(pixels)) => {
                let bytes = pixels.bytes();
                if self.insert(done.id, pixels) {
                    (bytes, self.request(done.id, settled))
                } else {
                    self.get_mut(done.id).nothing = true;
                    (0, None)
                }
            }
        }
    }

    fn insert(&mut self, id: u32, pixels: Pixels) -> bool {
        // The old picture stays until the new one has a place.
        let resident = match pixels.slot {
            Some(side) => {
                let Some(slot) = self.alloc(side) else {
                    return false;
                };
                for (level, data) in pixels.levels.iter().enumerate() {
                    let level = level as u32;
                    let origin = [slot.x >> level, slot.y >> level, slot.layer];
                    let size = [side >> level; 2];
                    write(&self.queue, &self.atlas.texture, level, origin, size, data);
                }
                Resident::Slot(slot, pixels.size)
            }
            None => {
                let bytes = pixels.bytes();
                if !self.make_room(bytes) {
                    return false;
                }
                let levels = pixels.levels.len() as u32;
                let texture = texture(&self.device, pixels.size, 1, levels);
                let mut size = pixels.size;
                for (level, data) in pixels.levels.iter().enumerate() {
                    write(&self.queue, &texture, level as u32, [0; 3], size, data);
                    size = size.map(|v| (v / 2).max(1));
                }
                let view = texture.create_view(&Default::default());
                self.large_bytes += bytes;
                Resident::Large {
                    bind: external_bind(&self.device, &self.external, &view),
                    size: pixels.size,
                    levels,
                    bytes,
                }
            }
        };
        self.release(id);
        let s = self.get_mut(id);
        s.resident = Some(resident);
        s.tier = pixels.tier;
        s.complete = pixels.complete;
        s.scale = pixels.scale;
        s.version += 1;
        self.changed = true;
        true
    }

    fn release(&mut self, id: u32) {
        let s = self.get_mut(id);
        match s.resident.take() {
            Some(Resident::Slot(slot, _)) => self.slots.free(slot),
            Some(Resident::Large { bytes, .. }) => self.large_bytes -= bytes,
            None => return,
        }
        let s = self.get_mut(id);
        (s.tier, s.complete) = (0, false);
        s.version += 1;
        self.changed = true;
    }

    fn victims(&mut self) -> &mut Vec<u32> {
        let (sources, scan) = (&self.sources, self.scan);
        self.victims.get_or_insert_with(|| {
            let mut list: Vec<(u64, u32)> = sources
                .iter()
                .enumerate()
                .filter_map(|(id, s)| {
                    let s = s.as_ref()?;
                    (s.resident.is_some() && s.used != scan).then_some((s.used, id as u32))
                })
                .collect();
            list.sort_unstable_by(|a, b| b.cmp(a));
            list.into_iter().map(|(_, id)| id).collect()
        })
    }
    /// Drop the least recently seen off-screen picture that `which` accepts.
    fn evict(&mut self, which: impl Fn(&Resident) -> bool) -> bool {
        self.victims();
        let sources = &self.sources;
        let victims = self.victims.as_mut().unwrap();
        let found = victims.iter().rposition(|&id| {
            let resident = sources[id as usize]
                .as_ref()
                .and_then(|s| s.resident.as_ref());
            resident.is_some_and(&which)
        });
        let Some(n) = found else { return false };
        let id = victims.remove(n);
        self.release(id);
        true
    }
    /// Drop every picture in one atlas layer that has nothing on screen. With
    /// `last`, only the top layer will do, so that the texture can shrink.
    fn evict_layer(&mut self, last: bool) -> bool {
        let layers = self.slots.layers();
        let victims = self.victims().clone();
        let mut idle: HashMap<u32, Vec<u32>> = HashMap::new();
        for id in victims {
            if let Some(Resident::Slot(slot, _)) = &self.get(id).resident {
                idle.entry(slot.layer).or_default().push(id);
            }
        }
        let found = idle.into_iter().find(|(layer, ids)| {
            (!last || layer + 1 == layers) && ids.len() as u32 == self.slots.used(*layer)
        });
        let Some((_, ids)) = found else { return false };
        for id in ids {
            self.release(id);
        }
        true
    }

    fn alloc(&mut self, side: u32) -> Option<Slot> {
        let size = self.slots.size;
        let layer = atlas::layer_bytes(size);
        let max_layers = self.device.limits().max_texture_array_layers;
        loop {
            let room = (self.budget / 4 * 3).min(self.budget.saturating_sub(self.large_bytes));
            let limit = ((room / layer) as u32).clamp(1, max_layers);
            if let Some(slot) = self.slots.alloc(side, limit) {
                if self.atlas.size == 0 || self.slots.layers() > self.atlas.layers {
                    // Grow in steps; each one copies the whole array.
                    let layers = (self.atlas.layers * 3 / 2)
                        .min(limit)
                        .max(self.slots.layers())
                        .max(2);
                    self.resize(layers);
                }
                return Some(slot);
            }
            let large = self.large_bytes > 0 && limit < (self.budget / 4 * 3 / layer) as u32;
            if !(large && self.evict(|r| matches!(r, Resident::Large { .. }))
                || self.evict(|r| matches!(r, Resident::Slot(s, _) if s.side == side))
                || self.evict_layer(false))
            {
                return None;
            }
        }
    }
    /// Make space for a picture that does not go into the atlas.
    fn make_room(&mut self, bytes: usize) -> bool {
        while self.bytes() + bytes > self.budget {
            if self.evict(|r| matches!(r, Resident::Large { .. })) {
                continue;
            }
            if !self.evict_layer(true) {
                return false;
            }
            self.slots.trim();
            if self.slots.layers().max(2) < self.atlas.layers {
                self.resize(self.slots.layers().max(2));
            }
        }
        true
    }
    fn resize(&mut self, layers: u32) {
        let size = self.slots.size;
        let next = atlas_texture(&self.device, size, layers);
        if self.atlas.size == size {
            let mut encoder = self.device.create_command_encoder(&Default::default());
            for level in 0..atlas::LEVELS {
                let at = |texture| wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: level,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                };
                encoder.copy_texture_to_texture(
                    at(&self.atlas.texture),
                    at(&next.texture),
                    wgpu::Extent3d {
                        width: size >> level,
                        height: size >> level,
                        depth_or_array_layers: layers.min(self.atlas.layers),
                    },
                );
            }
            // Submitted now: writes queued after this must land after the copy.
            self.queue.submit([encoder.finish()]);
        }
        self.atlas = next;
        self.atlas_changed = true;
    }
}

fn texture(device: &wgpu::Device, [w, h]: [u32; 2], layers: u32, levels: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("refdesk pictures"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: layers,
        },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}
fn atlas_texture(device: &wgpu::Device, size: u32, layers: u32) -> Atlas {
    let (side, levels) = if size == 0 {
        (1, 1)
    } else {
        (size, atlas::LEVELS)
    };
    let texture = texture(device, [side, side], layers, levels);
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    Atlas {
        texture,
        view,
        layers,
        size,
    }
}
pub(crate) fn external_bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("refdesk picture"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(view),
        }],
    })
}
pub(crate) fn write(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    level: u32,
    [x, y, z]: [u32; 3],
    [width, height]: [u32; 2],
    data: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: level,
            origin: wgpu::Origin3d { x, y, z },
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * width),
            rows_per_image: None,
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_cover_the_pixels_on_screen() {
        let tiers = [0.5, 32., 33., 128., 1000., 1e9].map(tier_for);
        assert_eq!(tiers, [32, 32, 64, 128, 1024, 4096]);
    }
    #[test]
    fn the_cap_keeps_what_is_visible_within_budget() {
        let budget = 512 << 20;
        assert_eq!(tier_cap([4096].into_iter(), budget), 4096);
        for count in [1, 64, 500, 5000, 20000] {
            let cap = tier_cap(std::iter::repeat_n(2048, count), budget);
            assert!(count * tier_bytes(cap) <= budget, "{count} at {cap}");
            assert!(cap == 2048 || cap == 4096 || count * tier_bytes(cap * 2) > budget);
        }
        // Small pictures are not made smaller to make room for large ones.
        let mixed = [32, 4096, 4096, 4096].into_iter();
        assert_eq!(tier_cap(mixed, 100 << 20), 2048);
    }
}
