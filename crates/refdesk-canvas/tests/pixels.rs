//! Known pixels, rendered offscreen.
mod common;

use common::*;
use image::{Rgba, RgbaImage};
use refdesk_canvas::{Crop, Frame, Live};
use refdesk_core::{Item, Picture, Shape, View, rotate};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, atomic::Ordering},
};

const BG: &str = "#181a1f";
const DARK: [u8; 3] = [0x18, 0x1a, 0x1f];

fn frame(size: u32, zoom: f64) -> Frame<'static> {
    let mut f = Frame::new(view([size, size], zoom), [size, size], 1.);
    f.background = Some(BG);
    f
}
fn harness(files: Files, items: Vec<Item>) -> Option<Harness> {
    let mut h = Harness::new(gpu()?, Arc::new(files), options(), FORMAT);
    h.canvas.set_items(&Arc::new(items));
    Some(h)
}

/// 8 by 8 cells, all of different colors.
fn cell_color(cx: u32, cy: u32) -> [u8; 3] {
    [
        30 + 30 * cx as u8,
        30 + 30 * cy as u8,
        if (cx + cy).is_multiple_of(2) { 40 } else { 220 },
    ]
}
fn cells(side: u32) -> RgbaImage {
    RgbaImage::from_fn(side, side, |x, y| {
        let [r, g, b] = cell_color(x * 8 / side, y * 8 / side);
        Rgba([r, g, b, 255])
    })
}

/// The cell of the stored file seen at a board point, from the board model's own
/// geometry; None near a cell border or outside the item.
fn expected(item: &Item, p: [f64; 2], slack: f64) -> Option<Option<[u8; 3]>> {
    let q = rotate(p, item.center(), -item.rot);
    let [x, y, w, h] = item.bounds;
    let inset = (q[0] - x).min(x + w - q[0]).min(q[1] - y).min(y + h - q[1]);
    if inset.abs() < 1.5 {
        return None;
    }
    if inset < 0. {
        return Some(None);
    }
    let Shape::Image(Picture { turns, mirror, .. }) = &item.shape else {
        unreachable!()
    };
    // `full` is where the whole turned and mirrored picture would lie.
    let [fx, fy, fw, fh] = item.full().unwrap();
    let mut u = (q[0] - fx) / fw;
    let mut v = (q[1] - fy) / fh;
    if *mirror {
        u = 1. - u;
    }
    for _ in 0..*turns {
        (u, v) = (v, 1. - u);
    }
    let (cx, cy) = (u * 8., v * 8.);
    let near = |c: f64| (c - c.round()).abs() * fw.min(fh) / 8. < slack;
    if near(cx) || near(cy) {
        return None;
    }
    Some(Some(cell_color(cx as u32, cy as u32)))
}

