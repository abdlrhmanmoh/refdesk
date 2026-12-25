//! The window as a whole: gestures, keys, messages and undo.

use super::*;
use egui::accesskit::Role;
use egui::{Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use refdesk_core::Shape;
use refdesk_ui::Mark;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

struct State {
    board: Board,
    widget: BoardWidget,
    rect: egui::Rect,
    _dir: tempfile::TempDir,
}

fn note(id: u64, bounds: [f64; 4]) -> Item {
    let shape = Shape::Note {
        text: "a".into(),
        min_height: None,
    };
    Item::new(id, shape, bounds, "#ffe4a1", 16.)
}
/// Two notes overlapping at the right of the first, and a level line.
pub(super) fn board() -> (Board, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut board = Board::open(dir.path().to_owned()).unwrap();
    let line = Shape::Stroke {
        points: vec![[-200., 200.], [200., 200.]],
        pressure: vec![],
    };
    board
        .change(|items| {
            items.push(note(1, [-300., -100., 200., 100.]));
            items.push(note(2, [-140., -100., 200., 100.]));
            items.push(Item::path(3, line, "#ffffff", 4.));
            Ok(())
        })
        .unwrap();
    board.doc.view = View {
        center: [0., 0.],
        zoom: 0.5,
    };
    (board, dir)
}

/// The window's board area on the engine board, without the panels.
fn harness() -> Harness<'static, State> {
    let (board, dir) = board();
    let assets: Arc<dyn Assets> = Arc::new(board.storage.clone());
    let state = State {
        board,
        widget: BoardWidget::new(),
        rect: egui::Rect::NOTHING,
        _dir: dir,
    };
    let mut h = Harness::builder()
        .with_size(vec2(800., 600.))
        .build_ui_state(
            move |ui, state: &mut State| {
                state.rect = ui.available_rect_before_wrap();
                let mut error = None;
                let mut source = EngineSource {
                    board: &mut state.board,
                    error: &mut error,
                };
                state.widget.show(ui, &mut source, None, assets.clone());
                assert_eq!(error, None);
            },
            state,
        );
    h.run();
    h
}

fn screen(h: &Harness<State>, x: f64, y: f64) -> Pos2 {
    let view = h.state().board.doc.view;
    let c = h.state().rect.center();
    pos2(
        c.x + ((x - view.center[0]) * view.zoom) as f32,
        c.y + ((y - view.center[1]) * view.zoom) as f32,
    )
}
fn button(h: &mut Harness<State>, at: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event_modifiers(
        egui::Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        },
        modifiers,
    );
}
fn click_with(h: &mut Harness<State>, x: f64, y: f64, modifiers: Modifiers) {
    let at = screen(h, x, y);
    h.hover_at(at);
    h.run();
    button(h, at, true, modifiers);
    button(h, at, false, modifiers);
    h.run();
}
fn click(h: &mut Harness<State>, x: f64, y: f64) {
    click_with(h, x, y, Modifiers::NONE);
}
fn shift_click(h: &mut Harness<State>, x: f64, y: f64) {
    click_with(h, x, y, Modifiers::SHIFT);
}
/// Held too long for egui to call it a click.
fn slow_click(h: &mut Harness<State>, x: f64, y: f64) {
    let at = screen(h, x, y);
    h.hover_at(at);
    h.run();
    button(h, at, true, Modifiers::NONE);
    h.run_steps(8);
    button(h, at, false, Modifiers::NONE);
    h.run();
}
/// Drag by screen pixels.
fn drag(h: &mut Harness<State>, x: f64, y: f64, by: egui::Vec2) {
    let from = screen(h, x, y);
    h.hover_at(from);
    h.run();
    button(h, from, true, Modifiers::NONE);
    h.hover_at(from + by * 0.5);
    h.hover_at(from + by);
    button(h, from + by, false, Modifiers::NONE);
    h.run();
}
fn selection(h: &Harness<State>) -> Vec<u64> {
    let mut ids = h.state().board.selection.clone();
    ids.sort_unstable();
    ids
}
/// Wait for work on another thread, drawing as it lands.
fn until(h: &mut Harness<BoardApp>, done: impl Fn(&BoardApp) -> bool) {
    for _ in 0..400 {
        if done(h.state()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step();
    }
    panic!("timed out");
}
fn right_button(h: &mut Harness<BoardApp>, at: Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton {
        pos: at,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    });
}
/// Two clicks in quick succession.
fn double_click(h: &mut Harness<BoardApp>, at: Pos2) {
    for _ in 0..2 {
        h.hover_at(at);
        h.run();
        mouse(h, at, true);
        mouse(h, at, false);
        h.run();
    }
}
fn corner(h: &Harness<State>, id: u64) -> [f64; 2] {
    let [x, y, ..] = h.state().board.get(id).unwrap().bounds;
    [x, y]
}
fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01
}

#[test]
fn click_shift_click_and_empty_click_choose_items() {
    let mut h = harness();
    let revision = h.state().board.doc.revision;
    click(&mut h, -250., -50.);
    assert_eq!(selection(&h), [1]);
    // Where the notes overlap, the one on top.
    click(&mut h, -120., -50.);
    assert_eq!(selection(&h), [2]);
    shift_click(&mut h, -250., -50.);
    assert_eq!(selection(&h), [1, 2]);
    // A level line has no height, but can be clicked on.
    shift_click(&mut h, 0., 204.);
    assert_eq!(selection(&h), [1, 2, 3]);
    shift_click(&mut h, -250., -50.);
    assert_eq!(selection(&h), [2, 3]);
    shift_click(&mut h, 300., -200.);
    assert_eq!(selection(&h), [2, 3], "a shifted miss keeps the selection");
    click(&mut h, 300., -200.);
    assert_eq!(selection(&h), [0u64; 0]);
    slow_click(&mut h, -250., -50.);
    assert_eq!(selection(&h), [1]);
    slow_click(&mut h, 300., -200.);
    assert_eq!(selection(&h), [0u64; 0]);
    assert_eq!(h.state().board.doc.revision, revision, "not an edit");
}

