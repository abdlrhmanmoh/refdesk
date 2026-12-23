//! Whatever is updated in place has to look like a scene built from scratch.
mod common;

use common::*;
use refdesk_canvas::Frame;
use refdesk_core::{Item, Shape};
use std::{collections::HashMap, sync::Arc};

const SIZE: [u32; 2] = [640, 640];
const COLORS: [&str; 4] = ["#ff855e", "#ffe4a1", "#3399ff", "#22cc66"];

struct Random(u64);
impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn at(&mut self, n: usize) -> f64 {
        self.below(n) as f64
    }
    fn item(&mut self, id: u64) -> Item {
        let [x, y] = [self.at(600), self.at(600)];
        let color = COLORS[self.below(COLORS.len())];
        let mut item = match self.below(5) {
            0 => picture(id, &format!("{}.png", self.below(6)), [x, y, 30., 24.]),
            1 => rect(id, [x, y, 20. + self.at(20), 20.], color, 3.),
            2 => note(
                id,
                &format!("note {}", self.below(9)),
                [x, y, 40., 20.],
                color,
            ),
            3 => {
                let mut p = vec![[x, y]];
                for _ in 0..self.below(12) {
                    let last = p[p.len() - 1];
                    p.push([last[0] + self.at(21) - 8., last[1] + self.at(17) - 8.]);
                }
                stroke(id, &p, color, 1. + self.at(6))
            }
            _ => {
                let points = [[x, y], [x + 40., y + self.at(40) - 20.]];
                Item::path(id, Shape::Arrow { points }, color, 2.)
            }
        };
        if self.below(12) == 0 {
            item.opacity = 0.6;
        }
        item
    }
}

fn harness() -> Option<Harness> {
    let files = Files::default();
    for n in 0..6u8 {
        files.add(&format!("{n}.png"), &solid([40 * n, 255 - 30 * n, 90, 255]));
    }
    Some(Harness::new(gpu()?, Arc::new(files), options(), FORMAT))
}

fn check(kept: &mut Harness, frame: &Frame, items: &[Item], what: &str) {
    let got = kept.draw(frame);
    let mut fresh = harness().unwrap();
    fresh.canvas.set_items(&Arc::new(items.to_vec()));
    let mut plain = *frame;
    plain.moved = None;
    let want = fresh.draw(&plain);
    let (most, count) = difference(&got, &want);
    assert!(most <= 2, "{what}: {count} pixels differ, by up to {most}");
}

#[test]
fn edits_look_like_a_full_rebuild() {
    let Some(mut h) = harness() else { return };
    let mut random = Random(0x1234_5678);
    let mut next = 1;
    let mut new_item = |r: &mut Random| {
        next += 1;
        r.item(next)
    };
    let mut items: Vec<Item> = (0..1500).map(|_| new_item(&mut random)).collect();
    let mut frame = Frame::new(view(SIZE, 1.), SIZE, 1.);
    frame.background = Some("#181a1f");
    h.canvas.set_items(&Arc::new(items.clone()));
    check(&mut h, &frame, &items, "start");

    for round in 0..8 {
        for _ in 0..12 {
            let n = random.below(items.len());
            match random.below(9) {
                0 => items.insert(n, new_item(&mut random)),
                1 => {
                    items.remove(n);
                }
                2 => {
                    let item = items.remove(n);
                    items.push(item);
                }
                3 => {
                    let item = items.remove(n);
                    items.insert(0, item);
                }
                4 => {
                    let k = 1. + random.at(3) / 2.;
                    let [x, y, ..] = items[n].bounds;
                    items[n].transform(x + random.at(40) - 20., y + 5., k);
                }
                5 => items[n].hidden ^= true,
                6 => items[n].opacity = if items[n].opacity < 1. { 1. } else { 0.5 },
                7 => {
                    let id = items[n].id;
                    items[n] = random.item(id);
                }
                _ => items[n].gray ^= true,
            }
        }
        // Now and then a change large enough to move chunk borders.
        if round == 3 {
            items.drain(100..400);
        }
        if round == 5 {
            let many: Vec<_> = (0..700).map(|_| new_item(&mut random)).collect();
            items.splice(50..50, many);
        }
        h.canvas.set_items(&Arc::new(items.clone()));
        check(&mut h, &frame, &items, &format!("round {round}"));
    }

    // A drag of many items, some of them resized so that strokes get other
    // numbers of segments, then the drag is abandoned.
    let shared = Arc::new(items.clone());
    h.canvas.set_items(&shared);
    for step in 1..4 {
        let mut moved = HashMap::new();
        let mut edited = items.clone();
        for (n, item) in edited.iter_mut().enumerate().filter(|(n, _)| n % 5 == 0) {
            let [x, y, ..] = item.bounds;
            let k = if n % 25 == 0 {
                f64::from(step) * 3.
            } else {
                1.
            };
            item.transform(x + 7. * f64::from(step), y - 3., k);
            moved.insert(item.id, item.clone());
        }
        let mut dragging = frame;
        dragging.moved = Some(&moved);
        check(&mut h, &dragging, &edited, &format!("drag {step}"));
    }
    check(&mut h, &frame, &items, "drag over");
    h.draw(&frame);
    let unchanged = h.canvas.stats().written;
    assert_eq!(unchanged, 0, "an idle frame wrote instances");

    // One edit writes one item's instances, not the board's.
    let n = (items.len() / 2..items.len())
        .find(|&n| items[n].shape == Shape::Rect && !items[n].hidden)
        .unwrap();
    items[n].color = "#ffffff".into();
    let mut next_list = shared.to_vec();
    next_list[n] = items[n].clone();
    h.canvas.set_items(&Arc::new(next_list));
    h.draw(&frame);
    let written = h.canvas.stats().written;
    assert_eq!(written, 1, "an edit wrote more than it changed");
    check(&mut h, &frame, &items, "one edit");
}
