//! The crop tool and the color picker, driven through the widget without a GPU.

// Not every helper is needed here.
#[allow(dead_code)]
mod common;

use common::*;
use egui::{CursorIcon, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use refdesk_core::{Item, Pt, Rect};
use refdesk_ui::{Command, Mark, Tool};
use std::sync::Arc;

type Window = Harness<'static, State>;

/// A 200 by 100 picture around the middle of the board.
const PICTURE: Rect = [-100., -50., 200., 100.];

fn send(h: &mut Window, command: Command) {
    let state = h.state_mut();
    state.widget.command(&mut state.source, command);
    h.run();
}

/// The picture alone, selected, with a crop started.
fn cropping(item: Item, zoom: f64) -> Window {
    let id = item.id;
    let mut h = harness(vec![item], vec![id], zoom);
    send(&mut h, Command::Crop);
    assert_eq!(h.state().widget.tools.tool(), Tool::Crop);
    h
}

fn picture(rot: f64, turns: u8, mirror: bool, crop: Option<Rect>) -> Item {
    let mut item = image(1, PICTURE);
    item.rot = rot;
    let p = item.picture_mut().unwrap();
    (p.turns, p.mirror, p.crop) = (turns, mirror, crop);
    item
}

fn pull(h: &mut Window, from: Pt, by: [f32; 2]) {
    let from = screen(h, from);
    drag(h, from, vec2(by[0], by[1]));
}

fn item(h: &Window) -> &Item {
    &h.state().source.items[0]
}

fn crop_of(h: &Window) -> Option<Rect> {
    item(h).picture().unwrap().crop
}

/// The frame as it is drawn, from its top left corner clockwise.
fn frame(h: &Window) -> [Pt; 4] {
    h.state()
        .widget
        .marks()
        .iter()
        .find_map(|m| match m {
            Mark::Crop(corners) => Some(*corners),
            _ => None,
        })
        .expect("a crop frame")
}

fn near<const N: usize>(a: [f64; N], b: [f64; N]) {
    assert!(
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3),
        "{a:?} is not {b:?}"
    );
}

/// The frame of an unturned picture as a rectangle.
fn keep(h: &Window) -> Rect {
    let [a, _, c, _] = frame(h);
    [a[0], a[1], c[0] - a[0], c[1] - a[1]]
}

#[test]
fn each_of_the_eight_handles_moves_its_own_edges() {
    // Where the handle is, and the frame after pulling it by (30, 20).
    let cases = [
        ([-100., -50.], [-70., -30., 170., 80.]),
        ([0., -50.], [-100., -30., 200., 80.]),
        ([100., -50.], [-100., -30., 200., 80.]),
        ([100., 0.], [-100., -50., 200., 100.]),
        ([100., 50.], [-100., -50., 200., 100.]),
        ([0., 50.], [-100., -50., 200., 100.]),
        ([-100., 50.], [-70., -50., 170., 100.]),
        ([-100., 0.], [-70., -50., 170., 100.]),
    ];
    for (handle, expected) in cases {
        let mut h = cropping(picture(0., 0, false, None), 1.);
        pull(&mut h, handle, [30., 20.]);
        near(keep(&h), expected);
        assert!(h.state().source.applied.is_empty(), "not applied yet");
    }
    // Pulled inwards, the other four move too.
    let cases = [
        ([100., -50.], [-30., 20.], [-100., -30., 170., 80.]),
        ([100., 0.], [-30., -20.], [-100., -50., 170., 100.]),
        ([100., 50.], [-30., -20.], [-100., -50., 170., 80.]),
        ([0., 50.], [-30., -20.], [-100., -50., 200., 80.]),
    ];
    for (handle, by, expected) in cases {
        let mut h = cropping(picture(0., 0, false, None), 1.);
        pull(&mut h, handle, by);
        near(keep(&h), expected);
    }
}

#[test]
fn several_drags_are_applied_by_enter_as_one_edit() {
    let mut h = cropping(picture(0., 0, false, None), 1.);
    pull(&mut h, [-100., 0.], [50., 0.]);
    pull(&mut h, [0., -50.], [0., 25.]);
    near(keep(&h), [-50., -25., 150., 75.]);
    near(item(&h).bounds, PICTURE);
    send(&mut h, Command::Enter);
    assert_eq!(h.state().source.applied.len(), 1);
    near(item(&h).bounds, [-50., -25., 150., 75.]);
    near(crop_of(&h).unwrap(), [0.25, 0.25, 0.75, 0.75]);
    assert_eq!(h.state().widget.tools.tool(), Tool::Select);
    assert_eq!(h.state().source.selection, [1]);
}

