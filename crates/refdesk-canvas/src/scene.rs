//! The retained board: instances in draw order, cut into chunks whose borders
//! depend on item ids, so that adding or removing an item rewrites one chunk
//! and editing one rewrites only its own bytes.
use crate::{
    instance::{self, Instance, Shown, Tex, encode, needs_mask},
    loader::Data,
    store::{Key, Store},
};
use refdesk_core::{Item, Pt, Rect, Shape};
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    sync::Arc,
};

const CHUNK: usize = 512;
/// A chunk with as many points as this takes no more items. A line may have as
/// many again, and each can become nine instances of 64 bytes, while a buffer
/// holds at most 256 MB: with more the window would end.
const POINTS: usize = 100_000;
/// With more points than this on a board its lines are drawn without rounding
/// their bends, which would take gigabytes. The largest board.json has fewer, as
/// Refdesk writes them.
const ROUNDED: usize = 4_000_000;

/// A picture the caller supplies for one item.
pub(crate) struct LiveTexture {
    /// Present when the canvas uploads the pixels itself.
    pub texture: Option<wgpu::Texture>,
    pub bind: wgpu::BindGroup,
    pub size: [u32; 2],
    pub levels: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct Media {
    pub source: u32,
    version: u32,
    /// Longer edge of the whole picture in board units; 1 for notes, whose
    /// size is the zoom.
    pub full: f64,
}
#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub id: u64,
    pub start: u32,
    pub len: u32,
    /// Upright box around what it paints.
    pub bounds: Rect,
    pub media: Option<Media>,
    pub masked: bool,
}
impl Entry {
    pub fn range(&self) -> Range<usize> {
        self.start as usize..(self.start + self.len) as usize
    }
}

#[derive(Default)]
pub(crate) struct Chunk {
    /// Index of its first item.
    base: usize,
    pub entries: Vec<Entry>,
    pub data: Vec<Instance>,
    pub buffer: Option<wgpu::Buffer>,
    pub bounds: Rect,
    dirty: Option<Range<usize>>,
}

/// What encoding an item needs.
pub(crate) struct Encoder<'a> {
    pub store: &'a mut Store,
    pub live: &'a HashMap<u64, LiveTexture>,
    pub scratch: &'a mut Vec<Pt>,
    pub sharp: bool,
}

fn key(of: impl Hash) -> Key {
    let mut h = DefaultHasher::new();
    of.hash(&mut h);
    Key(h.finish())
}

impl Encoder<'_> {
    fn source(&mut self, item: &Item) -> Option<Media> {
        if item.hidden || item.is_media() && self.live.contains_key(&item.id) {
            return None;
        }
        let [_, _, w, h] = item.bounds;
        let (source, full) = match &item.shape {
            Shape::Image(p) => {
                let source = self
                    .store
                    .source(key((0, &p.asset)), || Data::Image(p.asset.as_str().into()));
                let [_, _, fw, fh] = item.full().unwrap_or(item.bounds);
                (source, fw.max(fh))
            }
            Shape::Video(p) => {
                let source = self
                    .store
                    .source(key((1, &p.asset)), || Data::Poster(Arc::new(item.clone())));
                let [_, _, fw, fh] = item.full().unwrap_or(item.bounds);
                (source, fw.max(fh))
            }
            Shape::Model(m) => {
                // Whatever changes the rendered picture, but not where it is.
                let looks = serde_json::to_vec(m).unwrap_or_default();
                let shape = ((w / h.max(1e-9)) * 1000.).round() as u64;
                let source = self.store.source(key((2, looks, shape)), || {
                    Data::Poster(Arc::new(item.clone()))
                });
                (source, w.max(h))
            }
            Shape::Note { text, min_height } => {
                let looks = (
                    3,
                    text,
                    min_height.map(f64::to_bits),
                    [w, h, item.size].map(f64::to_bits),
                    &item.color,
                    item.plain,
                );
                let source = self
                    .store
                    .source(key(looks), || Data::Note(Arc::new(item.clone())));
                (source, 1.)
            }
            _ => return None,
        };
        Some(Media {
            source,
            version: self.store.get(source).version,
            full,
        })
    }

    fn tex(&self, item: &Item, media: Option<Media>) -> Tex {
        match self.live.get(&item.id) {
            Some(live) if item.is_media() => Tex::Shown(Shown {
                kind: instance::EXTERNAL,
                layer: 0,
                levels: live.levels,
                region: [0., 0., 1., 1.],
                covers: None,
            }),
            _ => media.map_or(Tex::Pending, |m| self.store.tex(m.source)),
        }
    }

    pub fn entry(&mut self, item: &Item, out: &mut Vec<Instance>) -> Entry {
        let start = out.len();
        let media = self.source(item);
        let tex = self.tex(item, media);
        encode(item, tex, self.sharp, self.scratch, out);
        let len = out.len() - start;
        Entry {
            id: item.id,
            start: start as u32,
            len: len as u32,
            bounds: item.ink_bounds(),
            media,
            masked: needs_mask(item, len),
        }
    }
}

