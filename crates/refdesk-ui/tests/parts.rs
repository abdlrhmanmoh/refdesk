//! Ticking the boxes of notes and asking for their links, through the widget
//! without a GPU: turned notes, right-to-left ones and any zoom.

mod common;

use common::*;
use egui::{CursorIcon, Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use refdesk_core::{Change, Edit, Item, Pt, Shape};
use refdesk_text::{from_layout, note_layout};
use refdesk_ui::Tool;

const ENGLISH: &str = "- [ ] buy ink\nsee https://example.com/a?b=c now";
const ARABIC: &str = "- [ ] شراء الحبر\nانظر https://example.com/a?b=c الآن";
const ADDRESS: &str = "https://example.com/a?b=c";

/// A note taller than its text, so that measuring it anew would show.
fn list(text: &str, rot: f64) -> Item {
    let mut item = note(1, text, [-200., -80., 400., 173.]);
    item.rot = rot;
    item
}

/// The middle of the box on the first line, where the renderer draws it.
fn tick(item: &Item) -> Pt {
    let l = note_layout(item).unwrap();
    let line = &l.lines[0];
    let x = if line.rtl { l.width - 8. } else { 8. };
    from_layout(item, [f64::from(x), f64::from(line.y + 13.)])
}

/// The middle of the first link.
fn link(item: &Item) -> Pt {
    let l = note_layout(item).unwrap();
    l.lines
        .iter()
        .find_map(|line| {
            let run = line.runs.iter().find(|r| r.link.is_some())?;
            let at = [run.x + run.w / 2., line.y + line.h / 2.];
            Some(from_layout(item, at.map(f64::from)))
        })
        .unwrap()
}

fn words(h: &Harness<State>) -> String {
    match &h.state().source.items[0].shape {
        Shape::Note { text, .. } => text.clone(),
        _ => unreachable!(),
    }
}

/// Keep Ctrl down, or let go of it.
fn ctrl(h: &mut Harness<State>, down: bool) {
    let held = if down {
        Modifiers::COMMAND
    } else {
        Modifiers::NONE
    };
    h.event(Event::ModifiersChanged(held));
    h.run();
}

fn click(h: &mut Harness<State>, at: Pos2) {
    drag(h, at, vec2(0., 0.));
}

/// The same with Ctrl down.
fn ctrl_drag(h: &mut Harness<State>, from: Pos2, by: egui::Vec2) {
    ctrl(h, true);
    h.hover_at(from);
    h.run();
    for (pos, pressed) in [(from, true), (from + by, false)] {
        h.hover_at(pos);
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::COMMAND,
        });
    }
    h.run();
}

/// The one edit there was: which items it moved, and how far.
fn moved(h: &Harness<State>) -> (Vec<u64>, [f64; 2]) {
    let [Edit::Change(changes)] = &h.state().source.applied[..] else {
        panic!("not one change: {:?}", h.state().source.applied);
    };
    let ids = changes.iter().map(|(id, _)| *id).collect();
    let Change::Move(by) = changes[0].1 else {
        panic!("not a move: {changes:?}");
    };
    assert!(changes.iter().all(|(_, c)| *c == changes[0].1));
    (ids, by.map(|d| (d * 100.).round() / 100.))
}

fn cursor(h: &Harness<State>) -> CursorIcon {
    h.output().platform_output.cursor_icon
}

#[test]
fn a_click_ticks_the_box_at_any_turn_zoom_and_direction() {
    for text in [ENGLISH, ARABIC] {
        for rot in [0., 37., 180., 270.] {
            for zoom in [0.4, 1., 3.] {
                let item = list(text, rot);
                let mut h = harness(vec![item.clone()], vec![], zoom);
                // At three times the size the note is larger than the window.
                h.state_mut().source.view.center = tick(&item);
                h.run();
                let at = screen(&h, tick(&item));
                click(&mut h, at);
                let ticked = text.replace("[ ]", "[x]");
                assert_eq!(words(&h), ticked, "turned {rot}, zoom {zoom}");
                assert_eq!(cursor(&h), CursorIcon::PointingHand);
                let source = &h.state().source;
                assert_eq!(source.selection, [0u64; 0]);
                assert_eq!(source.applied.len(), 1, "one undo step");
                assert_eq!(source.items[0].bounds, item.bounds);
                assert_eq!(source.items[0].rot, rot);
                click(&mut h, at);
                assert_eq!(words(&h), text);
            }
        }
    }
}