#[test]
fn a_press_outside_applies_and_does_nothing_else() {
    let other = image(2, [200., 100., 50., 50.]);
    let mut h = harness(vec![picture(0., 0, false, None), other], vec![1], 1.);
    send(&mut h, Command::Crop);
    pull(&mut h, [100., 0.], [-100., 0.]);
    // On the other picture, which is not selected by that.
    pull(&mut h, [225., 125.], [0., 0.]);
    assert_eq!(h.state().widget.tools.tool(), Tool::Select);
    assert_eq!(h.state().source.applied.len(), 1);
    near(item(&h).bounds, [-100., -50., 100., 100.]);
    assert_eq!(h.state().source.selection, [1]);
}

#[test]
fn c_again_applies() {
    let mut h = cropping(picture(0., 0, false, None), 1.);
    pull(&mut h, [100., 0.], [-100., 0.]);
    send(&mut h, Command::Crop);
    assert_eq!(h.state().source.applied.len(), 1);
    assert_eq!(h.state().widget.tools.tool(), Tool::Select);
}

#[test]
fn the_frame_moves_but_stays_on_the_picture() {
    let mut h = cropping(picture(0., 0, false, Some([0.25, 0.25, 0.5, 0.5])), 1.);
    // The cropped picture shows 200 by 100 of a whole of 400 by 200.
    near(keep(&h), PICTURE);
    pull(&mut h, [0., 0.], [30., -20.]);
    near(keep(&h), [-70., -70., 200., 100.]);
    pull(&mut h, [30., -20.], [900., 900.]);
    near(keep(&h), [0., 0., 200., 100.]);
    send(&mut h, Command::Enter);
    near(crop_of(&h).unwrap(), [0.5, 0.5, 0.5, 0.5]);
}

#[test]
fn a_frame_is_neither_smaller_than_the_limit_nor_larger_than_the_picture() {
    for zoom in [0.5, 1., 4., 32.] {
        let mut h = cropping(picture(0., 0, false, None), zoom);
        // The top left corner in the middle of the window.
        h.state_mut().source.view.center = [-100., -50.];
        h.run();
        // Past the right edge, and past the bottom.
        let from = screen(&h, [-100., -50.]);
        drag(&mut h, from, vec2(8000., 8000.));
        // Eight screen pixels, but never less than the board would accept.
        let [.., w, height] = keep(&h);
        near(
            [w, height],
            [0.4, 0.2].map(|side| f64::max(8. / zoom, side)),
        );
        send(&mut h, Command::Enter);
        near([item(&h).bounds[2], item(&h).bounds[3]], [w, height]);
    }
    // Pulling outwards on a whole picture changes nothing.
    let mut h = cropping(picture(0., 0, false, None), 1.);
    pull(&mut h, [100., 50.], [40., 40.]);
    near(keep(&h), PICTURE);
    send(&mut h, Command::Enter);
    assert!(h.state().source.applied.is_empty());
}

#[test]
fn an_unchanged_crop_is_no_edit() {
    let cropped = Some([0.1, 0.2, 0.3, 0.4]);
    let mut h = cropping(picture(30., 1, true, cropped), 1.);
    send(&mut h, Command::Enter);
    assert!(h.state().source.applied.is_empty());
    assert_eq!(h.state().widget.tools.tool(), Tool::Select);

    // A click on a handle, and a drag back to where it started.
    send(&mut h, Command::Crop);
    let [a, _, c, _] = frame(&h);
    let middle = [(a[0] + c[0]) / 2., (a[1] + c[1]) / 2.];
    pull(&mut h, a, [0., 0.]);
    let from = screen(&h, middle);
    h.hover_at(from);
    h.run();
    button(&mut h, from, true);
    h.hover_at(from + vec2(20., 10.));
    h.run();
    h.hover_at(from);
    h.run();
    button(&mut h, from, false);
    h.run();
    send(&mut h, Command::Enter);
    assert!(h.state().source.applied.is_empty());
}

