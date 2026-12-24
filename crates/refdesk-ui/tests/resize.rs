//! Resize handles, driven through the widget without a GPU.

mod common;

use common::*;
use egui::vec2;
use refdesk_core::{Change, Edit, Item, Shape};
use refdesk_ui::Mark;

#[test]
fn a_group_scales_from_a_corner_as_one_edit() {
    let items = vec![
        rect(1, [0., 0., 100., 100.]),
        rect(2, [200., 50., 50., 50.]),
    ];
    let mut h = harness(items, vec![1, 2], 1.);
    let at = corner(&h);
    drag(&mut h, at, vec2(25., 10.));
    let source = &h.state().source;
    assert_eq!(source.applied.len(), 1, "one undo step");
    let Edit::Change(changes) = &source.applied[0] else {
        panic!("not a change: {:?}", source.applied)
    };
    assert_eq!(changes.len(), 2);
    // With the lines of 2 around them, as they are seen.
    let [x, y, w, e] = source.items[0].framed();
    assert!(
        (x + 1.).abs() < 1e-6 && (y + 1.).abs() < 1e-6,
        "the anchor corner stays: {x} {y}"
    );
    assert!(
        (w - 112.2).abs() < 0.1 && (e - 112.2).abs() < 0.1,
        "{w} {e}"
    );
}

#[test]
fn a_handle_is_hit_at_any_zoom() {
    for zoom in [0.1, 1., 8.] {
        let mut h = harness(vec![rect(1, [0., 0., 20., 20.])], vec![1], zoom);
        let at = corner(&h);
        drag(&mut h, at, vec2(10., 10.));
        assert_eq!(h.state().source.applied.len(), 1, "zoom {zoom}");
        let w = h.state().source.items[0].bounds[2];
        assert!(w > 20., "zoom {zoom}: {w}");

        // Well outside the handle, a drag on empty board starts a marquee.
        let mut h = harness(vec![rect(1, [0., 0., 20., 20.])], vec![1], zoom);
        let far = corner(&h) + vec2(40., 40.);
        drag(&mut h, far, vec2(10., 10.));
        assert!(h.state().source.applied.is_empty(), "zoom {zoom}");
        assert!(h.state().source.selection.is_empty(), "zoom {zoom}");
    }
}

#[test]
fn a_small_image_stays_draggable() {
    // At this zoom its corner handle is only 5 px across, so its middle moves it.
    let mut h = harness(vec![image(1, [0., 0., 20., 20.])], vec![1], 0.5);
    let middle = screen(&h, [10., 10.]);
    drag(&mut h, middle, vec2(10., 0.));
    let applied = &h.state().source.applied;
    assert_eq!(applied.len(), 1);
    assert!(
        matches!(applied[0], Edit::Change(ref c) if matches!(c[0].1, Change::Move(_))),
        "{applied:?}"
    );

    let mut h = harness(vec![image(1, [0., 0., 20., 20.])], vec![1], 0.5);
    let at = corner(&h);
    drag(&mut h, at, vec2(10., 10.));
    let applied = &h.state().source.applied;
    assert!(
        matches!(applied[0], Edit::Change(ref c) if matches!(c[0].1, Change::Scale { .. })),
        "{applied:?}"
    );
}

#[test]
fn a_note_reflows_with_a_minimum_width_and_height() {
    let text = "some words that wrap over several lines when the note is narrow";
    let mut h = harness(vec![note(1, text, [0., 0., 300., 40.])], vec![1], 1.);
    // The width handle is at the middle of the right edge.
    let at = screen(&h, [300., 20.]) + vec2(4., 0.);
    drag(&mut h, at, vec2(-1000., 0.));
    let [_, _, w, e] = h.state().source.items[0].bounds;
    assert!((w - 56.).abs() < 0.01, "the least width is 3.5 × 16: {w}");
    assert!(e > 40., "the text wraps to more lines: {e}");

    // The height handle makes the box at least as tall as dragged.
    h.state_mut().source.view.center = [w / 2., e / 2.];
    h.run();
    let at = screen(&h, [w / 2., e]) + vec2(0., 4.);
    drag(&mut h, at, vec2(0., 50.));
    let [_, _, w2, e2] = h.state().source.items[0].bounds;
    assert!((w2 - w).abs() < 0.01);
    assert!(e2 >= e + 49., "{e} then {e2}");
}

#[test]
fn a_drag_is_clamped_and_all_or_nothing() {
    let mut h = harness(vec![rect(1, [0., 0., 10., 10.])], vec![1], 1.);
    let at = corner(&h);
    drag(&mut h, at, vec2(100000., 100000.));
    let w = h.state().source.items[0].bounds[2];
    assert!((w - 1000.).abs() < 0.01, "scaled by at most 100: {w}");

    // Shrinking about the far corner would push this item's left past the
    // board's limit, so nothing moves at all.
    let near_limit = rect(2, [1e7 - 50., 0., 100., 100.]);
    let mut h = harness(vec![near_limit], vec![2], 1.);
    h.state_mut().source.view.center = [1e7, 50.];
    h.run();
    let at = screen(&h, [1e7 - 50., 0.]) + vec2(-4., -4.);
    drag(&mut h, at, vec2(1000., 1000.));
    assert!(h.state().source.applied.is_empty());
    assert_eq!(
        h.state().source.items[0].bounds,
        [1e7 - 50., 0., 100., 100.]
    );
}