#[test]
fn dragging_a_selected_item_moves_the_whole_selection() {
    let mut h = harness();
    click(&mut h, -250., -50.);
    shift_click(&mut h, 0., 200.);
    let revision = h.state().board.doc.revision;
    drag(&mut h, -250., -50., vec2(60., 40.));
    // At half zoom, twice as far on the board.
    assert!(near(corner(&h, 1), [-180., -20.]), "{:?}", corner(&h, 1));
    assert!(near(corner(&h, 2), [-140., -100.]));
    let Shape::Stroke { points, .. } = &h.state().board.get(3).unwrap().shape else {
        unreachable!()
    };
    assert!(near(points[0], [-80., 280.]), "{points:?}");
    assert_eq!(selection(&h), [1, 3]);
    assert_eq!(h.state().board.doc.revision, revision + 1);
    h.state_mut().board.history(false).unwrap();
    assert!(near(corner(&h, 1), [-300., -100.]));
    assert!(near(corner(&h, 3), [-200., 200.]));

    // An item outside the selection is taken alone.
    drag(&mut h, 40., -50., vec2(30., 0.));
    assert_eq!(selection(&h), [2]);
    assert!(near(corner(&h, 2), [-80., -100.]), "{:?}", corner(&h, 2));
    assert!(near(corner(&h, 1), [-300., -100.]));

    // A click without a drag narrows a larger selection to the one item.
    shift_click(&mut h, -250., -50.);
    click(&mut h, -250., -50.);
    assert_eq!(selection(&h), [1]);
}

/// Frames `run` may take. Saves and other threads wake the window when they
/// finish, which on a busy computer can be during any of them.
pub(super) const SETTLES: u64 = 60;
/// The whole window, with its server on a socket of its own.
pub(super) fn app(board: Board, socket: &Path) -> Harness<'static, BoardApp> {
    let mut h = Harness::builder()
        .with_max_steps(SETTLES)
        .build_eframe(|_| BoardApp::with_socket(board, socket));
    h.run();
    h
}
/// The same, with short frames, for double clicks and easing.
fn app_fast(board: Board, socket: &Path) -> Harness<'static, BoardApp> {
    let mut h = Harness::builder()
        .with_step_dt(1. / 60.)
        .with_max_steps(SETTLES)
        .build_eframe(|_| BoardApp::with_socket(board, socket));
    h.run();
    h
}

#[test]
fn an_edit_over_the_live_socket_asks_for_a_repaint() {
    let (board, dir) = board();
    let socket = dir.path().join("live.sock");
    let mut h = app(board, &socket);
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    h.ctx.set_request_repaint_callback(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let mut repaints = |tool: &str, args| {
        // Let a save in progress land, with its wake-up, before drawing.
        let (tx, rx) = std::sync::mpsc::channel();
        lock(&h.state().board).after_save(move |_| tx.send(()).unwrap());
        rx.recv().unwrap();
        // Draw what is pending: egui reports only the first of several requests.
        h.run();
        asked.store(0, Ordering::SeqCst);
        refdesk_mcp::call(&socket, tool, args).unwrap();
        // The wake-up follows the edit on the server's thread, maybe after
        // the answer has already been read.
        std::thread::sleep(std::time::Duration::from_millis(100));
        asked.load(Ordering::SeqCst) > 0
    };
    assert!(repaints("board_read", json!({})), "who is there");
    assert!(!repaints("board_read", json!({})));
    let op = json!({"op": "note", "x": 0, "y": 0, "text": "hi"});
    assert!(repaints("board_edit", json!({"ops": [op]})), "board");
    assert!(repaints("board_focus", json!({"id": 1})), "camera");
    assert!(!repaints("board_focus", json!({"id": 1})), "no change");
    let region = json!({"region": [0, 0, 50, 50]});
    assert!(repaints("board_focus", region), "camera");
    assert!(repaints("board_say", json!({"text": "done"})), "message");
    assert!(repaints("board_history", json!({"direction": "undo"})));
}

#[test]
fn choosing_the_open_board_again_keeps_it_and_its_undo() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    h.state_mut().open(dir.path().to_owned());
    while h.state().opening.is_some() {
        h.step();
    }
    assert_eq!(h.state().error, None);
    assert!(h.state().notices.is_empty() && h.state().leaving.is_none());
    assert!(lock(&h.state().board).can_undo());
}

/// Open the box for a message to an AI, one of which has been there.
pub(super) fn write_to_ai(h: &mut Harness<BoardApp>) {
    let agent = refdesk_mcp::Agent {
        id: "cli".into(),
        name: "Terminal".into(),
        folder: None,
    };
    drop(h.state().company.enter(&agent, false));
    h.key_press(egui::Key::Slash);
    h.run();
    assert!(h.ctx.memory(|m| m.has_focus(assistants::field())));
}