#[test]
fn escape_cancels_and_keeps_the_picture_selected() {
    let mut h = cropping(picture(0., 0, false, None), 1.);
    pull(&mut h, [100., 0.], [-100., 0.]);
    send(&mut h, Command::Escape);
    assert_eq!(h.state().widget.tools.tool(), Tool::Select);
    assert_eq!(h.state().source.selection, [1]);
    assert!(h.state().source.applied.is_empty());
    near(item(&h).bounds, PICTURE);
    // Starting again starts over.
    send(&mut h, Command::Crop);
    near(keep(&h), PICTURE);

    // Also in the middle of a drag, whose release then does nothing.
    let from = screen(&h, [100., 0.]);
    h.hover_at(from);
    h.run();
    button(&mut h, from, true);
    h.hover_at(from - vec2(50., 0.));
    h.run();
    send(&mut h, Command::Escape);
    button(&mut h, from - vec2(50., 0.), false);
    h.run();
    assert!(h.state().source.applied.is_empty());
    assert_eq!(h.state().source.selection, [1]);
}

#[test]
fn an_earlier_crop_can_be_widened_again() {
    let mut h = cropping(picture(0., 0, false, Some([0.25, 0., 0.5, 1.])), 1.);
    // 200 shown of 400 whole.
    pull(&mut h, [-100., 0.], [-500., 0.]);
    pull(&mut h, [100., 0.], [500., 0.]);
    near(keep(&h), [-200., -50., 400., 100.]);
    send(&mut h, Command::Enter);
    assert_eq!(crop_of(&h), None);
    near(item(&h).bounds, [-200., -50., 400., 100.]);
}

#[test]
fn a_rotated_picture_is_cropped_along_its_own_edges() {
    let mut h = cropping(picture(90., 0, false, None), 1.);
    // Its right edge is now at the bottom of the screen.
    near(frame(&h)[1], [50., 100.]);
    pull(&mut h, [0., 100.], [0., -20.]);
    send(&mut h, Command::Enter);
    near(crop_of(&h).unwrap(), [0., 0., 0.9, 1.]);
    // The pixels that are left have not moved.
    near(item(&h).outline(), [-50., -100., 100., 180.]);

    let mut h = cropping(picture(30., 0, false, None), 1.);
    let [a, b, c, d] = frame(&h);
    let mid = [(b[0] + c[0]) / 2., (b[1] + c[1]) / 2.];
    // Along the picture's own width, inwards.
    let (sin, cos) = 30f64.to_radians().sin_cos();
    pull(&mut h, mid, [(-40. * cos) as f32, (-40. * sin) as f32]);
    let [na, nb, _, nd] = frame(&h);
    near(na, a);
    near(nd, d);
    near(nb, [b[0] - 40. * cos, b[1] - 40. * sin]);
    send(&mut h, Command::Enter);
    near(crop_of(&h).unwrap(), [0., 0., 0.8, 1.]);
    // Widened again, it is back where it started.
    send(&mut h, Command::Crop);
    let [_, b, c, _] = frame(&h);
    let mid = [(b[0] + c[0]) / 2., (b[1] + c[1]) / 2.];
    pull(&mut h, mid, [(90. * cos) as f32, (90. * sin) as f32]);
    send(&mut h, Command::Enter);
    near(item(&h).bounds, PICTURE);
    assert_eq!(crop_of(&h), None);
}

#[test]
fn mirrored_and_turned_pictures_keep_the_part_that_is_framed() {
    // Turns, mirror, and the part of the file left after taking the right
    // tenth of what is shown away.
    let cases = [
        (0, true, [0.1, 0., 0.9, 1.]),
        (1, false, [0., 0.1, 1., 0.9]),
        (2, false, [0.1, 0., 0.9, 1.]),
        (3, false, [0., 0., 1., 0.9]),
        (1, true, [0., 0., 1., 0.9]),
    ];
    for (turns, mirror, file) in cases {
        let mut h = cropping(picture(0., turns, mirror, None), 1.);
        pull(&mut h, [100., 0.], [-20., 0.]);
        send(&mut h, Command::Enter);
        near(crop_of(&h).unwrap(), file);
        near(item(&h).bounds, [-100., -50., 180., 100.]);
        near(item(&h).full().unwrap(), PICTURE);
    }
}