/// Item ranges, split after ids that hash to a border.
fn partition(items: &[Item]) -> Vec<Range<usize>> {
    let mut out = vec![];
    let (mut start, mut points) = (0, 0);
    for (n, item) in items.iter().enumerate() {
        if let Shape::Stroke { points: line, .. } = &item.shape {
            points += line.len();
        }
        let mixed = item.id.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56;
        let full = n + 1 - start == CHUNK || points >= POINTS;
        if mixed == 0 || full || n + 1 == items.len() {
            out.push(start..n + 1);
            (start, points) = (n + 1, 0);
        }
    }
    out
}

/// Whether the board has more than [`ROUNDED`] points.
fn crowded(items: &[Item]) -> bool {
    let points = items.iter().map(|i| match &i.shape {
        Shape::Stroke { points, .. } => points.len(),
        _ => 0,
    });
    points.sum::<usize>() > ROUNDED
}

fn union(entries: &[Entry]) -> Rect {
    refdesk_core::bounds(entries.iter().filter(|e| e.len > 0).map(|e| e.bounds)).unwrap_or_default()
}

/// Copy `new` over the chunk's instances and remember what has to be uploaded.
fn replace(chunk: &mut Chunk, at: usize, new: &[Instance]) -> bool {
    let old = &mut chunk.data[at..at + new.len()];
    if old == new {
        return false;
    }
    old.copy_from_slice(new);
    let range = at..at + new.len();
    chunk.dirty = Some(match chunk.dirty.take() {
        Some(d) => d.start.min(range.start)..d.end.max(range.end),
        None => range,
    });
    true
}

pub(crate) enum Patch {
    Unchanged,
    Written,
    /// It needs another number of instances than the item it stands in for.
    Resized,
}

#[derive(Default)]
pub(crate) struct Scene {
    pub items: Arc<Vec<Item>>,
    pub chunks: Vec<Chunk>,
    index: HashMap<u64, (u32, u32)>,
    /// Ids whose instances show a temporary replacement.
    patched: HashSet<u64>,
    /// There are too many points to round the bends of lines.
    pub sharp: bool,
    scratch: Vec<Instance>,
}

impl Scene {
    /// Instances in the retained scene.
    pub fn instances(&self) -> usize {
        self.chunks.iter().map(|c| c.data.len()).sum()
    }
    pub fn find(&self, id: u64) -> Option<(usize, usize)> {
        self.index.get(&id).map(|&(c, e)| (c as usize, e as usize))
    }
    pub fn item(&self, chunk: usize, entry: usize) -> &Item {
        &self.items[self.chunks[chunk].base + entry]
    }