#[test]
fn a_rotated_item_keeps_its_angle_and_anchor() {
    let mut item = rect(1, [0., 0., 100., 50.]);
    item.rot = 30.;
    let mut h = harness(vec![item], vec![1], 1.);
    let [x, y, w, e] = h.state().source.items[0].framed();
    let at = screen(&h, [x + w, y + e]) + vec2(4., 4.);
    drag(&mut h, at, vec2(30., 20.));
    let item = &h.state().source.items[0];
    assert_eq!(item.rot, 30.);
    let [nx, ny, ..] = item.framed();
    assert!((nx - x).abs() < 0.01 && (ny - y).abs() < 0.01, "{nx} {ny}");
    assert!(item.bounds[2] > 100.);
}

#[test]
fn escape_cancels_a_resize() {
    let mut h = harness(vec![rect(1, [0., 0., 100., 100.])], vec![1], 1.);
    let at = corner(&h);
    h.hover_at(at);
    h.run();
    button(&mut h, at, true);
    h.hover_at(at + vec2(20., 20.));
    h.run();
    h.state_mut().widget.tools.cancel();
    button(&mut h, at + vec2(20., 20.), false);
    h.run();
    assert!(h.state().source.applied.is_empty());
    assert_eq!(h.state().source.items[0].bounds, [0., 0., 100., 100.]);
}

#[test]
fn handles_show_only_for_open_items() {
    let handles = |h: &egui_kittest::Harness<State>| {
        h.state()
            .widget
            .marks()
            .iter()
            .filter(|m| matches!(m, Mark::Handle { .. }))
            .count()
    };
    let mut h = harness(vec![rect(1, [0., 0., 100., 100.])], vec![1], 1.);
    h.run();
    assert_eq!(handles(&h), 4);
    // A single note adds its width and height handles.
    let mut h = harness(vec![note(1, "a note", [0., 0., 100., 40.])], vec![1], 1.);
    h.run();
    assert_eq!(handles(&h), 6);
    // Locked items have none.
    let mut locked = rect(1, [0., 0., 100., 100.]);
    locked.locked = true;
    let mut h = harness(vec![locked], vec![1], 1.);
    h.run();
    assert_eq!(handles(&h), 0);
}

#[test]
fn a_picture_scales_from_its_outline_keeping_its_turn() {
    let mut item = image(1, [0., 0., 100., 50.]);
    item.rot = 20.;
    let mut h = harness(vec![item], vec![1], 1.);
    let [x, y, w, e] = h.state().source.items[0].outline();
    let at = screen(&h, [x + w, y + e]) + vec2(4., 4.);
    drag(&mut h, at, vec2(20., 20.));
    let item = &h.state().source.items[0];
    assert_eq!(item.rot, 20.);
    let [nx, ny, ..] = item.outline();
    assert!((nx - x).abs() < 0.01 && (ny - y).abs() < 0.01, "{nx} {ny}");
}

#[test]
fn a_note_scales_along_its_own_axes() {
    // A turned note's handles are on its turned box, and the opposite corner
    // stays put as it reflows.
    let mut item = note(
        1,
        "a few words of a note that can wrap",
        [0., 0., 200., 80.],
    );
    item.rot = 30.;
    let mut h = harness(vec![item], vec![1], 1.);
    let before = h.state().source.items[0].clone();
    let anchor = before.corners()[0];
    let at = screen(&h, before.corners()[2]) + vec2(4., 4.);
    drag(&mut h, at, vec2(15., 10.));
    let after = &h.state().source.items[0];
    assert_eq!(after.rot, 30.);
    let moved = after.corners()[0];
    assert!(
        (moved[0] - anchor[0]).abs() < 0.01 && (moved[1] - anchor[1]).abs() < 0.01,
        "{moved:?} from {anchor:?}"
    );
    assert!(matches!(after.shape, Shape::Note { .. }));
}

/// The frame goes around the painted line, and so do its handles: with a thick
/// line they were inside it.
#[test]
fn the_handles_of_a_thick_line_are_on_its_frame() {
    let shape = Shape::Stroke {
        points: vec![[0., 0.], [100., 100.]],
        pressure: vec![],
    };
    let thick = Item::path(1, shape, "#ff855e", 60.);
    let mut h = harness(vec![thick], vec![1], 1.);
    // The frame is 30 outside the points, and the handle 4 outside of that.
    let at = screen(&h, [130., 130.]) + vec2(4., 4.);
    drag(&mut h, at, vec2(40., 40.));
    let item = &h.state().source.items[0];
    let [x, y, w, _] = item.framed();
    assert!((x + 30.).abs() < 1e-6 && (y + 30.).abs() < 1e-6, "{x} {y}");
    assert!((w - 200.).abs() < 0.01, "{w}");
    assert_eq!(h.state().source.applied.len(), 1);
    // Where they were before there is only the line.
    let at = screen(&h, [0., 0.]) - vec2(4., 4.);
    drag(&mut h, at, vec2(20., 0.));
    let moved = h.state().source.items[0].framed();
    assert!((moved[0] + 10.).abs() < 1e-6 && (moved[2] - w).abs() < 1e-6);
}