#[test]
fn typing_a_message_does_nothing_to_the_board() {
    let (mut board, dir) = board();
    board.selection = vec![1];
    let view = board.doc.view;
    let revision = board.doc.revision;
    let mut h = app(board, &dir.path().join("live.sock"));
    write_to_ai(&mut h);
    h.get_by_role(Role::MultilineTextInput).type_text("fit");
    h.run();
    assert_eq!(h.state().ask.text, "fit");
    for key in [
        egui::Key::Delete,
        egui::Key::Backspace,
        egui::Key::F,
        egui::Key::T,
        egui::Key::M,
        egui::Key::OpenBracket,
        egui::Key::CloseBracket,
    ] {
        h.key_press(key);
        h.run();
    }
    for key in [
        egui::Key::Z,
        egui::Key::Y,
        egui::Key::S,
        egui::Key::D,
        egui::Key::P,
    ] {
        h.key_press_modifiers(Modifiers::COMMAND, key);
        h.run();
    }
    // A copy is the text field's too, not the board's.
    h.event(egui::Event::Copy);
    h.run();
    assert!(!h.state().clipboard.busy());
    {
        let board = lock(&h.state().board);
        assert_eq!(board.doc.items.len(), 3);
        assert_eq!(board.doc.revision, revision);
        assert_eq!(board.doc.view.zoom, view.zoom);
    }
    // With the box closed, the keys act on the board again.
    h.key_press(egui::Key::Escape);
    h.run();
    h.key_press(egui::Key::Delete);
    h.run();
    assert_eq!(lock(&h.state().board).doc.items.len(), 2);

    // So does a click on the board, without Enter or Escape.
    write_to_ai(&mut h);
    // The second note, left of and above the board's middle at half zoom.
    let at = pos2(380., 275.);
    h.hover_at(at);
    h.run();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run();
    assert!(!h.ctx.memory(|m| m.has_focus(assistants::field())));
    assert_eq!(lock(&h.state().board).selection.len(), 1, "an item is hit");
    h.key_press(egui::Key::Delete);
    h.run();
    assert_eq!(lock(&h.state().board).doc.items.len(), 1);
}

#[test]
fn enter_and_the_button_send_the_message() {
    let (board, dir) = board();
    let socket = dir.path().join("live.sock");
    let mut h = app(board, &socket);
    // Waits on a thread of its own, or returns at once with what was kept.
    let watch = || {
        let reply = refdesk_mcp::call(&socket, "board_watch", json!({"seconds": 1})).unwrap();
        serde_json::from_str::<serde_json::Value>(&reply.text[0]).unwrap()
    };
    write_to_ai(&mut h);
    h.get_by_role(Role::MultilineTextInput)
        .type_text("warmer, please");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().ask.text, "");
    assert!(h.query_by_label_contains("Your message waits").is_some());
    assert_eq!(watch()["message"], "warmer, please");
    h.run();
    assert!(h.query_by_label_contains("Your message waits").is_none());
    assert_eq!(watch(), json!({"asked": false}));

    write_to_ai(&mut h);
    h.get_by_label("Look at what I did").click();
    h.run();
    let got = watch();
    assert_eq!((&got["asked"], &got["message"]), (&json!(true), &json!("")));
}

#[test]
fn delete_leaves_hidden_items_alone() {
    let (mut board, dir) = board();
    board
        .change(|items| {
            items[1].hidden = true;
            Ok(())
        })
        .unwrap();
    board.selection = vec![1, 2];
    let socket = dir.path().join("live.sock");
    let mut h = app(board, &socket);
    h.key_press(egui::Key::Delete);
    h.run();
    let board = lock(&h.state().board);
    let left: Vec<u64> = board.doc.items.iter().map(|i| i.id).collect();
    assert_eq!(left, [2, 3]);
}

fn press_and_move(h: &mut Harness<State>, from: [f64; 2], by: egui::Vec2) -> Pos2 {
    let at = screen(h, from[0], from[1]);
    h.hover_at(at);
    h.run();
    button(h, at, true, Modifiers::NONE);
    h.hover_at(at + by);
    h.run();
    at + by
}
fn release(h: &mut Harness<State>, at: Pos2, modifiers: Modifiers) {
    button(h, at, false, modifiers);
    h.run();
}

#[test]
fn undo_ai_takes_back_the_ai_s_change_and_ctrl_z_only_the_person_s() {
    let (board, dir) = board();
    let socket = dir.path().join("live.sock");
    let mut h = app(board, &socket);
    let count = |h: &Harness<BoardApp>| lock(&h.state().board).doc.items.len();
    let op = json!({"op": "note", "x": 0, "y": 400, "text": "from an AI"});
    refdesk_mcp::call(&socket, "board_edit", json!({"ops": [op]})).unwrap();
    h.run();
    assert_eq!(count(&h), 4);
    h.get_by_label("Undo AI").click();
    h.run();
    assert_eq!(count(&h), 3);
    // Taking it back was the person's doing, so their undo brings it back.
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Z);
    h.run();
    assert_eq!(count(&h), 4);
    // The next one is the person's own first change, not the AI's note.
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Z);
    h.run();
    assert_eq!(count(&h), 1);
}

#[test]
fn a_box_on_empty_board_selects_and_shift_adds() {
    let mut h = harness();
    let view = h.state().board.doc.view;
    let revision = h.state().board.doc.revision;
    let end = press_and_move(&mut h, [-350., -200.], vec2(60., 75.));
    assert_eq!(selection(&h), [1]);
    assert!(matches!(h.state().widget.marks(), [Mark::Marquee(_)]));
    release(&mut h, end, Modifiers::NONE);
    assert!(
        !h.state()
            .widget
            .marks()
            .iter()
            .any(|m| matches!(m, Mark::Marquee(_)))
    );

    let from = screen(&h, 100., -200.);
    let to = screen(&h, 0., -50.);
    h.hover_at(from);
    button(&mut h, from, true, Modifiers::SHIFT);
    h.hover_at(to);
    release(&mut h, to, Modifiers::SHIFT);
    assert_eq!(selection(&h), [1, 2]);
    assert_eq!(h.state().board.doc.view.center, view.center, "no pan");
    assert_eq!(h.state().board.doc.revision, revision);
}