    /// Take a new list, keeping what did not change.
    pub fn set_items(&mut self, items: &Arc<Vec<Item>>, encoder: &mut Encoder) {
        if Arc::ptr_eq(&self.items, items) {
            return;
        }
        self.restore(|_| false, encoder);
        let before = std::mem::replace(&mut self.items, items.clone());
        let sharp = crowded(items);
        let same_look = sharp == self.sharp;
        self.sharp = sharp;
        encoder.sharp = sharp;
        let mut old: HashMap<u64, Chunk> = std::mem::take(&mut self.chunks)
            .into_iter()
            .map(|c| (c.entries[0].id, c))
            .collect();
        let mut moved = false;
        for (n, range) in partition(items).into_iter().enumerate() {
            let new = &items[range.clone()];
            let mut chunk = old.remove(&new[0].id).unwrap_or_default();
            let was = chunk.base;
            chunk.base = range.start;
            let same_ids = chunk.entries.len() == new.len()
                && chunk.entries.iter().zip(new).all(|(e, i)| e.id == i.id);
            moved |= !same_ids || self.index.get(&new[0].id) != Some(&(n as u32, 0));
            // Unchanged items keep their bytes; most edits touch one of them.
            let unchanged = |k: usize| {
                same_look
                    && chunk.entries.get(k).is_some_and(|e| e.id == new[k].id)
                    && before.get(was + k) == Some(&new[k])
            };
            if !(same_ids && (0..new.len()).all(unchanged)) {
                let mut data = Vec::with_capacity(chunk.data.len());
                let mut entries = Vec::with_capacity(new.len());
                for (k, item) in new.iter().enumerate() {
                    if unchanged(k) {
                        let mut e = chunk.entries[k];
                        let range = e.range();
                        e.start = data.len() as u32;
                        data.extend_from_slice(&chunk.data[range]);
                        entries.push(e);
                    } else {
                        entries.push(encoder.entry(item, &mut data));
                    }
                }
                let differs = |(a, b): (&Instance, &Instance)| a != b;
                let first = chunk.data.iter().zip(&data).position(differs);
                let first = first.unwrap_or(chunk.data.len().min(data.len()));
                let end = if chunk.data.len() == data.len() {
                    let last = chunk.data.iter().zip(&data).rposition(differs);
                    last.map_or(first, |n| n + 1)
                } else {
                    data.len()
                };
                chunk.dirty = (first < end).then_some(first..end);
                chunk.bounds = union(&entries);
                chunk.entries = entries;
                chunk.data = data;
            }
            self.chunks.push(chunk);
        }
        if moved || !old.is_empty() {
            self.index.clear();
            for (c, chunk) in self.chunks.iter().enumerate() {
                for (e, entry) in chunk.entries.iter().enumerate() {
                    self.index.insert(entry.id, (c as u32, e as u32));
                }
            }
        }
    }

    /// Encode an item over its own entry.
    fn set_entry(&mut self, c: usize, e: usize, item: &Item, encoder: &mut Encoder) -> Patch {
        self.scratch.clear();
        let mut entry = encoder.entry(item, &mut self.scratch);
        let chunk = &mut self.chunks[c];
        let old = chunk.entries[e];
        if entry.len != old.len {
            return Patch::Resized;
        }
        entry.start = old.start;
        chunk.entries[e] = entry;
        if old.bounds != entry.bounds {
            chunk.bounds = union(&chunk.entries);
        }
        if replace(chunk, old.start as usize, &self.scratch) {
            Patch::Written
        } else {
            Patch::Unchanged
        }
    }

    /// Show `item` in the place of the one with its id, until `restore`.
    pub fn patch(&mut self, item: &Item, encoder: &mut Encoder) -> Patch {
        let Some((c, e)) = self.find(item.id) else {
            return Patch::Unchanged;
        };
        let patch = self.set_entry(c, e, item, encoder);
        if !matches!(patch, Patch::Resized) {
            self.patched.insert(item.id);
        }
        patch
    }
    /// Put back the items that are no longer replaced. True if there were any.
    pub fn restore(&mut self, keep: impl Fn(u64) -> bool, encoder: &mut Encoder) -> bool {
        if self.patched.iter().all(|&id| keep(id)) {
            return false;
        }
        let gone: Vec<u64> = self
            .patched
            .iter()
            .copied()
            .filter(|&id| !keep(id))
            .collect();
        let items = self.items.clone();
        for id in gone {
            self.patched.remove(&id);
            if let Some((c, e)) = self.find(id) {
                let item = &items[self.chunks[c].base + e];
                self.set_entry(c, e, item, encoder);
            }
        }
        true
    }

