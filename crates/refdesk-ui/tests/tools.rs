//! The drawing tools, driven through the widget without a GPU.

mod common;

use common::*;
use egui::{Modifiers, Pos2, Vec2, vec2};
use refdesk_core::{Edit, Item, Shape, ellipse};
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
fn the_eraser_takes_a_sweep_as_one_step_and_spares_notes() {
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
    assert_eq!(applied[0], Edit::Replace(vec![(1, vec![])]));

    // Sweeping where there is nothing adds no step.
    let at = screen(&h, [0., 200.]);
    h.hover_at(at);
    h.run();
    button(&mut h, at, true);
    button(&mut h, at, false);
    h.run();
    assert_eq!(h.state().source.applied.len(), 1);
}

/// Hold these from now on, with the pointer at rest.
fn hold(h: &mut egui_kittest::Harness<State>, modifiers: Modifiers) {
    h.event(egui::Event::ModifiersChanged(modifiers));
    h.run();
}

/// Press on the middle of the board and drag through these points, in screen
/// pixels from there.
fn draw(h: &mut egui_kittest::Harness<State>, through: &[Vec2]) -> Pos2 {
    let from = screen(h, [0., 0.]);
    h.hover_at(from);
    h.run();
    button(h, from, true);
    h.run();
    for &by in through {
        h.hover_at(from + by);
        h.run();
    }
    from + *through.last().unwrap()
}

/// What is shown while drawing.
fn shown(h: &egui_kittest::Harness<State>) -> Item {
    let State { source, widget, .. } = h.state();
    let mut top = widget.tools.preview(source, widget.area(), false, None).top;
    assert_eq!(top.len(), 1);
    top.remove(0)
}

/// Release with these held. The mark is one edit, and what was shown last.
fn finish(h: &mut egui_kittest::Harness<State>, at: Pos2, modifiers: Modifiers) -> Item {
    let (before, shown) = (h.state().source.applied.len(), shown(h));
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers,
    });
    h.run();
    let applied = &h.state().source.applied;
    assert_eq!(applied.len(), before + 1, "one undo step");
    assert_eq!(applied[before], Edit::Add(vec![shown.clone()]));
    shown
}

fn points(item: &Item) -> &[[f64; 2]] {
    match &item.shape {
        Shape::Stroke { points, .. } => points,
        Shape::Arrow { points } => points,
        _ => panic!("no line: {item:?}"),
    }
}

#[track_caller]
fn near(a: [f64; 2], b: [f64; 2]) {
    let off = refdesk_core::dist(a, b);
    assert!(off < 1e-3, "{a:?} is not {b:?}");
}

#[test]
fn a_circle_is_the_stroke_that_the_engine_makes() {
    // Up and to the left, so that the box is not simply from press to pointer.
    let mut h = harness(vec![], vec![], 1.);
    tool(&mut h, Tool::Ellipse);
    let end = draw(&mut h, &[vec2(10., 10.), vec2(-60., -40.)]);
    let item = finish(&mut h, end, Modifiers::NONE);
    assert_eq!(points(&item), ellipse([-60., -40., 60., 40.]));
    near([item.bounds[0], item.bounds[1]], [-60., -40.]);
    near([item.bounds[2], item.bounds[3]], [60., 40.]);
}

#[test]
fn a_tiny_circle_is_dropped() {
    let mut h = harness(vec![], vec![], 1.);
    tool(&mut h, Tool::Ellipse);
    let end = draw(&mut h, &[vec2(0.4, 0.4)]);
    button(&mut h, end, false);
    h.run();
    assert!(h.state().source.applied.is_empty());
}

#[test]
fn shift_makes_squares_and_true_circles_at_once() {
    for of in [Tool::Rect, Tool::Ellipse] {
        let mut h = harness(vec![], vec![], 1.);
        tool(&mut h, of);
        let end = draw(&mut h, &[vec2(-60., 25.)]);
        near([shown(&h).bounds[2], shown(&h).bounds[3]], [60., 25.]);
        hold(&mut h, Modifiers::SHIFT);
        let [x, y, w, e] = shown(&h).bounds;
        near([x, y], [-60., 0.]);
        near([w, e], [60., 60.]);
        hold(&mut h, Modifiers::NONE);
        near([shown(&h).bounds[2], shown(&h).bounds[3]], [60., 25.]);
        hold(&mut h, Modifiers::SHIFT);
        let item = finish(&mut h, end, Modifiers::SHIFT);
        near([item.bounds[2], item.bounds[3]], [60., 60.]);
    }
}