#[test]
fn the_words_beside_the_box_are_not_the_box() {
    for text in [ENGLISH, ARABIC] {
        let item = list(text, 0.);
        let l = note_layout(&item).unwrap();
        let line = &l.lines[0];
        // Just inside the first letter.
        let x = if line.rtl {
            line.x + line.w - 1.
        } else {
            line.x + 1.
        };
        let at = from_layout(&item, [f64::from(x), f64::from(line.y + 13.)]);
        let mut h = harness(vec![item], vec![], 1.);
        let at = screen(&h, at);
        h.hover_at(at);
        h.run();
        assert_eq!(cursor(&h), CursorIcon::Default);
        click(&mut h, at);
        assert_eq!(h.state().source.selection, [1]);
        assert_eq!(words(&h), text);
    }
}

#[test]
fn a_drag_from_a_box_moves_the_note_and_ticks_nothing() {
    let item = list(ENGLISH, 0.);
    let mut mate = rect(2, [300., 200., 20., 20.]);
    let mut grouped = item.clone();
    (mate.group, grouped.group) = (Some(1), Some(1));
    let mut h = harness(vec![grouped, mate], vec![], 1.);
    let at = screen(&h, tick(&item));
    // Without snapping, to know where it lands.
    ctrl_drag(&mut h, at, vec2(40., 30.));
    assert_eq!(moved(&h), (vec![1, 2], [40., 30.]), "with its group");
    assert_eq!(h.state().source.selection, [1]);
    assert_eq!(words(&h), ENGLISH);

    // All that is selected, if the note is part of that.
    let other = rect(2, [300., 200., 20., 20.]);
    let mut h = harness(vec![item.clone(), other], vec![1, 2], 1.);
    ctrl_drag(&mut h, at, vec2(40., 30.));
    assert_eq!(moved(&h), (vec![1, 2], [40., 30.]));

    // There and back again is not a click either.
    let mut h = harness(vec![item], vec![], 1.);
    h.hover_at(at);
    h.run();
    button(&mut h, at, true);
    h.hover_at(at + vec2(40., 30.));
    h.run();
    h.hover_at(at);
    h.run();
    button(&mut h, at, false);
    h.run();
    assert!(h.state().source.applied.is_empty());
}

#[test]
fn a_click_on_the_box_keeps_the_selection_and_shift_changes_it() {
    let item = list(ENGLISH, 0.);
    let other = rect(2, [300., 200., 20., 20.]);
    let mut h = harness(vec![item.clone(), other], vec![1, 2], 1.);
    let at = screen(&h, tick(&item));
    click(&mut h, at);
    assert_eq!(h.state().source.selection, [1, 2]);
    assert_eq!(h.state().source.applied.len(), 1);
    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    h.run();
    assert_ne!(cursor(&h), CursorIcon::PointingHand);
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::SHIFT,
        });
    }
    h.run();
    assert_eq!(h.state().source.selection, [2]);
    assert_eq!(h.state().source.applied.len(), 1);
}

#[test]
fn the_box_of_a_locked_note_does_nothing() {
    let mut item = list(ENGLISH, 0.);
    item.locked = true;
    let mut h = harness(vec![item.clone()], vec![], 1.);
    let at = screen(&h, tick(&item));
    click(&mut h, at);
    click(&mut h, at);
    assert_eq!(cursor(&h), CursorIcon::Default);
    assert!(h.state().source.applied.is_empty());
    assert_eq!(h.state().source.selection, [0u64; 0]);
    assert!(!h.state().widget.editing());
}