    /// Refresh media whose picture changed. `live` items are redone regardless.
    pub fn sync(&mut self, live: &HashSet<u64>, encoder: &mut Encoder) {
        let items = self.items.clone();
        for c in 0..self.chunks.len() {
            for e in 0..self.chunks[c].entries.len() {
                let entry = self.chunks[c].entries[e];
                let stale = entry
                    .media
                    .is_some_and(|m| encoder.store.get(m.source).version != m.version);
                if stale || !live.is_empty() && live.contains(&entry.id) {
                    let item = &items[self.chunks[c].base + e];
                    self.set_entry(c, e, item, encoder);
                }
            }
        }
    }

    /// Upload what changed. Returns how many instances were written.
    pub fn flush(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> usize {
        let mut written = 0;
        for chunk in &mut self.chunks {
            let Some(dirty) = chunk.dirty.take() else {
                continue;
            };
            written += upload(device, queue, &mut chunk.buffer, &chunk.data, dirty);
        }
        written
    }
    pub fn sources(&self) -> impl Iterator<Item = u32> {
        self.chunks
            .iter()
            .flat_map(|c| &c.entries)
            .filter_map(|e| e.media.map(|m| m.source))
    }
}

/// Write `dirty` into an instance buffer, replacing it when it is too small.
pub(crate) fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buffer: &mut Option<wgpu::Buffer>,
    data: &[Instance],
    mut dirty: Range<usize>,
) -> usize {
    let needed = size_of_val(data) as u64;
    if needed == 0 {
        return 0;
    }
    if buffer.as_ref().is_none_or(|b| b.size() < needed) {
        // Some room to grow, so that a stroke being drawn does not reallocate.
        let size = (needed + needed / 4).next_multiple_of(256);
        *buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("refdesk instances"),
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        dirty = 0..data.len();
    }
    let at = (dirty.start * size_of::<Instance>()) as u64;
    queue.write_buffer(
        buffer.as_ref().unwrap(),
        at,
        bytemuck::cast_slice(&data[dirty.clone()]),
    );
    dirty.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_borders_follow_ids_not_positions() {
        let items: Vec<Item> = (1..3000)
            .map(|id| Item::new(id, Shape::Rect, [0., 0., 1., 1.], "#ffffff", 1.))
            .collect();
        let before = partition(&items);
        assert!(before.iter().all(|r| r.len() <= CHUNK));
        assert_eq!(before.iter().map(Range::len).sum::<usize>(), items.len());
        // Removing an item early on leaves later borders between the same ids.
        let mut fewer = items.clone();
        fewer.remove(5);
        let firsts = |items: &[Item]| -> Vec<u64> {
            partition(items).iter().map(|r| items[r.start].id).collect()
        };
        let (a, b) = (firsts(&items), firsts(&fewer));
        assert_eq!(a[a.len() - 5..], b[b.len() - 5..]);
    }
    /// A buffer that is too large ends the program.
    #[test]
    fn long_lines_do_not_share_a_chunk() {
        // Gentle bends, each of which is drawn as a curve.
        let bent = |n: usize| [n as f64 * 9., f64::from(n as u32 % 4 / 2) * 4.];
        let line = |id, count| {
            let shape = Shape::Stroke {
                points: (0..count).map(bent).collect(),
                pressure: vec![],
            };
            Item::path(id, shape, "#ffffff", 1.)
        };
        let items: Vec<Item> = (1..=30).map(|id| line(id, 100_000)).collect();
        assert_eq!(partition(&items).len(), 30);
        let mut out = vec![];
        let tex = crate::instance::Tex::Pending;
        encode(&items[0], tex, false, &mut vec![], &mut out);
        assert!(out.len() > 300_000);
        // Without its bends where there are very many.
        out.clear();
        encode(&items[0], tex, true, &mut vec![], &mut out);
        assert_eq!(out.len(), 99_999);
        assert!(!crowded(&items));
        let many: Vec<Item> = items.iter().chain(&items[..11]).cloned().collect();
        assert!(crowded(&many));
        // The most there can be: just not full, and then the longest line.
        assert!(9 * (POINTS + 100_000) * size_of::<Instance>() / 4 * 5 < 256 << 20);
        let items: Vec<Item> = (1..=300).map(|id| line(id, 1000)).collect();
        assert!(partition(&items).len() >= 3);
    }
}
