//! The window and exports have to draw the same lines.
mod common;

use common::*;
use refdesk_canvas::Frame;
use refdesk_core::{Item, Shape, ellipse};
use refdesk_render::{Scene, render};
use std::sync::Arc;

const SIZE: u32 = 300;

/// The mean difference of the pixels where either drew something, and how many
/// are off by more than an eighth.
fn compare(item: &Item, zoom: f64) -> Option<(f64, usize)> {
    let mut h = Harness::new(gpu()?, Arc::new(Files::default()), options(), FORMAT);
    h.canvas.set_items(&Arc::new(vec![item.clone()]));
    let view = view([SIZE; 2], zoom);
    let mut frame = Frame::new(view, [SIZE; 2], 1.);
    frame.background = Some("#000000");
    let window = h.draw(&frame);
    let items = [item.clone()];
    let scene = Scene {
        items: &items,
        view,
        size: [SIZE; 2],
        background: Some("#000000"),
        max_side: 2048,
    };
    let export = render(&scene, &Files::default()).unwrap();
    let (mut sum, mut drawn, mut off) = (0., 0, 0);
    for (a, b) in window.pixels().zip(export.pixels()) {
        let by = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap();
        if a[0] > 0 || b[0] > 0 {
            drawn += 1;
            sum += f64::from(by);
        }
        off += usize::from(by > 32);
    }
    assert!(drawn > 50, "nothing to compare");
    Some((sum / f64::from(drawn), off))
}

fn pen(points: Vec<[f64; 2]>, pressure: Vec<f32>, size: f64) -> Item {
    Item::path(1, Shape::Stroke { points, pressure }, "#ffffff", size)
}

#[test]
fn the_window_and_exports_draw_the_same_lines() {
    let wave = |step: usize| -> Vec<[f64; 2]> {
        (20..280)
            .step_by(step)
            .map(|x| {
                let x = x as f64;
                [x, 150. + 90. * (x / 40.).sin()]
            })
            .collect()
    };
    let press = |n: usize| {
        (0..n)
            .map(|i| if i % 2 == 0 { 0.2 } else { 1. })
            .collect::<Vec<f32>>()
    };
    let coarse = wave(30);
    let count = coarse.len();
    let zigzag = vec![[30., 30.], [270., 60.], [40., 120.], [260., 260.]];
    let mut crossing = pen(
        vec![[30., 30.], [270., 270.], [270., 30.], [30., 270.]],
        vec![],
        24.,
    );
    crossing.opacity = 0.5;
    let mut turned = pen(coarse.clone(), vec![], 10.);
    turned.rot = 30.;
    let tiny: Vec<_> = wave(3).iter().map(|p| p.map(|v| v / 20.)).collect();
    let far: Vec<_> = wave(30).iter().map(|p| p.map(|v| v * 20.)).collect();
    for (name, item, zoom) in [
        ("fine curve", pen(wave(4), vec![], 6.), 1.),
        ("coarse curve", pen(coarse.clone(), vec![], 12.), 1.),
        ("corners", pen(zigzag, vec![], 14.), 1.),
        ("pressure", pen(coarse, press(count), 30.), 1.),
        ("see-through", crossing, 1.),
        ("turned", turned, 1.),
        ("dot", pen(vec![[150., 150.]], vec![], 60.), 1.),
        (
            "circle",
            pen(ellipse([40., 80., 220., 140.]), vec![], 8.),
            1.,
        ),
        (
            "large circle",
            pen(ellipse([-3700., -1850., 4000., 4000.]), vec![], 8.),
            1.,
        ),
        ("zoomed in", pen(tiny, vec![], 0.4), 20.),
        ("thin", pen(far, vec![], 6.), 0.05),
        (
            "rectangle",
            rect(1, [60., 60., 180., 120.], "#ffffff", 9.),
            1.,
        ),
        (
            "arrow",
            Item::path(
                1,
                Shape::Arrow {
                    points: [[40., 40.], [250., 220.]],
                },
                "#ffffff",
                8.,
            ),
            1.,
        ),
    ] {
        let Some((mean, off)) = compare(&item, zoom) else {
            return;
        };
        // Both smooth edges, each in its own way, and a thin line is all edge.
        let most = if name == "thin" { 30. } else { 5. };
        assert!(
            mean < most && off < 150,
            "{name}: {mean:.1} a pixel, {off} far off"
        );
    }
}