#[test]
fn moving_snaps_until_ctrl_is_held_even_at_rest() {
    let mut h = harness();
    let revision = h.state().board.doc.revision;
    // Four units short of the other note's bottom edge: two screen pixels.
    let end = press_and_move(&mut h, [-250., -50.], vec2(0., 48.));
    assert!(!h.state().widget.marks().is_empty());
    assert_eq!(h.state().board.doc.revision, revision, "only a preview");
    assert!(near(corner(&h, 1), [-300., -100.]));
    h.event(egui::Event::ModifiersChanged(Modifiers::COMMAND));
    h.run();
    assert!(h.state().widget.marks().is_empty());
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run();
    assert!(!h.state().widget.marks().is_empty());
    release(&mut h, end, Modifiers::NONE);
    assert!(near(corner(&h, 1), [-300., 0.]), "{:?}", corner(&h, 1));
    assert_eq!(h.state().board.doc.revision, revision + 1);

    h.state_mut().board.history(false).unwrap();
    let end = press_and_move(&mut h, [-250., -50.], vec2(0., 48.));
    release(&mut h, end, Modifiers::COMMAND);
    assert!(near(corner(&h, 1), [-300., -4.]), "{:?}", corner(&h, 1));
}

#[test]
fn shift_keeps_a_move_level_or_upright_even_at_rest() {
    let mut h = harness();
    let revision = h.state().board.doc.revision;
    let moved = |h: &mut Harness<State>| {
        let State { board, widget, .. } = h.state_mut();
        let mut error = None;
        let source = EngineSource {
            board,
            error: &mut error,
        };
        let shown = widget.tools.preview(&source, widget.area(), false, None);
        let [x, y, ..] = shown.moved[&1].bounds;
        [x, y]
    };
    // More down than across.
    let end = press_and_move(&mut h, [-250., -50.], vec2(20., 48.));
    assert!(near(moved(&mut h), [-260., 0.]), "{:?}", moved(&mut h));
    h.event(egui::Event::ModifiersChanged(Modifiers::SHIFT));
    h.run();
    // It still snaps the way it goes, and shows only that line.
    assert!(near(moved(&mut h), [-300., 0.]), "{:?}", moved(&mut h));
    let guides = h.state().widget.marks();
    assert!(
        matches!(guides, [Mark::Guide([a, b])] if a[1] == b[1]),
        "{guides:?}"
    );
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run();
    assert!(near(moved(&mut h), [-260., 0.]));
    release(&mut h, end, Modifiers::SHIFT);
    assert!(near(corner(&h, 1), [-300., 0.]), "{:?}", corner(&h, 1));
    assert_eq!(h.state().board.doc.revision, revision + 1);
    h.state_mut().board.history(false).unwrap();

    // Its middle is now four units from the line's left end: near enough to snap
    // there, but that would be sideways.
    h.state_mut()
        .board
        .change(|items| {
            items[0].move_by(-4., 0.);
            Ok(())
        })
        .unwrap();
    let end = press_and_move(&mut h, [-250., -50.], vec2(5., 48.));
    release(&mut h, end, Modifiers::SHIFT);
    assert!(near(corner(&h, 1), [-304., 0.]), "{:?}", corner(&h, 1));

    // Across, and with Ctrl exactly as far as the pointer went.
    let end = press_and_move(&mut h, [-250., 50.], vec2(-61., 9.));
    release(&mut h, end, Modifiers::SHIFT | Modifiers::COMMAND);
    assert!(near(corner(&h, 1), [-426., 0.]), "{:?}", corner(&h, 1));
}

#[test]
fn an_edit_during_a_drag_survives_and_the_drag_applies_on_top() {
    let mut h = harness();
    let end = press_and_move(&mut h, [-250., -50.], vec2(-60., -100.));
    h.state_mut()
        .board
        .change(|items| {
            items[0].move_by(0., -500.);
            items.push(note(9, [300., 300., 100., 100.]));
            Ok(())
        })
        .unwrap();
    h.run();
    let revision = h.state().board.doc.revision;
    release(&mut h, end, Modifiers::NONE);
    assert!(near(corner(&h, 1), [-420., -800.]), "{:?}", corner(&h, 1));
    assert!(h.state().board.get(9).is_some());
    assert_eq!(h.state().board.doc.revision, revision + 1);
    h.state_mut().board.history(false).unwrap();
    assert!(near(corner(&h, 1), [-300., -600.]));
    assert!(h.state().board.get(9).is_some());
}

#[test]
fn an_item_deleted_during_a_drag_stays_deleted() {
    let mut h = harness();
    let end = press_and_move(&mut h, [-250., -50.], vec2(-60., -100.));
    h.state_mut()
        .board
        .change(|items| {
            items.remove(0);
            Ok(())
        })
        .unwrap();
    let revision = h.state().board.doc.revision;
    release(&mut h, end, Modifiers::NONE);
    assert!(h.state().board.get(1).is_none());
    assert_eq!(h.state().board.doc.revision, revision);
}

/// Where a board point is in the whole window.
fn placed(h: &Harness<BoardApp>, x: f64, y: f64) -> Pos2 {
    h.state().widget.rect().center() + vec2(x as f32, y as f32) * 0.5
}
fn mouse(h: &Harness<BoardApp>, pos: Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
}

#[test]
fn escape_cancels_and_other_keys_wait_for_the_drag() {
    let (board, dir) = board();
    let revision = board.doc.revision;
    let mut h = app(board, &dir.path().join("live.sock"));
    let from = placed(&h, -250., -50.);
    h.hover_at(from);
    mouse(&h, from, true);
    h.hover_at(from + vec2(50., 50.));
    h.run();
    for key in [egui::Key::Delete, egui::Key::H] {
        h.key_press(key);
        h.run();
    }
    assert_eq!(h.state().widget.tools.tool(), Tool::Select);
    h.key_press(egui::Key::Escape);
    h.run();
    mouse(&h, from + vec2(50., 50.), false);
    h.run();
    let board = lock(&h.state().board);
    assert_eq!(board.doc.items.len(), 3);
    assert_eq!(board.doc.revision, revision);
    assert!(board.selection.is_empty());
}

