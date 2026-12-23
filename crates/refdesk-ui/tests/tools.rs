//! The drawing tools, driven through the widget without a GPU.

mod common;

use common::*;
use egui::vec2;
use refdesk_core::{Edit, Shape};
use refdesk_ui::Tool;

fn tool(h: &mut egui_kittest::Harness<State>, tool: Tool) {
    h.state_mut().widget.tools.set_tool(tool);
    h.run();
}

#[test]
fn a_pen_stroke_keeps_its_points_apart_and_is_one_add() {
    let mut h = harness(vec![], vec![], 1.);
    tool(&mut h, Tool::Pen);
    let from = screen(&h, [0., 0.]);
    h.hover_at(from);
    h.run();
    button(&mut h, from, true);
    // Too short to count, then far enough.
    h.hover_at(from + vec2(0.3, 0.));
    h.run();
    h.hover_at(from + vec2(10., 10.));
    h.run();
    button(&mut h, from + vec2(10., 10.), false);
    h.run();
    let applied = &h.state().source.applied;
    assert_eq!(applied.len(), 1);
    let Edit::Add(items) = &applied[0] else {
        panic!("not an add: {applied:?}")
    };
    let Shape::Stroke { points, .. } = &items[0].shape else {
        panic!("not a stroke")
    };
    assert_eq!(points.len(), 2, "the small move was left out");
}

#[test]
fn a_click_with_the_pen_is_a_dot() {
    let mut h = harness(vec![], vec![], 1.);
    tool(&mut h, Tool::Pen);
    let at = screen(&h, [5., 5.]);
    h.hover_at(at);
    h.run();
    button(&mut h, at, true);
    button(&mut h, at, false);
    h.run();
    let Edit::Add(items) = &h.state().source.applied[0] else {
        panic!("not an add")
    };
    let Shape::Stroke { points, .. } = &items[0].shape else {
        panic!("not a stroke")
    };
    assert_eq!(points, &[[5., 5.]]);
}

#[test]
fn an_arrow_follows_the_pointer() {
    let mut h = harness(vec![], vec![], 1.);
    tool(&mut h, Tool::Arrow);
    let from = screen(&h, [0., 0.]);
    h.hover_at(from);
    h.run();
    button(&mut h, from, true);
    h.hover_at(from + vec2(30., 20.));
    h.run();
    button(&mut h, from + vec2(30., 20.), false);
    h.run();
    let Edit::Add(items) = &h.state().source.applied[0] else {
        panic!("not an add")
    };
    let Shape::Arrow { points } = &items[0].shape else {
        panic!("not an arrow")
    };
    assert_eq!(points, &[[0., 0.], [30., 20.]]);
}

#[test]
fn a_tiny_rectangle_is_dropped() {
    let mut h = harness(vec![], vec![], 1.);
    tool(&mut h, Tool::Rect);
    let from = screen(&h, [0., 0.]);
    h.hover_at(from);
    h.run();
    button(&mut h, from, true);
    h.hover_at(from + vec2(0.4, 0.4));
    h.run();
    button(&mut h, from + vec2(0.4, 0.4), false);
    h.run();
    assert!(h.state().source.applied.is_empty());

    button(&mut h, from, true);
    h.hover_at(from + vec2(30., 20.));
    h.run();
    button(&mut h, from + vec2(30., 20.), false);
    h.run();
    let Edit::Add(items) = &h.state().source.applied[0] else {
        panic!("not an add")
    };
    assert_eq!(items[0].bounds, [0., 0., 30., 20.]);
}

#[test]
fn the_eraser_takes_a_sweep_as_one_remove_and_spares_notes() {
    let stroke = refdesk_core::Item::path(
        1,
        Shape::Stroke {
            points: vec![[0., 0.], [100., 0.]],
            pressure: vec![],
        },
        "#ffffff",
        4.,
    );
    let mut h = harness(
        vec![stroke, note(2, "kept", [40., -20., 60., 40.])],
        vec![],
        1.,
    );
    tool(&mut h, Tool::Eraser);
    let from = screen(&h, [10., 0.]);
    h.hover_at(from);
    h.run();
    button(&mut h, from, true);
    h.hover_at(from + vec2(50., 0.));
    h.run();
    h.hover_at(from + vec2(80., 0.));
    h.run();
    button(&mut h, from + vec2(80., 0.), false);
    h.run();
    let applied = &h.state().source.applied;
    assert_eq!(applied.len(), 1, "one undo step for the sweep");
    assert_eq!(applied[0], Edit::Remove(vec![1]));

    // Sweeping where there is nothing adds no step.
    let at = screen(&h, [0., 200.]);
    h.hover_at(at);
    h.run();
    button(&mut h, at, true);
    button(&mut h, at, false);
    h.run();
    assert_eq!(h.state().source.applied.len(), 1);
}