#[test]
fn every_transform_combination_shows_the_right_pixels() {
    // Below and above the size that goes into the atlas.
    for side in [256, 1024] {
        let files = Files::default();
        files.add("cells.png", &cells(side));
        let Some(mut h) = harness(files, vec![]) else {
            return;
        };
        let size = if side == 256 { 320 } else { 1280 };
        let f = frame(size, 1.);
        let at = f64::from(size - side) / 2.;
        let mut checked = 0;
        let rots: &[f64] = if side == 256 {
            &[0., 90., 30., -135.]
        } else {
            &[0., 30.]
        };
        for turns in 0..4 {
            for mirror in [false, true] {
                for crop in [None, Some([0.25, 0.125, 0.5, 0.75])] {
                    for &rot in rots {
                        let mut item =
                            picture(1, "cells.png", [at, at, f64::from(side), f64::from(side)]);
                        item.rot = rot;
                        let p = item.picture_mut().unwrap();
                        (p.turns, p.mirror, p.crop) = (turns, mirror, crop);
                        h.canvas.set_items(&Arc::new(vec![item.clone()]));
                        let image = h.draw(&f);
                        for y in (3..size).step_by(size as usize / 41) {
                            for x in (5..size).step_by(size as usize / 37) {
                                let world = f.view.world(
                                    [f64::from(x) + 0.5, f64::from(y) + 0.5],
                                    [f64::from(size); 2],
                                );
                                if let Some(want) = expected(&item, world, 2.5) {
                                    let got = image.get_pixel(x, y).0;
                                    let want = want.unwrap_or(DARK);
                                    assert!(
                                        (0..3).all(|c| got[c].abs_diff(want[c]) <= 2),
                                        "turns {turns} mirror {mirror} crop {crop:?} rot {rot} \
                                         side {side} at {x},{y}: {got:?}, expected {want:?}"
                                    );
                                    checked += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 10_000, "only {checked} pixels checked");
        let large = h.canvas.stats().large;
        assert_eq!(
            large > 0,
            side == 1024,
            "atlas and separate textures both used"
        );
    }
}

#[test]
fn opacity_gray_and_hidden() {
    let files = Files::default();
    files.add("red.png", &solid([200, 40, 20, 255]));
    files.add("glass.png", &solid([0, 255, 0, 128]));
    let mut a = picture(1, "red.png", [0., 0., 40., 40.]);
    a.opacity = 0.5;
    let mut b = picture(2, "red.png", [40., 0., 40., 40.]);
    b.gray = true;
    let mut c = picture(3, "red.png", [80., 0., 40., 40.]);
    c.hidden = true;
    let d = picture(4, "glass.png", [0., 40., 40., 40.]);
    let Some(mut h) = harness(files, vec![a, b, c, d]) else {
        return;
    };
    let mut f = frame(128, 1.);
    let image = h.draw(&f);
    let half = |fg: u8, bg: u8| ((u32::from(fg) * 128 + u32::from(bg) * 127) / 255) as u8;
    assert_pixel(
        &image,
        [20, 20],
        [half(200, 24), half(40, 26), half(20, 31)],
    );
    let luma = (200. * 0.2126 + 40. * 0.7152 + 20. * 0.0722f64).round() as u8;
    assert_pixel(&image, [60, 20], [luma; 3]);
    assert_pixel(&image, [100, 20], DARK);
    // Transparency in the file is kept, without dark fringes.
    assert_pixel(&image, [20, 60], [half(0, 24), half(255, 26), half(0, 31)]);
    f.gray = true;
    let image = h.draw(&f);
    let l = (24. * 0.2126 + 26. * 0.7152 + 31. * 0.0722f64).round() as u8;
    assert_pixel(&image, [100, 100], [l; 3]);
}

#[test]
fn draw_order_is_kept_across_kinds() {
    let files = Files::default();
    files.add("red.png", &solid([255, 0, 0, 255]));
    let big = RgbaImage::from_pixel(1024, 1024, Rgba([0, 0, 255, 255]));
    files.add("blue.png", &big);
    files.add("green.png", &solid([0, 255, 0, 255]));
    // Each covers the right part of the one before.
    let items = vec![
        picture(1, "red.png", [0., 0., 200., 800.]),
        rect(2, [110., 0., 100., 800.], "#ffff00", 60.),
        picture(3, "blue.png", [170., 0., 800., 800.]),
        note(4, "x", [300., 0., 200., 200.], "#ff00ff"),
        stroke(5, &[[450., 100.], [700., 100.]], "#00ffff", 40.),
        picture(6, "green.png", [650., 50., 100., 100.]),
    ];
    let Some(mut h) = harness(files, items.clone()) else {
        return;
    };
    let f = frame(1024, 1.);
    let image = h.draw(&f);
    assert_pixel(&image, [50, 100], [255, 0, 0]);
    assert_pixel(&image, [100, 100], [255, 255, 0]); // the frame's left side over red
    assert_pixel(&image, [190, 100], [0, 0, 255]); // blue over red and the frame
    assert_pixel(&image, [350, 100], [0, 0, 0]); // note over blue
    assert_pixel(&image, [420, 100], [255, 0, 255]);
    assert_pixel(&image, [480, 100], [0, 255, 255]); // stroke over note
    assert_pixel(&image, [600, 100], [0, 255, 255]);
    assert_pixel(&image, [670, 100], [0, 255, 0]); // image over stroke
    assert!(h.canvas.stats().large > 0);

    let mut reversed = items;
    reversed.reverse();
    h.canvas.set_items(&Arc::new(reversed));
    let image = h.draw(&f);
    assert_pixel(&image, [480, 100], [0, 0, 255]);
    assert_pixel(&image, [220, 100], [255, 255, 0]);
    assert_pixel(&image, [190, 100], [255, 0, 0]);
}

#[test]
fn translucent_strokes_do_not_darken_where_they_overlap() {
    let mut loop_ = stroke(
        1,
        // Crosses itself at (100, 100) and has sharp and gentle joints.
        &[
            [40., 100.],
            [160., 100.],
            [160., 40.],
            [100., 40.],
            [100., 170.],
        ],
        "#ffffff",
        20.,
    );
    loop_.opacity = 0.5;
    let dense: Vec<_> = (0..150).map(|n| [30. + f64::from(n), 210.]).collect();
    let mut dense = stroke(2, &dense, "#ffffff", 20.);
    dense.opacity = 0.5;
    let arrow = Shape::Arrow {
        points: [[40., 300.], [200., 300.]],
    };
    let mut arrow = Item::path(3, arrow, "#ffffff", 10.);
    arrow.opacity = 0.5;
    let Some(mut h) = harness(Files::default(), vec![loop_, dense, arrow]) else {
        return;
    };
    let mut f = frame(384, 1.);
    f.background = Some("#000000");
    let image = h.draw(&f);
    assert_eq!(h.canvas.stats().masks, 3);
    let half = [128; 3];
    for p in [
        [60, 100],
        [100, 100],
        [160, 100],
        [160, 40],
        [100, 40],
        [100, 150],
    ] {
        assert_pixel(&image, p, half);
    }
    for x in 30..180 {
        assert_pixel(&image, [x, 210], half);
        assert_pixel(&image, [x, 203], half);
    }
    assert_pixel(&image, [180, 300], half); // shaft under the head
    assert_pixel(&image, [199, 300], half);
    assert!(image.pixels().all(|p| p[0] <= 129), "something added up");
    // Panning moves the coverage with the strokes.
    f.view.center = [f.view.center[0] + 10., f.view.center[1] + 4.];
    let moved = h.draw(&f);
    assert_pixel(&moved, [90, 96], half);
    for y in 0..370 {
        for x in 0..370 {
            // Software adapters may round a soft edge differently after the pan.
            let (p, q) = (moved.get_pixel(x, y), image.get_pixel(x + 10, y + 4));
            assert!(
                (0..4).all(|c| p[c].abs_diff(q[c]) <= 1),
                "{x},{y}: {p:?} {q:?}"
            );
        }
    }
}

#[test]
fn dense_pen_strokes_have_the_same_soft_edge_as_one_segment() {
    let line = stroke(1, &[[20., 60.3], [220., 90.3]], "#ffffff", 11.);
    let points: Vec<_> = (0..=200)
        .map(|n| [20. + f64::from(n), 60.3 + f64::from(n) * 0.15])
        .collect();
    let dense = stroke(1, &points, "#ffffff", 11.);
    let Some(mut h) = harness(Files::default(), vec![line]) else {
        return;
    };
    let f = frame(256, 1.);
    let one = h.draw(&f);
    h.canvas.set_items(&Arc::new(vec![dense]));
    let many = h.draw(&f);
    let (most, _) = difference(&one, &many);
    assert!(most <= 6, "edges differ by {most}");
}

#[test]
fn shapes_match_the_painter() {
    let taper = Shape::Stroke {
        points: vec![[30., 40.], [200., 40.]],
        pressure: vec![0.2, 1.],
    };
    let items = vec![
        Item::path(1, taper, "#ffffff", 30.),
        rect(2, [40., 100., 100., 60.], "#ffffff", 20.),
        stroke(3, &[[200., 200.]], "#ffffff", 20.),
        stroke(4, &[[10., 240.], [240., 240.]], "#ffffff", 0.05),
    ];
    let Some(mut h) = harness(Files::default(), items) else {
        return;
    };
    let mut f = frame(256, 1.);
    f.background = Some("#000000");
    let image = h.draw(&f);
    let white = [255; 3];
    let black = [0; 3];
    // Pressure: 6 wide at the start, 30 at the end.
    assert_pixel(&image, [35, 42], white);
    assert_pixel(&image, [35, 47], black);
    assert_pixel(&image, [190, 52], white);
    // A frame: round outer corners, sharp inner ones, hollow.
    assert_pixel(&image, [90, 92], white);
    assert_pixel(&image, [90, 120], black);
    assert_pixel(&image, [31, 91], black);
    assert_pixel(&image, [50, 110], black);
    assert_pixel(&image, [49, 109], white);
    assert_pixel(&image, [200, 200], white);
    assert_pixel(&image, [200, 212], black);
    // A hairline stays one pixel wide.
    let column: u32 = (230..250)
        .map(|y| u32::from(image.get_pixel(100, y)[0]))
        .sum();
    assert!((230..=280).contains(&column), "hairline coverage {column}");
}

#[test]
fn far_from_the_origin_is_as_exact_as_near_it() {
    let files = Files::default();
    files.add("cells.png", &cells(256));
    let board = |x: f64| {
        let mut turned = picture(2, "cells.png", [x + 5.0625, 2., 3., 3.]);
        turned.rot = 20.;
        vec![
            picture(1, "cells.png", [x, 0., 4., 4.]),
            turned,
            rect(3, [x + 1., 5., 4., 2.], "#ffffff", 0.125),
            stroke(4, &[[x + 0.5, 5.5], [x + 7., 7.25]], "#ff855e", 0.25),
        ]
    };
    let Some(mut h) = harness(files, board(0.)) else {
        return;
    };
    let at = |x: f64| {
        let mut f = frame(256, 32.);
        f.view = View {
            center: [x + 4., 4.],
            zoom: 32.,
        };
        f
    };
    let near = h.draw(&at(0.));
    for far in [1e7 - 16., -1e7 + 16.] {
        h.canvas.set_items(&Arc::new(board(far)));
        let image = h.draw(&at(far));
        assert_eq!(difference(&image, &near), (0, 0), "at {far}");
    }
    // One thirty-second of a unit is one pixel, even at ten million.
    h.canvas.set_items(&Arc::new(board(1e7 - 16.)));
    let a = h.draw(&at(1e7 - 16.));
    let mut f = at(1e7 - 16.);
    f.view.center[0] += 1. / 32.;
    let b = h.draw(&f);
    for y in 0..256 {
        for x in 0..255 {
            let (p, q) = (b.get_pixel(x, y), a.get_pixel(x + 1, y));
            assert!(
                (0..4).all(|c| p[c].abs_diff(q[c]) <= 1),
                "{x},{y}: {p:?} {q:?}"
            );
        }
    }
}

#[test]
fn overlays() {
    let files = Files::default();
    files.add("red.png", &solid([255, 0, 0, 255]));
    files.add("cells.png", &cells(256));
    let items = Arc::new(vec![
        picture(1, "red.png", [0., 0., 50., 50.]),
        picture(2, "red.png", [60., 0., 50., 50.]),
        rect(3, [130., 10., 30., 30.], "#00ff00", 10.),
    ]);
    let Some(mut h) = harness(files, vec![]) else {
        return;
    };
    h.canvas.set_items(&items);
    let red = [255, 0, 0];
    let solo = HashSet::from([2]);
    let mut f = frame(256, 1.);
    f.solo = Some(&solo);
    let image = h.draw(&f);
    assert_pixel(&image, [25, 25], DARK);
    assert_pixel(&image, [85, 25], red);
    assert_pixel(&image, [130, 25], DARK);
    f.solo = None;
    f.skip = Some(2);
    let image = h.draw(&f);
    assert_pixel(&image, [25, 25], red);
    assert_pixel(&image, [85, 25], DARK);

    // A dragged item keeps its place in the order; `top` is above everything.
    let mut dragged = items[0].clone();
    dragged.bounds = [120., 0., 50., 50.];
    let moved = HashMap::from([(1, dragged)]);
    let top = [stroke(9, &[[0., 25.], [200., 25.]], "#0000ff", 6.)];
    let mut f = frame(256, 1.);
    f.moved = Some(&moved);
    f.top = &top;
    let image = h.draw(&f);
    assert_pixel(&image, [25, 10], DARK);
    assert_pixel(&image, [121, 2], red);
    assert_pixel(&image, [130, 12], [0, 255, 0]); // the frame stays above the dragged image
    assert_pixel(&image, [85, 25], [0, 0, 255]);
    let f = frame(256, 1.);
    let image = h.draw(&f);
    assert_pixel(&image, [25, 10], red);
    assert_pixel(&image, [121, 2], DARK);

    // Cropping: all of the picture, dimmed outside what is kept.
    let mut cropped = picture(5, "cells.png", [64., 64., 128., 128.]);
    cropped.picture_mut().unwrap().crop = Some([0.25, 0.25, 0.5, 0.5]);
    h.canvas.set_items(&Arc::new(vec![cropped]));
    let mut f = frame(256, 1.);
    f.crop = Some(Crop {
        id: 5,
        keep: [64., 64., 128., 128.],
    });
    let image = h.draw(&f);
    assert_pixel(&image, [80, 80], cell_color(2, 2));
    let dim = |c: u8, d: u8| ((u32::from(c) * 71 + u32::from(d) * 184) / 255) as u8;
    let [r, g, b] = cell_color(0, 0);
    assert_pixel(&image, [16, 16], [dim(r, 15), dim(g, 17), dim(b, 20)]);
}

#[test]
fn the_grid_follows_the_web_painter() {
    let Some(mut h) = harness(Files::default(), vec![]) else {
        return;
    };
    let mut f = frame(256, 1.);
    f.view.center = [0., 0.];
    f.grid = true;
    let image = h.draw(&f);
    // At zoom 1 the step is 26, with a dot on the board's origin.
    let lit = [54, 56, 61];
    assert_pixel(&image, [128, 128], lit);
    assert_pixel(&image, [154, 102], lit);
    assert_pixel(&image, [141, 141], DARK);
    // Half a dot wide of 1.5: the next pixel is half lit.
    assert_pixel(&image, [129, 128], [39, 41, 46]);
    // Zoom 0.75 gives a step of 39: 26 * 2^0.585.
    f.view.zoom = 0.75;
    let image = h.draw(&f);
    assert_pixel(&image, [128 + 39, 128], lit);
}

#[test]
fn live_pictures_and_posters() {
    let mut files = Files::default();
    files.posters.insert(2, png(&solid([0, 0, 255, 255])));
    let video = |id, x: f64| {
        let p = Picture {
            asset: format!("{id}.mp4"),
            ..Picture::default()
        };
        Item::new(id, Shape::Video(p), [x, 0., 40., 40.], "#ffffff", 1.)
    };
    let Some(mut h) = harness(files, vec![video(1, 0.), video(2, 50.)]) else {
        return;
    };
    let f = frame(128, 1.);
    let image = h.draw(&f);
    let waiting = [0x29, 0x2d, 0x35];
    assert_pixel(&image, [20, 20], waiting);
    assert_pixel(&image, [70, 20], [0, 0, 255]);
    let green = [0u8, 255, 0, 255].repeat(16);
    h.canvas
        .set_live(
            1,
            Live::Rgba {
                size: [4, 4],
                pixels: &green,
            },
        )
        .unwrap();
    assert!(h.canvas.needs_repaint());
    let image = h.draw(&f);
    assert_pixel(&image, [20, 20], [0, 255, 0]);
    // The next frame of the same size only replaces the pixels.
    let white = [255u8; 64];
    h.canvas
        .set_live(
            1,
            Live::Rgba {
                size: [4, 4],
                pixels: &white,
            },
        )
        .unwrap();
    let image = h.draw(&f);
    assert_eq!(h.canvas.stats().written, 0);
    assert_pixel(&image, [20, 20], [255; 3]);
    assert!(
        h.canvas
            .set_live(
                1,
                Live::Rgba {
                    size: [4, 5],
                    pixels: &white
                }
            )
            .is_err()
    );

    // A texture of the caller's own.
    let texture = h.target([8, 8], FORMAT);
    let mine = h.gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: texture.size(),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    h.gpu.queue.write_texture(
        mine.as_image_copy(),
        &[200u8, 100, 0, 255].repeat(64),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(32),
            rows_per_image: None,
        },
        mine.size(),
    );
    h.canvas
        .set_live(2, Live::Texture(mine.create_view(&Default::default())))
        .unwrap();
    let image = h.draw(&f);
    assert_pixel(&image, [70, 20], [200, 100, 0]);
    h.canvas.clear_live(1);
    h.canvas.clear_live(2);
    let image = h.draw(&f);
    assert_pixel(&image, [20, 20], waiting);
    assert_pixel(&image, [70, 20], [0, 0, 255]);
}

#[test]
fn an_idle_canvas_stays_idle_and_remembers_failures() {
    let files = Files::default();
    files.add("red.png", &solid([255, 0, 0, 255]));
    files.add("broken.png", &solid([0; 4]));
    files
        .files
        .lock()
        .unwrap()
        .insert("broken.png".into(), Arc::new(b"\x89PNG truncated".to_vec()));
    let files = Arc::new(files);
    let Some(gpu) = gpu() else { return };
    let mut h = Harness::new(gpu, files.clone(), options(), FORMAT);
    let items = Arc::new(vec![
        picture(1, "red.png", [0., 0., 50., 50.]),
        picture(2, "broken.png", [60., 0., 50., 50.]),
        picture(3, "missing.png", [120., 0., 50., 50.]),
        picture(4, "red.png", [600., 0., 50., 50.]),
    ]);
    h.canvas.set_items(&items);
    let f = frame(256, 1.);
    let image = h.draw(&f);
    let failed = [0x4a, 0x30, 0x36];
    assert_pixel(&image, [85, 25], failed);
    assert_pixel(&image, [145, 25], failed);
    assert_eq!(h.canvas.stats().failed, 2);
    assert!(h.wakes.load(Ordering::Relaxed) > 0);
    let (reads, wakes) = (
        files.reads.load(Ordering::Relaxed),
        h.wakes.load(Ordering::Relaxed),
    );
    let target = h.target(f.size, FORMAT);
    for n in 0..5 {
        let mut moved = f;
        moved.view.center[0] += f64::from(n);
        h.frame(&target, &moved);
        h.canvas.set_items(&items);
        assert!(!h.canvas.busy() && !h.canvas.needs_repaint());
        assert_eq!(h.canvas.stats().written, 0);
    }
    assert_eq!(files.reads.load(Ordering::Relaxed), reads);
    assert_eq!(h.wakes.load(Ordering::Relaxed), wakes);
    // Until asked to try again.
    files.add("broken.png", &solid([0, 255, 0, 255]));
    h.canvas.reload();
    let image = h.draw(&f);
    assert_pixel(&image, [85, 25], [0, 255, 0]);
}

#[test]
fn notes_are_reused_while_zooming_and_redrawn_after() {
    let scales = Arc::new(std::sync::Mutex::new(vec![]));
    let mut o = options();
    let (log, draw) = (scales.clone(), test_notes());
    o.notes = Arc::new(move |item: &Item, scale| {
        log.lock().unwrap().push(scale);
        draw(item, scale)
    });
    let Some(gpu) = gpu() else { return };
    let mut h = Harness::new(gpu, Arc::new(Files::default()), o, FORMAT);
    let items = Arc::new(vec![
        note(1, "same", [0., 0., 100., 50.], "#ffe4a1"),
        note(2, "same", [0., 60., 100., 50.], "#ffe4a1"),
    ]);
    h.canvas.set_items(&items);
    let f = frame(256, 1.);
    let image = h.draw(&f);
    assert_pixel(&image, [20, 20], [0; 3]);
    assert_pixel(&image, [80, 80], [0xff, 0xe4, 0xa1]);
    assert_eq!(*scales.lock().unwrap(), [1.], "equal notes share a picture");
    let zoomed = frame(256, 1.25);
    let target = h.target(f.size, FORMAT);
    h.frame(&target, &zoomed);
    // The old picture is scaled meanwhile.
    let image = h.read(&target);
    assert_pixel(&image, [100, 100], [0xff, 0xe4, 0xa1]);
    assert!(h.canvas.needs_repaint());
    assert_eq!(scales.lock().unwrap().len(), 1);
    h.settle(&target, &zoomed);
    assert_eq!(*scales.lock().unwrap(), [1., 1.25]);
    // Moving is not an edit; another text is.
    let mut edited = items.to_vec();
    edited[0].bounds[0] = 3.;
    edited[1] = note(2, "other", [0., 60., 100., 50.], "#ffe4a1");
    h.canvas.set_items(&Arc::new(edited));
    h.settle(&target, &zoomed);
    assert_eq!(*scales.lock().unwrap(), [1., 1.25, 1.25]);
}

#[test]
fn pictures_stay_within_the_budget() {
    let files = Files::default();
    let big = cells(1024);
    let items: Vec<Item> = (0..64u32)
        .map(|n| {
            let key = format!("{n}.png");
            files.add(&key, &big);
            let (x, y) = (f64::from(n % 8), f64::from(n / 8));
            picture(u64::from(n) + 1, &key, [x * 1000., y * 1000., 1000., 1000.])
        })
        .collect();
    let mut o = options();
    o.budget = 12 << 20;
    let Some(gpu) = gpu() else { return };
    let mut h = Harness::new(gpu, Arc::new(files), o, FORMAT);
    h.canvas.set_items(&Arc::new(items.clone()));
    // Each picture 64 pixels across: all fit at a small size.
    let all = frame(512, 0.064);
    let image = h.draw(&all);
    let s = h.canvas.stats();
    assert_eq!((s.resident, s.large, s.failed), (64, 0, 0), "{s:?}");
    assert!(s.texture_bytes <= 12 << 20, "{s:?}");
    assert_pixel(&image, [68, 4], cell_color(0, 0));
    // Look at each closely in turn: older large pictures make room.
    for (n, item) in items.iter().enumerate().take(12) {
        let mut close = frame(512, 0.6);
        close.view.center = item.center();
        let image = h.draw(&close);
        assert_pixel(&image, [272, 272], cell_color(4, 4));
        let s = h.canvas.stats();
        assert!(s.large >= 1 && s.texture_bytes <= 12 << 20, "{n}: {s:?}");
    }
    let image = h.draw(&all);
    assert_pixel(&image, [68, 4], cell_color(0, 0));
    // A much smaller budget still shows everything, only smaller.
    h.canvas.set_budget(3 << 20);
    let image = h.draw(&all);
    let s = h.canvas.stats();
    assert!(s.texture_bytes <= 3 << 20 && s.resident == 64, "{s:?}");
    assert_pixel(&image, [68, 4], cell_color(0, 0));
}

#[test]
fn srgb_targets_and_a_new_device_show_the_same_colors() {
    let files = Arc::new(Files::default());
    files.add("c.png", &solid([180, 90, 45, 255]));
    let Some(gpu) = gpu() else { return };
    let items = Arc::new(vec![picture(1, "c.png", [0., 0., 64., 64.])]);
    let f = frame(128, 1.);
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut h = Harness::new(gpu.clone(), files.clone(), options(), format);
    h.canvas.set_items(&items);
    let target = h.target(f.size, format);
    h.settle(&target, &f);
    let image = h.read(&target);
    assert_pixel(&image, [20, 20], [180, 90, 45]);
    assert_pixel(&image, [100, 100], DARK);
    let Some(other) = try_gpu(wgpu::Features::empty()) else {
        return;
    };
    h.canvas.restore(&other.device, &other.queue, FORMAT);
    h.gpu = other;
    let image = h.draw(&f);
    assert_pixel(&image, [20, 20], [180, 90, 45]);
}