#[test]
fn space_and_the_hand_pan_and_ctrl_a_selects_all() {
    let (board, dir) = board();
    let revision = board.doc.revision;
    let mut h = app(board, &dir.path().join("live.sock"));
    let drag = |h: &mut Harness<BoardApp>| {
        // On a note, which must not move.
        let from = placed(h, -250., -50.);
        h.hover_at(from);
        h.run();
        mouse(h, from, true);
        h.hover_at(from + vec2(40., 0.));
        mouse(h, from + vec2(40., 0.), false);
        h.run();
    };
    let center = |h: &Harness<BoardApp>| lock(&h.state().board).doc.view.center[0];

    h.key_down(egui::Key::Space);
    h.run();
    drag(&mut h);
    h.key_up(egui::Key::Space);
    h.run();
    assert_eq!(center(&h), -80.);

    h.key_press(egui::Key::H);
    h.run();
    assert_eq!(h.state().widget.tools.tool(), Tool::Hand);
    drag(&mut h);
    assert_eq!(center(&h), -160.);
    h.get_by_label("Select").click();
    h.run();
    assert_eq!(h.state().widget.tools.tool(), Tool::Select);
    h.get_by_label("Hand").click();
    h.run();
    h.key_press(egui::Key::V);
    h.run();
    assert_eq!(h.state().widget.tools.tool(), Tool::Select);

    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run();
    let board = lock(&h.state().board);
    assert_eq!(board.selection, [1, 2, 3]);
    assert_eq!(board.doc.revision, revision);
}

#[test]
fn leaving_in_the_middle_of_a_drag_keeps_what_is_seen() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    let from = placed(&h, -250., -50.);
    h.hover_at(from);
    mouse(&h, from, true);
    h.hover_at(from + vec2(-50., -100.));
    h.run();
    h.state_mut().start_leaving(Leaving::Close);
    assert!(!h.state().widget.busy());
    let board = lock(&h.state().board);
    assert_eq!(board.get(1).unwrap().bounds[0], -400.);
}

#[test]
fn selection_commands_are_each_one_undo_step() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    lock(&h.state().board).selection = vec![1, 2];
    let id_order = |h: &Harness<BoardApp>| -> Vec<u64> {
        lock(&h.state().board)
            .doc
            .items
            .iter()
            .map(|i| i.id)
            .collect()
    };
    let start = lock(&h.state().board).doc.revision;

    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::D);
    h.run();
    assert_eq!(lock(&h.state().board).doc.items.len(), 5);
    assert_eq!(lock(&h.state().board).doc.revision, start + 1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Z);
    h.run();
    assert_eq!(lock(&h.state().board).doc.items.len(), 3);
    // Undo takes back the copies too, which leaves nothing selected.
    lock(&h.state().board).selection = vec![1, 2];

    h.key_press(egui::Key::CloseBracket);
    h.run();
    assert_eq!(id_order(&h), [3, 1, 2], "to the front, keeping order");
    h.key_press(egui::Key::OpenBracket);
    h.run();
    assert_eq!(id_order(&h), [1, 2, 3], "to the back, keeping order");
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Z);
    h.run();
    assert_eq!(id_order(&h), [3, 1, 2]);

    let before = lock(&h.state().board).doc.revision;
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::P);
    h.run();
    assert_eq!(lock(&h.state().board).doc.revision, before + 1, "tidy");
}

#[test]
fn rotate_and_mirror_only_images() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    lock(&h.state().board).selection = vec![1];
    let revision = lock(&h.state().board).doc.revision;
    h.key_press(egui::Key::T);
    h.run();
    assert!(h.query_by_label("Select an image first").is_some());
    assert_eq!(lock(&h.state().board).doc.revision, revision, "no step");

    let picture = Shape::Image(refdesk_core::Picture {
        asset: "a.png".into(),
        ..Default::default()
    });
    lock(&h.state().board)
        .change(|items| {
            items.push(Item::new(9, picture, [0., 0., 10., 10.], "#ffffff", 1.));
            Ok(())
        })
        .unwrap();
    lock(&h.state().board).selection = vec![9];
    let revision = lock(&h.state().board).doc.revision;
    h.key_press(egui::Key::T);
    h.run();
    h.key_press(egui::Key::M);
    h.run();
    let board = lock(&h.state().board);
    assert_eq!(board.doc.revision, revision + 2);
    let Shape::Image(p) = &board.get(9).unwrap().shape else {
        unreachable!()
    };
    assert_eq!((p.turns, p.mirror), (1, true));
}

#[test]
fn copied_items_paste_back_as_new_items() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    lock(&h.state().board).selection = vec![1, 2];
    let revision = lock(&h.state().board).doc.revision;
    h.event(egui::Event::Copy);
    h.step();
    until(&mut h, |app| !app.clipboard.putting());
    // What both notes say.
    h.event(egui::Event::Paste("a\n\na".into()));
    h.run();
    let board = lock(&h.state().board);
    assert_eq!(board.doc.items.len(), 5);
    assert_eq!(board.doc.revision, revision + 1);
    assert_eq!(board.selection.len(), 2);
    assert!(board.selection.iter().all(|id| *id > 3));
}

