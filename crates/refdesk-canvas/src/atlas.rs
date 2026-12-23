//! Small pictures share one array texture, so that an overview of thousands of
//! images is a single draw call on any adapter. Each layer is cut into equal
//! square slots of a power of two, which keeps every mip level of a slot apart
//! from its neighbours. This file is the bookkeeping; it needs no GPU.

/// The largest slot. Bigger pictures get a texture of their own.
pub(crate) const MAX_SLOT: u32 = 512;
pub(crate) const MIN_SLOT: u32 = 32;
/// Mip levels of the array: enough to take the smallest slot down to 1 pixel.
pub(crate) const LEVELS: u32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Slot {
    pub layer: u32,
    pub x: u32,
    pub y: u32,
    pub side: u32,
}

struct Page {
    side: u32,
    free: Vec<u32>,
    used: u32,
}

pub(crate) struct Slots {
    pub size: u32,
    pages: Vec<Page>,
}

/// Bytes of one layer with its mip chain.
pub(crate) fn layer_bytes(size: u32) -> usize {
    (0..LEVELS)
        .map(|l| 4 * (size >> l) as usize * (size >> l) as usize)
        .sum()
}

impl Slots {
    pub fn new(size: u32) -> Self {
        Self {
            size,
            pages: vec![],
        }
    }
    /// Layers the texture needs to have.
    pub fn layers(&self) -> u32 {
        self.pages.len() as u32
    }
    pub fn used(&self, layer: u32) -> u32 {
        self.pages[layer as usize].used
    }
    /// A free slot, opening a new layer only while fewer than `limit` exist.
    pub fn alloc(&mut self, side: u32, limit: u32) -> Option<Slot> {
        debug_assert!(side.is_power_of_two() && (MIN_SLOT..=self.size).contains(&side));
        let per_row = self.size / side;
        let layer = self
            .pages
            .iter()
            .position(|p| p.side == side && !p.free.is_empty())
            .or_else(|| self.pages.iter().position(|p| p.used == 0))
            .or_else(|| {
                (self.layers() < limit).then(|| {
                    self.pages.push(Page {
                        side: 0,
                        free: vec![],
                        used: 0,
                    });
                    self.pages.len() - 1
                })
            })?;
        let page = &mut self.pages[layer];
        if page.side != side || page.used == 0 {
            page.side = side;
            page.free = (0..per_row * per_row).rev().collect();
        }
        let n = page.free.pop()?;
        page.used += 1;
        Some(Slot {
            layer: layer as u32,
            x: n % per_row * side,
            y: n / per_row * side,
            side,
        })
    }
    pub fn free(&mut self, slot: Slot) {
        let per_row = self.size / slot.side;
        let page = &mut self.pages[slot.layer as usize];
        page.free
            .push(slot.y / slot.side * per_row + slot.x / slot.side);
        page.used -= 1;
    }
    /// Drop empty layers at the end, so that the texture can shrink.
    pub fn trim(&mut self) {
        while self.pages.last().is_some_and(|p| p.used == 0) {
            self.pages.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_counted_reused_and_bounded() {
        let mut slots = Slots::new(1024);
        let a: Vec<_> = (0..4).map(|_| slots.alloc(512, 2).unwrap()).collect();
        assert_eq!(slots.layers(), 1);
        assert_eq!((a[3].x, a[3].y, a[3].layer), (512, 512, 0));
        let b = slots.alloc(32, 2).unwrap();
        assert_eq!((b.layer, slots.layers()), (1, 2));
        assert_eq!(slots.alloc(512, 2), None);
        slots.free(a[2]);
        assert_eq!(slots.alloc(512, 2), Some(a[2]));
        // An emptied layer takes another slot size.
        slots.free(b);
        assert_eq!(slots.alloc(256, 2).unwrap().layer, 1);
    }
    #[test]
    fn empty_layers_at_the_end_are_dropped() {
        let mut slots = Slots::new(512);
        let a = slots.alloc(512, 3).unwrap();
        let b = slots.alloc(512, 3).unwrap();
        slots.free(a);
        slots.trim();
        assert_eq!(slots.layers(), 2);
        slots.free(b);
        slots.trim();
        assert_eq!(slots.layers(), 0);
    }
    #[test]
    fn layer_bytes_include_mips() {
        assert_eq!(layer_bytes(64), 4 * (4096 + 1024 + 256 + 64 + 16 + 4));
    }
}