#[test]
fn the_cursor_shows_what_a_press_would_do() {
    let cursor = |h: &mut Window, at: Pt| {
        let at = screen(h, at);
        h.hover_at(at);
        h.run();
        h.output().platform_output.cursor_icon
    };
    let mut h = cropping(picture(0., 0, false, None), 1.);
    for (at, icon) in [
        ([-100., -50.], CursorIcon::ResizeNwSe),
        ([100., 50.], CursorIcon::ResizeNwSe),
        ([100., -50.], CursorIcon::ResizeNeSw),
        ([-100., 50.], CursorIcon::ResizeNeSw),
        ([-100., 0.], CursorIcon::ResizeHorizontal),
        ([108., 0.], CursorIcon::ResizeHorizontal),
        ([0., -50.], CursorIcon::ResizeVertical),
        ([0., 50.], CursorIcon::ResizeVertical),
        ([0., 0.], CursorIcon::Move),
        ([150., 0.], CursorIcon::Default),
    ] {
        assert_eq!(cursor(&mut h, at), icon, "at {at:?}");
    }
    let mut h = cropping(picture(90., 0, false, None), 1.);
    assert_eq!(cursor(&mut h, [0., 100.]), CursorIcon::ResizeVertical);
    assert_eq!(cursor(&mut h, [50., 0.]), CursorIcon::ResizeHorizontal);
    assert_eq!(cursor(&mut h, [50., 100.]), CursorIcon::ResizeNwSe);
    assert_eq!(cursor(&mut h, [-50., 100.]), CursorIcon::ResizeNeSw);
}

#[test]
fn an_edit_meanwhile_is_kept_and_the_crop_applies_on_top() {
    let mut h = cropping(picture(0., 0, false, None), 1.);
    pull(&mut h, [100., 0.], [-20., 0.]);
    // As an AI would: moved, and turned a quarter.
    let items = Arc::make_mut(&mut h.state_mut().source.items);
    items[0].move_by(300., 0.);
    items[0].quarter_turn();
    let turned = items[0].clone();
    h.run();
    send(&mut h, Command::Enter);
    // The same pixels are cut off, now at the bottom.
    near(crop_of(&h).unwrap(), [0., 0., 0.9, 1.]);
    let [x, y, w, height] = turned.bounds;
    near(item(&h).bounds, [x, y, w, height * 0.9]);
}

#[test]
fn an_edit_meanwhile_stands_when_nothing_was_dragged() {
    let mut h = cropping(picture(0., 0, false, None), 1.);
    let items = Arc::make_mut(&mut h.state_mut().source.items);
    items[0].crop_to(Some([-100., -50., 50., 100.])).unwrap();
    h.run();
    near(keep(&h), [-100., -50., 50., 100.]);
    send(&mut h, Command::Enter);
    assert!(h.state().source.applied.is_empty());
}

#[test]
fn cropping_ends_quietly_when_the_picture_goes() {
    for held in [false, true] {
        for gone in ["deleted", "hidden", "locked"] {
            let mut h = cropping(picture(0., 0, false, None), 1.);
            let from = screen(&h, [100., 0.]);
            h.hover_at(from);
            h.run();
            if held {
                button(&mut h, from, true);
                h.hover_at(from - vec2(50., 0.));
                h.run();
            }
            let items = Arc::make_mut(&mut h.state_mut().source.items);
            match gone {
                "deleted" => items.clear(),
                "hidden" => items[0].hidden = true,
                _ => items[0].locked = true,
            }
            h.run();
            assert_eq!(h.state().widget.tools.tool(), Tool::Select, "{gone}");
            assert!(h.state().widget.marks().is_empty() || gone == "locked");
            button(&mut h, from, false);
            h.run();
            assert!(h.state().source.applied.is_empty());
            assert!(h.state_mut().widget.take_message().is_none());
        }
    }
}