#[test]
fn a_pasted_picture_lands_centred_and_selected() {
    let (board, dir) = board();
    let view = board.doc.view;
    let mut h = app(board, &dir.path().join("live.sock"));
    let revision = lock(&h.state().board).doc.revision;
    let picture = egui::ColorImage::filled([4, 2], egui::Color32::from_rgb(200, 30, 40));
    h.event(egui::Event::PasteImage(Arc::new(picture)));
    h.step();
    until(&mut h, |app| !app.clipboard.busy());
    let board = lock(&h.state().board);
    assert_eq!(h.state().error, None);
    assert_eq!(board.doc.items.len(), 4);
    assert_eq!(board.doc.revision, revision + 1);
    let item = board.doc.items.last().unwrap();
    assert!(matches!(item.shape, Shape::Image(_)));
    assert!((item.bounds[2] - 360. / view.zoom).abs() < 0.01, "{item:?}");
    assert!((item.center()[0] - view.center[0]).abs() < 0.01);
    assert_eq!(board.selection, vec![item.id]);
    assert_eq!(h.state().widget.tools.tool(), Tool::Select);
}

/// A browser copies a picture with its address, a file manager files with
/// their paths, and egui reports only the text.
#[test]
fn a_picture_or_files_behind_pasted_text_are_found() {
    use clipboard::Found;
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    let count = |h: &Harness<BoardApp>| lock(&h.state().board).doc.items.len();
    let paste = |h: &mut Harness<BoardApp>, text: &str, look: clipboard::Look| {
        h.state_mut().look_in_clipboard = look;
        h.event(egui::Event::Paste(text.into()));
        h.step();
        until(h, |app| !app.clipboard.busy() && app.adding.is_none());
        h.run_steps(1);
    };
    paste(
        &mut h,
        "https://example.com/a.png",
        Arc::new(|| Found::Picture(egui::ColorImage::filled([4, 2], egui::Color32::LIGHT_RED))),
    );
    assert_eq!(count(&h), 4);

    let file = dir.path().join("copied.png");
    image::RgbaImage::new(8, 6).save(&file).unwrap();
    paste(
        &mut h,
        "copied.png",
        Arc::new(move || Found::Files(vec![file.clone()])),
    );
    assert_eq!(count(&h), 5);

    paste(&mut h, "only words", Arc::new(|| Found::Nothing));
    assert_eq!(count(&h), 5);
    assert!(h.query_by_label("There is no picture to paste").is_some());
    assert_eq!(h.state().error, None);
}

#[test]
fn the_edit_button_opens_the_menu() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    h.get_by_label("Edit").click();
    h.run();
    assert!(
        h.state().menu.at.is_none(),
        "nothing selected, nothing to edit"
    );
    lock(&h.state().board).selection = vec![1];
    h.get_by_label("Edit").click();
    h.run();
    assert!(h.state().menu.at.is_some());
}

#[test]
fn right_click_keeps_a_multi_selection_and_right_drag_opens_nothing() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    lock(&h.state().board).selection = vec![1, 2];
    let at = placed(&h, -200., -50.);
    h.hover_at(at);
    h.run();
    right_button(&mut h, at, true);
    right_button(&mut h, at, false);
    h.run();
    assert!(h.state().menu.at.is_some());
    assert_eq!(lock(&h.state().board).selection, vec![1, 2]);

    // On an unselected item, the click takes it alone.
    h.state_mut().menu.at = None;
    let at = placed(&h, 0., 200.);
    h.hover_at(at);
    h.run();
    right_button(&mut h, at, true);
    right_button(&mut h, at, false);
    h.run();
    assert_eq!(lock(&h.state().board).selection, vec![3]);

    // A right drag pans, and opens no menu.
    h.state_mut().menu.at = None;
    h.hover_at(at);
    h.run();
    right_button(&mut h, at, true);
    h.run();
    h.hover_at(at + vec2(40., 0.));
    h.run();
    right_button(&mut h, at + vec2(40., 0.), false);
    h.run();
    assert!(h.state().menu.at.is_none());
}

#[test]
fn zoom_keys_stay_within_the_limits() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    let zoom = |h: &Harness<BoardApp>| lock(&h.state().board).doc.view.zoom;
    assert_eq!(zoom(&h), 0.5);
    h.key_press(egui::Key::Plus);
    h.run();
    assert!((zoom(&h) - 0.58).abs() < 1e-9, "{}", zoom(&h));
    h.key_press(egui::Key::Num1);
    h.run();
    assert_eq!(zoom(&h), 1.);
    lock(&h.state().board).doc.view.zoom = 32.;
    h.key_press(egui::Key::Plus);
    h.run();
    assert_eq!(zoom(&h), 32.);
    lock(&h.state().board).doc.view.zoom = 0.001;
    h.key_press(egui::Key::Minus);
    h.run();
    assert_eq!(zoom(&h), 0.001);
}

#[test]
fn the_wheel_zooms() {
    let (board, dir) = board();
    let mut h = app_fast(board, &dir.path().join("live.sock"));
    h.hover_at(placed(&h, 0., 0.));
    h.run();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0., 1.),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(200);
    let zoom = lock(&h.state().board).doc.view.zoom;
    assert!((zoom - 0.58).abs() < 0.01, "{zoom}");
}

#[test]
fn g_shift_g_and_tab_toggle_what_is_shown() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    h.key_press(egui::Key::G);
    h.run();
    assert!(h.state().widget.grid);
    h.key_press_modifiers(Modifiers::SHIFT, egui::Key::G);
    h.run();
    assert!(h.state().widget.gray);
    h.key_press(egui::Key::G);
    h.run();
    assert!(!h.state().widget.grid);

    h.key_press(egui::Key::Tab);
    h.run();
    assert!(h.state().hidden);
    assert!(h.query_by_label("Board menu").is_none());
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().hidden);
    assert!(h.query_by_label("Board menu").is_some());
}

