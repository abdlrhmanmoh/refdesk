//! Typing notes in the window: placing one, saving and cancelling, and what
//! happens to the typing when others change the board or it is left.

use super::tests::board;
use super::*;
use egui::{Event, ImeEvent, Key, Modifiers, PointerButton, Pos2, ViewportEvent, ViewportId, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use refdesk_core::{CORAL, Shape};
use refdesk_mcp::{Agent, Host, Stop};
use refdesk_text::{from_layout, note_bounds, source_layout, wrap_width};
use serde_json::{Value, json};

struct Window {
    h: Harness<'static, BoardApp>,
    dir: tempfile::TempDir,
}

/// A board of two notes reading "a" and a line, at half zoom. Note 1 is at
/// (-300, -100), note 2 at (-140, -100), both 200 wide with letters 16 high.
fn window() -> Window {
    let (board, dir) = board();
    let socket = dir.path().join("live.sock");
    // Short frames, so that two clicks can make a double one.
    let mut h = Harness::builder()
        .with_step_dt(1. / 60.)
        .build_eframe(|_| BoardApp::with_socket(board, &socket));
    h.run();
    Window { h, dir }
}

impl Window {
    /// Run frames until `done`, for as long as only a hang would take.
    fn until(&mut self, done: impl Fn(&BoardApp) -> bool) {
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !done(self.h.state()) {
            assert!(std::time::Instant::now() < limit, "never happened");
            std::thread::sleep(std::time::Duration::from_millis(1));
            self.h.step();
        }
    }
    fn screen(&self, [x, y]: Pt) -> Pos2 {
        let view = lock(&self.h.state().board).doc.view;
        self.h.state().widget.rect().center()
            + vec2(
                ((x - view.center[0]) * view.zoom) as f32,
                ((y - view.center[1]) * view.zoom) as f32,
            )
    }
    fn button(&mut self, at: Pos2, pressed: bool, modifiers: Modifiers) {
        self.h.event_modifiers(
            Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            },
            modifiers,
        );
    }
    fn click_at(&mut self, at: Pos2, modifiers: Modifiers) {
        self.h.hover_at(at);
        self.h.run();
        self.button(at, true, modifiers);
        self.h.step();
        self.button(at, false, modifiers);
        self.h.run();
    }
    /// Click a board point, not as a second click of a double one.
    fn click(&mut self, at: Pt) {
        self.h.run_steps(30);
        let at = self.screen(at);
        self.click_at(at, Modifiers::NONE);
    }
    fn double_click(&mut self, at: Pt) {
        self.h.run_steps(30);
        let at = self.screen(at);
        self.h.hover_at(at);
        self.h.run();
        for _ in 0..2 {
            self.button(at, true, Modifiers::NONE);
            self.h.step();
            self.button(at, false, Modifiers::NONE);
            self.h.step();
        }
        self.h.run();
    }
    fn drag(&mut self, from: Pt, to: Pt) {
        self.h.run_steps(30);
        let (from, to) = (self.screen(from), self.screen(to));
        self.h.hover_at(from);
        self.h.run();
        self.button(from, true, Modifiers::NONE);
        self.h.step();
        self.h.hover_at(to);
        self.h.step();
        self.button(to, false, Modifiers::NONE);
        self.h.run();
    }
    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run();
    }
    fn command(&mut self, key: Key) {
        self.h.key_press_modifiers(Modifiers::COMMAND, key);
        self.h.run();
    }
    fn type_text(&mut self, text: &str) {
        self.h.event(Event::Text(text.into()));
        self.h.run();
    }
    fn send(&mut self, event: Event) {
        self.h.event(event);
        self.h.run();
    }
    fn editing(&self) -> bool {
        self.h.state().widget.editing()
    }
    /// Press N and click at a board point.
    fn place(&mut self, at: Pt) {
        self.key(Key::N);
        assert_eq!(self.h.state().widget.tools.tool(), Tool::Note);
        self.click(at);
        assert!(self.editing());
    }
    /// Start typing into note 1.
    fn edit_first(&mut self) {
        self.double_click([-280., -90.]);
        assert!(self.editing());
    }
    fn items(&self) -> Arc<Vec<Item>> {
        lock(&self.h.state().board).doc.items.clone()
    }
    fn item(&self, id: u64) -> Item {
        lock(&self.h.state().board).get(id).unwrap().clone()
    }
    fn words(&self, id: u64) -> String {
        words(&self.item(id))
    }
    fn revision(&self) -> u64 {
        lock(&self.h.state().board).doc.revision
    }
    fn selection(&self) -> Vec<u64> {
        lock(&self.h.state().board).selection.clone()
    }
    fn undo(&mut self) {
        lock(&self.h.state().board).history(false).unwrap();
        self.h.run();
    }
    /// An edit by an AI, through the server.
    fn ai(&mut self, ops: Value) {
        let agent = Agent {
            id: "ai".into(),
            name: "AI".into(),
        };
        let host = self.h.state().host.clone();
        let args = json!({"ops": ops});
        host.call(&agent, "board_edit", args, &Stop::default())
            .unwrap();
        self.h.run();
    }
    /// Text the app has put on the clipboard this frame.
    fn copied(&self) -> Option<String> {
        self.h
            .output()
            .platform_output
            .commands
            .iter()
            .find_map(|c| match c {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
    }
}

fn words(item: &Item) -> String {
    match &item.shape {
        Shape::Note { text, .. } => text.clone(),
        _ => panic!("not a note"),
    }
}

/// Empty board, well clear of the notes and the line.
const EMPTY: Pt = [100., -200.];

#[test]
fn a_click_places_a_note_that_is_typed_and_saved_as_one_undo_step() {
    let mut w = window();
    let revision = w.revision();
    w.place(EMPTY);
    assert_eq!(w.h.state().widget.tools.tool(), Tool::Select, "as in GTK");
    w.type_text("hello");
    w.key(Key::Enter);
    w.type_text("world");
    assert_eq!(w.revision(), revision, "the board waits");
    assert_eq!(w.items().len(), 3);

    w.command(Key::Enter);
    assert!(!w.editing());
    assert_eq!(w.revision(), revision + 1);
    let note = w.items()[3].clone();
    assert_eq!(words(&note), "hello\nworld");
    assert_eq!(note.color, CORAL);
    // 3 px of pen is 18 px of letters on screen, at half zoom.
    assert_eq!(note.size, 36.);
    assert!(matches!(
        note.shape,
        Shape::Note {
            min_height: None,
            ..
        }
    ));
    let [x, y, width, height] = note.bounds;
    assert!((x - EMPTY[0]).abs() < 1. && (y - EMPTY[1]).abs() < 1.);
    assert_eq!(width, 15. * 36.);
    let fits = note_bounds([x, y], "hello\nworld", 36., Some(width), None);
    assert_eq!([x, y, width, height], fits);
    assert_eq!(w.selection(), [note.id]);

    w.undo();
    assert_eq!(w.items().len(), 3);
}

#[test]
fn a_drag_draws_the_box_of_the_note() {
    let mut w = window();
    w.key(Key::N);
    w.h.run_steps(30);
    let from = w.screen([300., 0.]);
    w.h.hover_at(from);
    w.h.run();
    w.button(from, true, Modifiers::NONE);
    w.h.step();
    let to = w.screen([80., -200.]);
    w.h.hover_at(to);
    w.h.step();
    assert!(
        matches!(w.h.state().widget.marks(), [refdesk_ui::Mark::Marquee(_)]),
        "the box is drawn"
    );
    w.button(to, false, Modifiers::NONE);
    w.h.run();
    w.type_text("box");
    w.command(Key::Enter);
    let note = w.items()[3].clone();
    let [x, y, width, height] = note.bounds;
    assert!(
        (x - 80.).abs() < 1. && (y + 200.).abs() < 1.,
        "{:?}",
        note.bounds
    );
    assert!((width - 220.).abs() < 2. && (height - 200.).abs() < 2.);
    let Shape::Note { min_height, .. } = note.shape else {
        unreachable!()
    };
    assert_eq!(min_height, Some(height));
}

#[test]
fn an_empty_new_note_and_a_cancelled_one_leave_nothing() {
    let mut w = window();
    let revision = w.revision();
    w.place(EMPTY);
    w.command(Key::Enter);
    assert!(!w.editing());

    w.place(EMPTY);
    w.type_text("  ");
    w.key(Key::Enter);
    w.click([300., 100.]);
    assert!(!w.editing());

    w.place(EMPTY);
    w.type_text("never");
    w.key(Key::Escape);
    assert!(!w.editing());

    assert_eq!(w.items().len(), 3);
    assert_eq!(w.revision(), revision);
    assert!(w.selection().is_empty());
    assert!(!lock(&w.h.state().board).can_redo());
}

#[test]
fn a_press_outside_saves_and_then_acts_as_usual() {
    let mut w = window();
    w.place(EMPTY);
    w.type_text("kept");
    // On note 2: the note typed is saved, and note 2 is selected.
    w.click([0., -90.]);
    assert!(!w.editing());
    assert_eq!(words(&w.items()[3]), "kept");
    assert_eq!(w.selection(), [2]);

    // On a control, which acts on the board that has the note.
    w.place(EMPTY);
    w.type_text("undone at once");
    w.h.get_by_label("Undo").click();
    w.h.run();
    assert!(!w.editing());
    assert_eq!(w.items().len(), 4);
    assert!(lock(&w.h.state().board).can_redo());
}

#[test]
fn a_double_click_edits_a_note_and_an_unchanged_one_is_no_step() {
    let mut w = window();
    let view = lock(&w.h.state().board).doc.view;
    let revision = w.revision();
    w.edit_first();
    let now = lock(&w.h.state().board).doc.view;
    assert_eq!(
        (now.center, now.zoom),
        (view.center, view.zoom),
        "not framed"
    );
    assert!(w.selection().is_empty());
    w.command(Key::Enter);
    assert_eq!(w.revision(), revision);
    assert_eq!(w.selection(), [1]);

    // The caret starts at the end.
    w.edit_first();
    w.type_text("bc");
    w.command(Key::Enter);
    assert_eq!(w.words(1), "abc");
    assert_eq!(w.revision(), revision + 1);
    let [x, y, width, height] = w.item(1).bounds;
    assert_eq!(
        [x, y, width, height],
        note_bounds([-300., -100.], "abc", 16., Some(200.), None)
    );
    w.undo();
    assert_eq!(w.words(1), "a");
    assert_eq!(w.item(1).bounds, [-300., -100., 200., 100.]);

    // Cancelling keeps the words, and so does emptying, as in GTK.
    let revision = w.revision();
    w.edit_first();
    w.type_text("zzz");
    w.key(Key::Escape);
    assert!(!w.editing());
    assert_eq!(w.selection(), [1]);
    w.edit_first();
    w.command(Key::A);
    w.key(Key::Backspace);
    w.command(Key::Enter);
    assert!(!w.editing());
    assert_eq!(w.words(1), "a");
    assert_eq!(w.revision(), revision);

    // A locked note cannot be changed, so a double click only frames it.
    lock(&w.h.state().board)
        .change(|items| {
            items[0].locked = true;
            Ok(())
        })
        .unwrap();
    w.double_click([-280., -90.]);
    assert!(!w.editing());
}

#[test]
fn keys_typed_into_a_note_do_nothing_to_the_board() {
    let mut w = window();
    lock(&w.h.state().board).doc.view.center = [0., 0.];
    let view = lock(&w.h.state().board).doc.view;
    let revision = w.revision();
    w.edit_first();
    for (key, letter) in [(Key::V, "v"), (Key::F, "f"), (Key::N, "n"), (Key::E, "e")] {
        w.h.key_press(key);
        w.type_text(letter);
    }
    for key in [Key::Delete, Key::Tab, Key::PageDown, Key::OpenBracket] {
        w.key(key);
    }
    for key in [Key::D, Key::P, Key::S, Key::Y] {
        w.command(key);
    }
    assert!(w.editing());
    assert_eq!(w.h.state().widget.tools.tool(), Tool::Select);
    assert_eq!(w.items().len(), 3);
    assert_eq!(w.revision(), revision);
    let now = lock(&w.h.state().board).doc.view;
    assert_eq!((now.center, now.zoom), (view.center, view.zoom));
    assert!(!w.h.state().hidden, "Tab does not hide the controls");
    w.command(Key::Enter);
    assert_eq!(w.words(1), "avfne");
}

#[test]
fn the_text_has_its_own_undo_selection_and_clipboard() {
    let mut w = window();
    w.place(EMPTY);
    w.type_text("one two");
    w.command(Key::A);
    w.h.event(Event::Copy);
    w.h.step();
    assert_eq!(w.copied().as_deref(), Some("one two"));
    w.h.run();
    assert!(!w.h.state().clipboard.busy(), "no items are copied");
    w.h.event(Event::Cut);
    w.h.step();
    assert_eq!(w.copied().as_deref(), Some("one two"));
    w.h.run();
    w.send(Event::Paste("three\r\nfour".into()));
    w.key(Key::ArrowLeft);
    w.h.key_press_modifiers(Modifiers::SHIFT, Key::Home);
    w.h.run();
    w.type_text("F");
    w.command(Key::Enter);
    assert_eq!(words(&w.items()[3]), "three\nFr");

    // Ctrl+Z takes back typing, not the board.
    let revision = w.revision();
    w.edit_first();
    w.type_text("bc");
    w.h.run_steps(100);
    w.command(Key::Z);
    assert_eq!(w.revision(), revision);
    w.command(Key::Enter);
    assert_eq!(w.words(1), "a");
    assert_eq!(w.revision(), revision);
    assert_eq!(w.items().len(), 4);
}

#[test]
fn an_input_method_composes_in_place() {
    let mut w = window();
    w.place(EMPTY);
    let preedit = |text: &str| {
        Event::Ime(ImeEvent::Preedit {
            text: text.into(),
            active_range_chars: None,
        })
    };
    w.type_text("a ");
    w.send(preedit("n"));
    w.h.step();
    assert!(w.h.output().platform_output.ime.is_some(), "it has a caret");
    w.send(preedit("にほ"));
    // Esc is the input method's while it composes.
    w.key(Key::Escape);
    assert!(w.editing());
    w.send(preedit(""));
    w.send(preedit("にほん"));
    w.send(Event::Ime(ImeEvent::Commit("日本".into())));
    w.type_text("!");
    w.command(Key::Enter);
    assert_eq!(words(&w.items()[3]), "a 日本!");

    // What is being composed is kept when the typing ends by a press outside.
    w.place(EMPTY);
    w.send(preedit("かな"));
    w.click([300., 100.]);
    assert_eq!(words(&w.items()[4]), "かな");
}

/// The caret follows the rows of the note as it is drawn: a click places it,
/// and Home, End and the arrows move along the wrapped lines.
#[test]
fn the_caret_follows_the_wrapping_of_the_note() {
    let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda";
    let mut w = window();
    w.edit_first();
    w.command(Key::A);
    w.type_text(text);
    w.command(Key::Enter);
    let note = w.item(1);
    let layout = source_layout(text, wrap_width(200., 16.));
    let lines: Vec<_> = layout.lines.iter().map(|l| l.source.clone()).collect();
    assert!(lines.len() > 3, "it wraps: {lines:?}");

    let point = |at: usize| {
        let [x, y, _, h] = layout.caret(at);
        from_layout(&note, [x + 0.5, y + h / 2.])
    };
    let insert = |w: &mut Window, at: usize| {
        w.type_text("#");
        w.command(Key::Enter);
        assert_eq!(w.words(1).find('#'), Some(at));
        w.undo();
    };
    let start = |w: &mut Window, at: usize| {
        w.double_click([-280., -90.]);
        w.click(point(at));
        assert!(w.editing(), "a click inside stays");
    };

    let third = lines[2].start + 3;
    start(&mut w, third);
    insert(&mut w, third);

    start(&mut w, third);
    w.key(Key::Home);
    insert(&mut w, lines[2].start);

    start(&mut w, third);
    w.key(Key::End);
    insert(&mut w, lines[2].end);

    // Up and down keep the column.
    start(&mut w, third);
    w.key(Key::ArrowUp);
    w.key(Key::ArrowDown);
    insert(&mut w, third);
    start(&mut w, lines[1].start);
    w.key(Key::ArrowDown);
    insert(&mut w, lines[2].start);
}

#[test]
fn right_to_left_and_mixed_text_is_typed_like_any_other() {
    let mut w = window();
    w.place(EMPTY);
    w.type_text("مرحبا");
    w.key(Key::Home);
    w.type_text("(");
    w.key(Key::End);
    w.type_text(")");
    w.command(Key::Enter);
    assert_eq!(words(&w.items()[3]), "(مرحبا)");

    // Wrapped, with both directions in a line and spaces where it breaks.
    let mixed = "one مرحبا two שלום three لا  ".repeat(8);
    w.place([300., 100.]);
    w.send(Event::Paste(mixed.clone()));
    for key in [
        Key::ArrowUp,
        Key::End,
        Key::ArrowUp,
        Key::Home,
        Key::ArrowDown,
    ] {
        w.key(key);
    }
    w.command(Key::A);
    w.type_text(&mixed);
    w.command(Key::Enter);
    assert_eq!(words(&w.items()[4]), mixed);
}

#[test]
fn a_turned_note_is_clicked_in_where_its_letters_are() {
    let mut w = window();
    lock(&w.h.state().board)
        .change(|items| {
            items[0].rot = 90.;
            Ok(())
        })
        .unwrap();
    w.h.run();
    let middle = w.item(1).center();
    w.double_click(middle);
    w.type_text("bcdef");
    w.h.run();
    let note = w.item(1);
    // Turned a quarter, the note keeps its top left corner as it grows.
    let anchor = note.corners()[0];
    let mut shown = note.clone();
    shown.bounds = note_bounds([0., 0.], "abcdef", 16., Some(200.), None);
    let at = shown.corners()[0];
    shown.bounds[0] += anchor[0] - at[0];
    shown.bounds[1] += anchor[1] - at[1];
    let layout = source_layout("abcdef", wrap_width(200., 16.));
    let [x, y, _, h] = layout.caret(3);
    w.click(from_layout(&shown, [x + 0.5, y + h / 2.]));
    assert!(w.editing());
    w.type_text("#");
    w.command(Key::Enter);
    assert_eq!(w.words(1), "abc#def");
    let corner = w.item(1).corners()[0];
    assert!((corner[0] - anchor[0]).abs() < 1e-6 && (corner[1] - anchor[1]).abs() < 1e-6);
}

#[test]
fn what_others_change_while_a_note_is_typed_stays() {
    let mut w = window();
    w.edit_first();
    w.type_text("bc");
    w.ai(json!([
        {"op": "update", "id": 2, "text": "from the AI"},
        {"op": "transform", "id": 1, "x": -400, "y": -100},
        {"op": "update", "id": 1, "color": "#89bfff", "text": "the AI's words"},
    ]));
    assert!(w.editing());
    w.command(Key::Enter);
    assert_eq!(w.words(2), "from the AI");
    let note = w.item(1);
    assert_eq!(words(&note), "abc", "the person's words are kept");
    assert_eq!((note.color.as_str(), note.bounds[0]), ("#89bfff", -400.));
    // Undoing gives the AI's words back.
    w.undo();
    assert_eq!(w.words(1), "the AI's words");
}

#[test]
fn an_ai_change_to_a_note_not_typed_in_yet_is_shown_and_kept() {
    let mut w = window();
    w.edit_first();
    w.ai(json!([{"op": "update", "id": 1, "text": "newer"}]));
    let revision = w.revision();
    w.command(Key::Enter);
    assert_eq!((w.words(1).as_str(), w.revision()), ("newer", revision));

    // Typing after it goes on from the new words.
    w.edit_first();
    w.ai(json!([{"op": "update", "id": 1, "text": "newest"}]));
    w.key(Key::End);
    w.type_text("!");
    w.command(Key::Enter);
    assert_eq!(w.words(1), "newest!");
}

#[test]
fn a_note_deleted_or_locked_while_typed_is_saved_as_a_new_one() {
    for op in [
        json!({"op": "delete", "id": 1}),
        json!({"op": "update", "id": 1, "locked": true}),
        json!({"op": "update", "id": 1, "hidden": true}),
    ] {
        let deleted = op["op"] == "delete";
        let mut w = window();
        w.edit_first();
        w.type_text("bc");
        w.ai(json!([op]));
        assert!(w.editing());
        w.command(Key::Enter);
        assert!(!w.editing());
        let items = w.items();
        assert_eq!(items.len(), if deleted { 3 } else { 4 });
        let new = items.last().unwrap();
        assert_eq!(words(new), "abc");
        assert!(new.id > 3 && !new.locked && !new.hidden);
        assert_eq!(new.bounds[0..3], [-300., -100., 200.]);
        assert_eq!(w.selection(), [new.id]);
        if !deleted {
            assert_eq!(w.words(1), "a");
        }
        w.undo();
        assert_eq!(w.items().len(), items.len() - 1);
    }
}

#[test]
fn a_note_holds_no_more_than_the_board_allows() {
    let mut w = window();
    w.place(EMPTY);
    w.send(Event::Paste("é".repeat(5000)));
    w.command(Key::Enter);
    assert!(!w.editing());
    assert_eq!(words(&w.items()[3]).len(), 8192);
}

#[test]
fn closing_saves_what_is_being_typed() {
    let mut w = window();
    w.place(EMPTY);
    w.type_text("before closing");
    let root = w.h.input_mut().viewports.get_mut(&ViewportId::ROOT);
    root.unwrap().events.push(ViewportEvent::Close);
    w.h.step();
    assert!(!w.editing());
    assert_eq!(words(&w.items()[3]), "before closing");
    let file = w.dir.path().join("board.json");
    w.until(|app| !lock(&app.board).save_pending());
    let saved = std::fs::read_to_string(file).unwrap();
    assert!(saved.contains("before closing"));
}

#[test]
fn opening_another_board_saves_what_is_being_typed() {
    let mut w = window();
    let other = tempfile::tempdir().unwrap();
    w.place(EMPTY);
    w.type_text("before leaving");
    w.h.state_mut().open(other.path().to_owned());
    let next = refdesk_engine::platform::canonical(other.path()).unwrap();
    w.until(|app| lock(&app.board).root == next);
    w.h.run();
    assert!(!w.editing());
    assert!(w.items().is_empty(), "nothing goes to the other board");
    let first = Board::open_read_only(w.dir.path()).unwrap();
    assert_eq!(first.doc.items.len(), 4);
    assert_eq!(words(&first.doc.items[3]), "before leaving");
}

#[test]
fn a_board_is_not_left_while_it_refuses_the_note_being_typed() {
    let mut w = window();
    // Further out than an item may be, so the note cannot be added.
    lock(&w.h.state().board).doc.view.center = [2e7, 0.];
    w.place([2e7, 0.]);
    w.type_text("keep me");
    let root = w.h.input_mut().viewports.get_mut(&ViewportId::ROOT);
    root.unwrap().events.push(ViewportEvent::Close);
    w.h.step();
    let sent = &w.h.output().viewport_output[&ViewportId::ROOT].commands;
    assert!(sent.contains(&egui::ViewportCommand::CancelClose));
    assert!(w.editing() && w.h.state().error.is_some());

    let other = tempfile::tempdir().unwrap();
    w.h.state_mut().open(other.path().to_owned());
    w.until(|app| app.opening.is_none());
    w.h.run();
    assert!(w.editing() && w.h.state().error.is_some());
    assert!(w.h.state().leaving.is_none());
    assert_eq!(w.items().len(), 3, "still the first board");
}

#[test]
fn typing_off_screen_brings_the_caret_back() {
    let mut w = window();
    let height = w.h.state().widget.rect().height();
    lock(&w.h.state().board).doc.view.center = [0., 0.];
    let bottom = f64::from(height) - 20.;
    w.key(Key::N);
    w.click([0., bottom]);
    let before = lock(&w.h.state().board).doc.view.center[1];
    for _ in 0..6 {
        w.type_text("line");
        w.key(Key::Enter);
    }
    assert!(lock(&w.h.state().board).doc.view.center[1] > before + 50.);
}