#[test]
fn only_the_select_tool_and_the_topmost_item_count() {
    let item = list(ENGLISH, 0.);
    let mut h = harness(vec![item.clone()], vec![], 1.);
    let at = screen(&h, tick(&item));
    h.state_mut().widget.tools.set_tool(Tool::Hand);
    click(&mut h, at);
    assert_eq!(words(&h), ENGLISH);

    let cover = image(2, [-300., -200., 600., 400.]);
    let mut h = harness(vec![item, cover], vec![], 1.);
    click(&mut h, at);
    assert_eq!(words(&h), ENGLISH);
    assert_eq!(h.state().source.selection, [2]);
}

#[test]
fn a_note_changed_during_the_click_is_left_alone() {
    let item = list(ENGLISH, 0.);
    let mut h = harness(vec![item.clone()], vec![], 1.);
    let at = screen(&h, tick(&item));
    h.hover_at(at);
    h.run();
    button(&mut h, at, true);
    h.run();
    let theirs = list("no more boxes [ ] here", 0.);
    h.state_mut().source.items = vec![theirs.clone()].into();
    button(&mut h, at, false);
    h.run();
    assert_eq!(*h.state().source.items, [theirs]);
    assert!(h.state().source.applied.is_empty());
}

#[test]
fn a_link_is_asked_for_with_ctrl_only() {
    for text in [ENGLISH, ARABIC] {
        for (rot, zoom) in [(0., 1.), (37., 0.5), (180., 2.)] {
            let item = list(text, rot);
            let mut h = harness(vec![item.clone()], vec![], zoom);
            let at = screen(&h, link(&item));
            h.hover_at(at);
            h.run();
            assert_eq!(cursor(&h), CursorIcon::Default);
            assert_eq!(h.state().widget.link().map(|l| &**l), Some(ADDRESS));
            ctrl(&mut h, true);
            assert_eq!(cursor(&h), CursorIcon::PointingHand);
            assert_eq!(h.state().widget.link(), None);
            ctrl_drag(&mut h, at, vec2(0., 0.));
            let State { widget, source, .. } = h.state_mut();
            assert_eq!(widget.take_link().as_deref(), Some(ADDRESS));
            assert_eq!(widget.take_link(), None);
            assert_eq!(source.selection, [0u64; 0]);

            ctrl(&mut h, false);
            click(&mut h, at);
            let State { widget, source, .. } = h.state_mut();
            assert_eq!(widget.take_link(), None);
            assert_eq!(source.selection, [1], "a plain click selects");
            assert!(source.applied.is_empty());
        }
    }
}

#[test]
fn a_ctrl_drag_from_a_link_moves_the_note_without_snapping() {
    let item = list(ENGLISH, 0.);
    // Something to snap to, two pixels from where the note lands.
    let near = rect(2, [-158., 200., 50., 50.]);
    let board = vec![item.clone(), near];
    let mut h = harness(board.clone(), vec![], 1.);
    let at = screen(&h, link(&item));
    drag(&mut h, at, vec2(40., 30.));
    assert_eq!(moved(&h), (vec![1], [42., 30.]), "a plain drag snaps");

    let mut h = harness(board, vec![], 1.);
    ctrl_drag(&mut h, at, vec2(40., 30.));
    assert_eq!(moved(&h), (vec![1], [40., 30.]));
    assert_eq!(h.state_mut().widget.take_link(), None);
    assert_eq!(h.state().source.selection, [1]);
}

/// The first key after typing is the board's, also when nothing else happened
/// since: egui only forgets the field a frame later.
#[test]
fn keys_are_the_boards_again_as_soon_as_a_note_is_done() {
    let mut h = harness(vec![], vec![], 1.);
    h.state_mut().widget.tools.set_tool(Tool::Note);
    click(&mut h, Pos2::new(300., 300.));
    h.event(Event::Text("words".into()));
    h.run();
    assert!(h.state().widget.editing());
    assert!(!h.state().widget.has_keys(&h.ctx));
    h.event(Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    });
    h.step();
    assert!(!h.state().widget.editing());
    assert!(h.state().widget.has_keys(&h.ctx));
}