#[test]
fn double_click_frames_an_image_and_again_returns() {
    let (mut board, dir) = board();
    let picture = Shape::Image(refdesk_core::Picture {
        asset: "a.png".into(),
        ..Default::default()
    });
    board
        .change(|items| {
            items.push(Item::new(
                9,
                picture,
                [500., 300., 100., 80.],
                "#ffffff",
                1.,
            ));
            Ok(())
        })
        .unwrap();
    let before = board.doc.view;
    let mut h = app_fast(board, &dir.path().join("live.sock"));
    let at = placed(&h, 550., 340.);
    double_click(&mut h, at);
    {
        let board = lock(&h.state().board);
        assert_eq!(board.selection, vec![9]);
        assert!(board.doc.view.zoom > before.zoom, "framed closer");
    }
    // The picture is in the middle now; clicking it again goes back.
    h.run_steps(20);
    let middle = h.state().widget.rect().center();
    double_click(&mut h, middle);
    let board = lock(&h.state().board);
    assert_eq!(board.doc.view.zoom, before.zoom);
    assert_eq!(board.doc.view.center, before.center);
    assert!(
        board.selection.is_empty(),
        "the selection from before the click"
    );
}

#[test]
fn page_keys_step_images_and_alt_left_returns() {
    let (mut board, dir) = board();
    for (id, x) in [(9, 500.), (10, 700.)] {
        let picture = Shape::Image(refdesk_core::Picture {
            asset: "a.png".into(),
            ..Default::default()
        });
        board
            .change(|items| {
                items.push(Item::new(id, picture, [x, 300., 100., 80.], "#ffffff", 1.));
                Ok(())
            })
            .unwrap();
    }
    let before = board.doc.view;
    let mut h = app(board, &dir.path().join("live.sock"));
    h.key_press(egui::Key::PageDown);
    h.run();
    assert_eq!(lock(&h.state().board).selection, vec![9]);
    h.key_press(egui::Key::PageDown);
    h.run();
    assert_eq!(lock(&h.state().board).selection, vec![10]);
    h.key_press_modifiers(Modifiers::ALT, egui::Key::ArrowLeft);
    h.run();
    let board = lock(&h.state().board);
    assert_eq!(board.doc.view.zoom, before.zoom);
    assert_eq!(board.doc.view.center, before.center);
    assert!(board.selection.is_empty());
}

#[test]
fn tool_keys_pick_tools() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    for (key, tool) in [
        (egui::Key::P, Tool::Pen),
        (egui::Key::A, Tool::Arrow),
        (egui::Key::R, Tool::Rect),
        (egui::Key::E, Tool::Eraser),
        (egui::Key::V, Tool::Select),
        (egui::Key::H, Tool::Hand),
    ] {
        h.key_press(key);
        h.run();
        assert_eq!(h.state().widget.tools.tool(), tool, "{key:?}");
    }
}

#[test]
fn drawing_with_the_pen_is_one_undo_step() {
    let (board, dir) = board();
    let (revision, count) = (board.doc.revision, board.doc.items.len());
    let mut h = app(board, &dir.path().join("live.sock"));
    h.key_press(egui::Key::P);
    h.run();
    let from = placed(&h, 0., 0.);
    h.hover_at(from);
    h.run();
    mouse(&h, from, true);
    h.hover_at(from + vec2(40., 30.));
    h.run();
    mouse(&h, from + vec2(40., 30.), false);
    h.run();
    {
        let board = lock(&h.state().board);
        assert_eq!(board.doc.items.len(), count + 1);
        assert_eq!(board.doc.revision, revision + 1);
    }
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Z);
    h.run();
    assert_eq!(lock(&h.state().board).doc.items.len(), count);
}

#[test]
fn r_again_draws_circles_until_it_is_pressed_again() {
    let (board, dir) = board();
    let count = board.doc.items.len();
    let mut h = app(board, &dir.path().join("live.sock"));
    let tool = |h: &Harness<BoardApp>| h.state().widget.tools.tool();
    let named = |h: &Harness<BoardApp>, name| h.query_by_label(name).is_some();
    let r = egui::Key::R;
    h.key_press(r);
    h.run();
    assert_eq!(tool(&h), Tool::Rect);
    assert!(named(&h, "Rectangle") && !named(&h, "Circle"));
    // Held down, the key repeats: that is still one press.
    h.key_down(r);
    h.run();
    h.key_down(r);
    h.run();
    h.key_up(r);
    h.run();
    assert_eq!(tool(&h), Tool::Ellipse);
    assert!(named(&h, "Circle") && !named(&h, "Rectangle"));
    assert!(named(&h, "Coral"), "the inks are there for a circle too");

    // Another tool and back: still circles, by key and by button.
    h.key_press(egui::Key::V);
    h.run();
    assert!(named(&h, "Circle"));
    h.key_press(r);
    h.run();
    assert_eq!(tool(&h), Tool::Ellipse);
    h.get_by_label("Pen").click();
    h.run();
    h.get_by_label("Circle").click();
    h.run();
    assert_eq!(tool(&h), Tool::Ellipse);
    h.get_by_label("Circle").hover();
    h.run_steps(60);
    assert!(named(&h, "Circle   R"), "the tooltip");

    let from = placed(&h, 200., -300.);
    h.hover_at(from);
    h.run();
    mouse(&h, from, true);
    h.hover_at(from + vec2(60., 40.));
    h.run();
    // During the drag the key waits.
    h.key_press(r);
    h.run();
    mouse(&h, from + vec2(60., 40.), false);
    h.run();
    {
        let board = lock(&h.state().board);
        assert_eq!(board.doc.items.len(), count + 1);
        let circle = board.doc.items.last().unwrap();
        let Shape::Stroke { points, .. } = &circle.shape else {
            panic!("{circle:?}")
        };
        assert_eq!(points, &refdesk_core::ellipse([200., -300., 120., 80.]));
    }
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Z);
    h.run();
    assert_eq!(lock(&h.state().board).doc.items.len(), count);

    h.get_by_label("Circle").click();
    h.run();
    assert_eq!(tool(&h), Tool::Rect);
    assert!(named(&h, "Rectangle"));
}