#[test]
fn looking_around_keeps_a_crop_and_other_commands_drop_it() {
    let mut h = cropping(picture(0., 0, false, None), 1.);
    pull(&mut h, [100., 0.], [-20., 0.]);
    for command in [
        Command::ZoomIn,
        Command::ZoomOut,
        Command::Actual,
        Command::Grid,
        Command::Gray,
        Command::StepImage(true),
        Command::Return,
        Command::Save,
    ] {
        send(&mut h, command);
        assert_eq!(h.state().widget.tools.tool(), Tool::Crop, "{command:?}");
    }
    send(&mut h, Command::SelectAll);
    assert_eq!(h.state().widget.tools.tool(), Tool::Select);
    send(&mut h, Command::Crop);
    send(&mut h, Command::Tool(Tool::Pen));
    assert_eq!(h.state().widget.tools.tool(), Tool::Pen);
    assert!(h.state().source.applied.is_empty());
}

#[test]
fn panning_while_cropping_neither_applies_nor_moves_the_frame() {
    let mut h = cropping(picture(0., 0, false, None), 1.);
    let from = screen(&h, [300., 200.]);
    let pressed = |pos: Pos2, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Middle,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.hover_at(from);
    h.event(pressed(from, true));
    h.hover_at(from + vec2(40., 0.));
    h.event(pressed(from + vec2(40., 0.), false));
    h.run();
    assert_eq!(h.state().widget.tools.tool(), Tool::Crop);
    assert_eq!(h.state().source.view.center, [-40., 0.]);
    near(keep(&h), PICTURE);
}

#[test]
fn finishing_applies_a_crop_and_a_drag_still_held() {
    let mut h = cropping(picture(0., 0, false, None), 1.);
    let from = screen(&h, [100., 0.]);
    h.hover_at(from);
    h.run();
    button(&mut h, from, true);
    h.hover_at(from - vec2(20., 0.));
    h.run();
    let state = h.state_mut();
    state.widget.finish(&mut state.source);
    near(item(&h).bounds, [-100., -50., 180., 100.]);
    assert_eq!(h.state().widget.tools.tool(), Tool::Select);
}

#[test]
fn a_crop_needs_one_selected_picture() {
    let locked = {
        let mut item = picture(0., 0, false, None);
        item.locked = true;
        item
    };
    for (items, selection) in [
        (vec![picture(0., 0, false, None)], vec![]),
        (
            vec![picture(0., 0, false, None), image(2, PICTURE)],
            vec![1, 2],
        ),
        (vec![rect(1, PICTURE)], vec![1]),
        (vec![locked], vec![1]),
    ] {
        let mut h = harness(items, selection.clone(), 1.);
        send(&mut h, Command::Crop);
        assert_eq!(h.state().widget.tools.tool(), Tool::Select);
        let message = h.state_mut().widget.take_message();
        assert_eq!(message, Some("Select one image to crop"));
        assert_eq!(h.state().source.selection, selection);
    }
}

#[test]
fn the_picker_asks_for_the_point_and_returns_to_the_drawing_tool() {
    for (before, after) in [
        (Tool::Pen, Tool::Pen),
        (Tool::Arrow, Tool::Arrow),
        (Tool::Rect, Tool::Rect),
        (Tool::Eraser, Tool::Pen),
        (Tool::Select, Tool::Pen),
    ] {
        let mut h = harness(vec![], vec![], 2.);
        send(&mut h, Command::Tool(before));
        send(&mut h, Command::Tool(Tool::Picker));
        let at = screen(&h, [12., -34.]);
        h.hover_at(at);
        h.run();
        assert_eq!(
            h.output().platform_output.cursor_icon,
            CursorIcon::Crosshair
        );
        drag(&mut h, at, vec2(0., 0.));
        let sample = h.state_mut().widget.take_sample().unwrap();
        near(sample, [12., -34.]);
        assert_eq!(h.state_mut().widget.take_sample(), None);
        assert_eq!(h.state().widget.tools.tool(), Tool::Picker, "not yet");
        h.state_mut().widget.picked("#102030".into());
        assert_eq!(h.state().widget.tools.tool(), after, "after {before:?}");
        assert_eq!(h.state().widget.tools.color, "#102030");
    }
}

#[test]
fn panning_with_the_picker_does_not_sample() {
    let mut h = harness(vec![], vec![], 1.);
    send(&mut h, Command::Tool(Tool::Picker));
    let from = screen(&h, [0., 0.]);
    h.hover_at(from);
    h.key_down(Key::Space);
    h.run();
    drag(&mut h, from, vec2(30., 30.));
    assert_eq!(h.state_mut().widget.take_sample(), None);
    assert_eq!(h.state().source.view.center, [-30., -30.]);
}
