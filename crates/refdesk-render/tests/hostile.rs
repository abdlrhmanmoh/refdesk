//! Items that pass every check and still are nothing anyone would make, as in a
//! damaged file, are drawn or left out without a panic. More seeds with
//! `REFDESK_FUZZ`, see `hostile_input`.
#[path = "../../refdesk-core/tests/hostile_input/mod.rs"]
mod hostile_input;

use hostile_input::{Counting, Random, alone};
use image::{DynamicImage, ImageFormat};
use refdesk_core::{AssetKind, Assets, Item, Picture, Pt, Shape, View};
use refdesk_render::{Scene, note, render};
use std::io::Cursor;

#[global_allocator]
static MEMORY: Counting = Counting;

struct One(Vec<u8>);
impl Assets for One {
    fn bytes(&self, _: AssetKind, _: &str) -> anyhow::Result<Vec<u8>> {
        Ok(self.0.clone())
    }
}

/// Small, or as far away as a number goes.
fn number(random: &mut Random) -> f64 {
    let far = *random.pick(&[1e5, 1e7, 1e9, 1e18, 1e40, 1e308]);
    let most = *random.pick(&[1., 100., 1000., far]);
    (random.below(2_000_001) as f64 / 1e6 - 1.) * most
}

fn item(random: &mut Random) -> Item {
    let point = |random: &mut Random| -> Pt { [number(random), number(random)] };
    let shape = match random.below(8) {
        0 => Shape::Rect,
        1 => Shape::Note {
            text: "a www.b.de\n- [x] ש 漢 long words 😀".into(),
            min_height: None,
        },
        2 => Shape::Image(Picture {
            asset: "a.png".into(),
            crop: (random.below(2) == 0).then_some([0., 0., 1e-9, 1.]),
            turns: random.below(4) as u8,
            ..Picture::default()
        }),
        3 => Shape::Arrow {
            points: [point(random), point(random)],
        },
        _ => {
            let points: Vec<Pt> = (0..1 + random.below(7)).map(|_| point(random)).collect();
            let press = |_: &Pt| random.below(100) as f32 / 10.;
            let pressure: Vec<f32> = points.iter().map(press).collect();
            Shape::Stroke {
                pressure: if points.len().is_multiple_of(2) {
                    pressure
                } else {
                    vec![]
                },
                points,
            }
        }
    };
    let side = [1e-300, 1., 100., 1e6];
    let [x, y] = point(random).map(|v| v.clamp(-1e7, 1e7));
    let bounds = [x, y, *random.pick(&side), *random.pick(&side)];
    let size = *random.pick(&[0.05, 3., 300., 2000.]);
    let mut item = Item::new(1, shape, bounds, "#ff855e", size);
    item.rot = *random.pick(&[0., 0., 30., 1e308]);
    item.opacity = *random.pick(&[1., 0.5]);
    item.valid().unwrap();
    item
}

#[test]
fn damaged_items_are_drawn() {
    let test = alone();
    let mut png = Cursor::new(Vec::new());
    DynamicImage::new_rgba8(30, 20)
        .write_to(&mut png, ImageFormat::Png)
        .unwrap();
    let assets = One(png.into_inner());
    let zooms = [1e-300, 0.01, 1., 32., 64., 1e6, 1e30, 1e300];
    // The input is only a number, which the item is made from.
    let make = |_: &(), random: &mut Random| (random.below(1 << 40) as u64).to_le_bytes().to_vec();
    test.survive("odd items", 150, &[()], 500, make, |_, input| {
        let mut random = Random::new(u64::from_le_bytes(input.try_into().unwrap()));
        let items = [item(&mut random)];
        let zoom = *random.pick(&zooms);
        let scene = Scene {
            items: &items,
            view: View {
                center: [0., 0.],
                zoom,
            },
            size: [200, 150],
            background: None,
            max_side: 64,
        };
        render(&scene, &assets).unwrap();
        if matches!(items[0].shape, Shape::Note { .. }) {
            note(&items[0], zoom).unwrap();
        }
        true
    });
}