/// The color picker has numbers that can be typed over.
#[test]
fn typing_a_color_does_nothing_to_the_board() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    let zoom = lock(&h.state().board).doc.view.zoom;
    lock(&h.state().board).selection = vec![1, 2, 3];
    h.key_press(egui::Key::P);
    h.run();
    h.get_by_role(Role::ColorWell).click();
    h.run();
    h.get_all_by_role(Role::SpinButton).next().unwrap().click();
    h.run();
    for key in [egui::Key::Backspace, egui::Key::Num1, egui::Key::Delete] {
        h.key_press(key);
        h.run();
    }
    h.event(egui::Event::Copy);
    h.event(egui::Event::Paste("1".into()));
    h.run();
    assert!(!h.state().clipboard.busy());
    let board = lock(&h.state().board);
    assert_eq!(board.doc.items.len(), 3);
    assert_eq!(board.doc.view.zoom, zoom);
}

/// Tab also goes from button to button, and Space presses the one it is on.
#[test]
fn space_pans_after_tab_has_hidden_the_controls() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    let line = "Exported to /pictures/study.png";
    h.state_mut().notices.push(Notice::Text(line.into()));
    h.run();
    for (hidden, center) in [(true, -80.), (false, -160.)] {
        h.key_press(egui::Key::Tab);
        h.run();
        assert_eq!(h.state().hidden, hidden);
        h.key_down(egui::Key::Space);
        h.run();
        assert!(h.query_by_label(line).is_some(), "not dismissed");
        let from = placed(&h, -250., -50.);
        h.hover_at(from);
        h.run();
        mouse(&h, from, true);
        h.hover_at(from + vec2(40., 0.));
        mouse(&h, from + vec2(40., 0.), false);
        h.key_up(egui::Key::Space);
        h.run();
        assert_eq!(lock(&h.state().board).doc.view.center[0], center);
    }
}

#[test]
fn tab_in_a_menu_goes_through_the_menu() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    h.get_by_label("Board menu").click();
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    assert!(!h.state().hidden);
    assert!(egui::Popup::is_any_open(&h.ctx));
}

/// Enter also applies a crop, which must not happen in the same moment.
#[test]
fn the_crop_button_works_by_keyboard() {
    let (mut board, dir) = board();
    let picture = Shape::Image(refdesk_core::Picture {
        asset: "a.png".into(),
        ..Default::default()
    });
    board
        .change(|items| {
            items.push(Item::new(9, picture, [0., 0., 100., 80.], "#ffffff", 1.));
            Ok(())
        })
        .unwrap();
    board.selection = vec![9];
    let mut h = app(board, &dir.path().join("live.sock"));
    h.get_by_label("Crop").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().widget.tools.tool(), Tool::Crop);
}

#[test]
fn escape_in_a_menu_only_closes_the_menu() {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    lock(&h.state().board).selection = vec![1, 2];
    let at = placed(&h, -200., -50.);
    h.hover_at(at);
    h.run();
    right_button(&mut h, at, true);
    right_button(&mut h, at, false);
    h.run();
    assert!(h.state().menu.at.is_some());
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.state().menu.at.is_none());
    assert_eq!(lock(&h.state().board).selection, [1, 2]);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(lock(&h.state().board).selection.is_empty());

    h.key_press(egui::Key::P);
    h.run();
    h.get_by_role(Role::ColorWell).click();
    h.run();
    assert!(egui::Popup::is_any_open(&h.ctx));
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!egui::Popup::is_any_open(&h.ctx));
    assert_eq!(h.state().widget.tools.tool(), Tool::Pen);
}

#[test]
fn a_click_on_a_message_does_not_take_ctrl_c_from_the_items() {
    let (mut board, dir) = board();
    board.selection = vec![1];
    let mut h = app_fast(board, &dir.path().join("live.sock"));
    let line = "Exported";
    h.state_mut().notices.push(Notice::Text(line.into()));
    h.run();
    let at = h.get_by_label(line).rect().center();
    let copy = |h: &mut Harness<BoardApp>| {
        h.event(egui::Event::Copy);
        h.step();
        let commands = &h.output().platform_output.commands;
        let words = commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::CopyText(_)));
        (words, h.state().clipboard.putting())
    };
    h.hover_at(at);
    h.run();
    mouse(&h, at, true);
    mouse(&h, at, false);
    h.run();
    assert_eq!(copy(&mut h), (false, true));
    until(&mut h, |app| !app.clipboard.putting());
    h.run_steps(60);
    double_click(&mut h, at);
    assert_eq!(copy(&mut h), (true, false));
}

#[test]
fn going_back_from_a_picture_brings_back_the_last_selection() {
    let (mut board, dir) = board();
    let picture = Shape::Image(refdesk_core::Picture {
        asset: "a.png".into(),
        ..Default::default()
    });
    board
        .change(|items| {
            let bounds = [500., 300., 100., 80.];
            items.push(Item::new(9, picture, bounds, "#ffffff", 1.));
            Ok(())
        })
        .unwrap();
    let mut h = app_fast(board, &dir.path().join("live.sock"));
    let at = placed(&h, 550., 340.);
    // A click on it with nothing selected, some time before.
    h.hover_at(at);
    h.run();
    mouse(&h, at, true);
    mouse(&h, at, false);
    h.run();
    h.run_steps(60);
    for selected in [vec![1, 2], vec![9]] {
        lock(&h.state().board).selection = selected.clone();
        double_click(&mut h, at);
        assert_eq!(lock(&h.state().board).selection, [9]);
        h.run_steps(60);
        h.key_press_modifiers(Modifiers::ALT, egui::Key::ArrowLeft);
        h.run();
        assert_eq!(lock(&h.state().board).selection, selected);
        h.run_steps(60);
    }
}