#[test]
fn shift_makes_a_pen_line_straight_until_the_release() {
    let mut h = harness(vec![], vec![], 1.);
    tool(&mut h, Tool::Pen);
    let from = screen(&h, [0., 0.]);
    draw(&mut h, &[vec2(30., -50.), vec2(100., 30.)]);
    assert_eq!(points(&shown(&h)).len(), 3);
    hold(&mut h, Modifiers::SHIFT);
    // At rest, from where the pen went down, and at any angle.
    let line = shown(&h);
    assert_eq!(points(&line).len(), 2);
    near(points(&line)[0], [0., 0.]);
    near(points(&line)[1], [100., 30.]);
    near([line.bounds[2], line.bounds[3]], [100., 30.]);
    // Letting go of Shift a moment before the button leaves no hook.
    hold(&mut h, Modifiers::NONE);
    let end = from + vec2(100., 60.);
    h.hover_at(end);
    h.run();
    let item = finish(&mut h, end, Modifiers::NONE);
    assert_eq!(points(&item).len(), 2);
    near(points(&item)[1], [100., 60.]);

    // The next one is freehand again.
    draw(&mut h, &[vec2(30., -50.), vec2(100., 30.)]);
    assert_eq!(points(&shown(&h)).len(), 3);
}

#[test]
fn a_straight_pen_line_sticks_to_clean_angles_only_nearby() {
    for (by, to) in [
        (vec2(100., 4.), [100., 0.]),
        (vec2(100., 7.), [100., 7.]),
        (vec2(-3., -100.), [0., -100.]),
        (vec2(-102., 98.), [-100., 100.]),
        (vec2(100., 80.), [100., 80.]),
    ] {
        let mut h = harness(vec![], vec![], 1.);
        tool(&mut h, Tool::Pen);
        hold(&mut h, Modifiers::SHIFT);
        let end = draw(&mut h, &[by]);
        let item = finish(&mut h, end, Modifiers::SHIFT);
        near(points(&item)[1], to);
    }
}

#[test]
fn shift_holds_an_arrow_to_steps_of_45_degrees() {
    for (by, to) in [
        (vec2(100., 40.), [100., 0.]),
        (vec2(100., 44.), [72., 72.]),
        (vec2(-40., -100.), [0., -100.]),
        (vec2(-80., 60.), [-70., 70.]),
    ] {
        let mut h = harness(vec![], vec![], 1.);
        tool(&mut h, Tool::Arrow);
        let end = draw(&mut h, &[by]);
        near(points(&shown(&h))[1], [by.x.into(), by.y.into()]);
        hold(&mut h, Modifiers::SHIFT);
        near(points(&shown(&h))[1], to);
        let item = finish(&mut h, end, Modifiers::SHIFT);
        near(points(&item)[1], to);
    }
}

#[test]
fn a_pen_stroke_that_turns_back_keeps_its_whole_box() {
    let mut h = harness(vec![], vec![], 1.);
    tool(&mut h, Tool::Pen);
    let end = draw(&mut h, &[vec2(100., 80.), vec2(20., 10.)]);
    let item = finish(&mut h, end, Modifiers::NONE);
    near([item.bounds[0], item.bounds[1]], [0., 0.]);
    near([item.bounds[2], item.bounds[3]], [100., 80.]);
}

#[test]
fn a_circle_is_resized_and_erased_like_any_line() {
    let mut h = harness(vec![], vec![], 1.);
    tool(&mut h, Tool::Ellipse);
    let end = draw(&mut h, &[vec2(80., 60.)]);
    finish(&mut h, end, Modifiers::NONE);
    let id = h.state().source.items[0].id;
    h.state_mut().source.selection = vec![id];
    tool(&mut h, Tool::Select);
    let from = corner(&h);
    // Twice as large, with the line of 3 around it, whose corner stays.
    drag(&mut h, from, vec2(83., 63.));
    let bigger = &h.state().source.items[0];
    for (a, b) in points(bigger).iter().zip(ellipse([1.5, 1.5, 160., 120.])) {
        near(*a, b);
    }
    // The eraser goes for the line, not for what is inside.
    tool(&mut h, Tool::Eraser);
    let middle = screen(&h, [80., 60.]);
    drag(&mut h, middle, vec2(20., 0.));
    assert_eq!(h.state().source.items.len(), 1);
    drag(&mut h, middle, vec2(100., 0.));
    let open = &h.state().source.items[0];
    assert_ne!(points(open).first(), points(open).last(), "a gap");
}

#[test]
fn the_eraser_rubs_out_only_what_it_goes_over() {
    let mut h = harness(vec![], vec![], 1.);
    tool(&mut h, Tool::Pen);
    let end = draw(&mut h, &[vec2(100., 0.), vec2(200., 0.)]);
    finish(&mut h, end, Modifiers::NONE);
    let whole = points(&h.state().source.items[0]).to_vec();
    let middle = [(whole[0][0] + whole[whole.len() - 1][0]) / 2., whole[0][1]];
    tool(&mut h, Tool::Eraser);
    let at = screen(&h, middle);
    drag(&mut h, at - vec2(0., 30.), vec2(0., 60.));
    let State { source, .. } = h.state();
    let [left, right] = &source.items[..] else {
        panic!("{:?}", source.items)
    };
    assert_eq!(points(left)[0], whole[0]);
    assert_eq!(points(right).last(), whole.last());
    let gap = points(right)[0][0] - points(left)[points(left).len() - 1][0];
    // The brush of 14, and the round ends of the line of 3.
    assert!((gap - 17.).abs() < 0.1, "{gap}");
}
