//! The Find dialog in the whole window, worked as a person does: by keys and
//! by the labels on screen.

use super::super::*;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, ViewportEvent, ViewportId, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use refdesk_core::{Picture, Shape};
use refdesk_mcp::{Agent, Host, Stop};
use serde_json::{Value, json};

type Window = Harness<'static, BoardApp>;

const LAMP: &str = "Note #1    red lamp";
const CHAIR: &str = "Note #2    blue chair";
const PICTURE: &str = "Image #3    refs/Lamp.png";
const FIST: &str = "Note #4    fist";

fn note(id: u64, text: &str, x: f64) -> Item {
    let shape = Shape::Note {
        text: text.into(),
        min_height: None,
    };
    Item::new(id, shape, [x, 0., 200., 100.], "#ffe4a1", 16.)
}

fn picture(id: u64, source: &str, x: f64) -> Item {
    let shape = Shape::Image(Picture {
        asset: "a.png".into(),
        name: "a.png".into(),
        source: Some(source.into()),
        ..Picture::default()
    });
    Item::new(id, shape, [x, 0., 200., 100.], "#ffffff", 1.)
}

/// Two notes, a picture, a third note and a line; a view called "Lamp side";
/// sets "People/Faces", "People/Hands" and "People Other".
fn board() -> (Board, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut board = Board::open(dir.path().to_owned()).unwrap();
    let line = Shape::Stroke {
        points: vec![[0., 500.], [100., 500.]],
        pressure: vec![],
    };
    board
        .change(|items| {
            items.push(note(1, "red lamp", 0.));
            items.push(note(2, "blue chair", 1000.));
            items.push(picture(3, "refs/Lamp.png", 2000.));
            items.push(note(4, "fist", 3000.));
            items.push(Item::path(5, line, "#ffffff", 4.));
            Ok(())
        })
        .unwrap();
    board.doc.view = View {
        center: [123., 45.],
        zoom: 2.,
    };
    board.save_view("Lamp side").unwrap();
    for (name, id) in [
        ("People/Faces", 1),
        ("People/Hands", 4),
        ("People Other", 2),
    ] {
        board.selection = vec![id];
        board.save_group(name).unwrap();
    }
    board.selection = vec![2];
    board.doc.view = View {
        center: [0., 0.],
        zoom: 0.5,
    };
    (board, dir)
}

struct Open {
    h: Window,
    _dir: tempfile::TempDir,
}

impl Open {
    fn of(board: Board, dir: tempfile::TempDir) -> Self {
        let socket = dir.path().join("live.sock");
        // Short frames, so that two clicks can make a double one.
        let mut h = Harness::builder()
            .with_step_dt(1. / 60.)
            .with_max_steps(super::super::tests::SETTLES)
            .build_eframe(|_| BoardApp::with_socket(board, &socket));
        h.run();
        Self { h, _dir: dir }
    }

    fn new() -> Self {
        let (board, dir) = board();
        Self::of(board, dir)
    }

    /// With the dialog up.
    fn finding() -> Self {
        let mut w = Self::new();
        w.find();
        w
    }

    fn find(&mut self) {
        self.command(Key::F);
        assert!(self.is_finding());
    }

    fn is_finding(&self) -> bool {
        self.h.state().navigator.is_some()
    }

    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run();
    }

    fn command(&mut self, key: Key) {
        self.h.key_press_modifiers(Modifiers::COMMAND, key);
        self.h.run();
    }

    fn back(&mut self) {
        self.h.key_press_modifiers(Modifiers::ALT, Key::ArrowLeft);
        self.h.run();
    }

    fn type_text(&mut self, text: &str) {
        self.h.event(Event::Text(text.into()));
        self.h.run();
    }

    /// Replace what the focused field holds.
    fn retype(&mut self, text: &str) {
        self.command(Key::A);
        self.key(Key::Backspace);
        self.type_text(text);
    }

    fn click(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.h.run();
    }

    /// Type a new name into its field.
    fn name(&mut self, name: &str) {
        self.h.get_by_label("New name").focus();
        self.h.run();
        self.retype(name);
    }

    fn shows(&self, label: &str) -> bool {
        self.h.query_by_label(label).is_some()
    }

    fn says(&self, part: &str) -> bool {
        self.h.query_all_by_label_contains(part).next().is_some()
    }

    fn enabled(&self, label: &str) -> bool {
        !self.h.get_by_label(label).accesskit_node().is_disabled()
    }

    fn view(&self) -> (Pt, f64) {
        let view = lock(&self.h.state().board).doc.view;
        (view.center, view.zoom)
    }

    fn selection(&self) -> Vec<u64> {
        let mut ids = lock(&self.h.state().board).selection.clone();
        ids.sort_unstable();
        ids
    }

    fn revision(&self) -> u64 {
        lock(&self.h.state().board).doc.revision
    }

    fn items(&self) -> usize {
        lock(&self.h.state().board).doc.items.len()
    }

    fn views(&self) -> Vec<String> {
        let board = lock(&self.h.state().board);
        board.doc.navigation.views.keys().cloned().collect()
    }

    fn sets(&self) -> Vec<String> {
        let board = lock(&self.h.state().board);
        board.doc.navigation.groups.keys().cloned().collect()
    }

    /// The view that frames these items.
    fn framing(&self, ids: &[u64]) -> (Pt, f64) {
        let board = lock(&self.h.state().board);
        let outlines = ids.iter().map(|&id| board.get(id).unwrap().outline());
        let region = refdesk_core::bounds(outlines).unwrap();
        let view = View::fit(region, board.screen, 48.);
        (view.center, view.zoom)
    }

    /// An edit by an AI, through the server, without drawing.
    fn ai_unseen(&self, ops: Value) {
        let agent = Agent {
            id: "ai".into(),
            name: "AI".into(),
            folder: None,
        };
        let host = self.h.state().host.clone();
        let args = json!({"ops": ops});
        host.call(&agent, "board_edit", args, &Stop::default())
            .unwrap();
    }

    fn ai(&mut self, ops: Value) {
        self.ai_unseen(ops);
        self.h.run();
    }

    fn pointer(&mut self, at: Pos2, pressed: bool) {
        self.h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }

    /// Press and release, a frame each.
    fn click_at(&mut self, at: Pos2) {
        self.h.hover_at(at);
        self.h.step();
        self.pointer(at, true);
        self.h.step();
        self.pointer(at, false);
        self.h.step();
    }

    fn double_click(&mut self, label: &str) {
        let at = self.h.get_by_label(label).rect().center();
        self.click_at(at);
        self.click_at(at);
        self.h.run();
    }

    /// Where a board point is in the window.
    fn placed(&self, x: f64, y: f64) -> Pos2 {
        let (center, zoom) = self.view();
        self.h.state().widget.rect().center()
            + vec2(
                ((x - center[0]) * zoom) as f32,
                ((y - center[1]) * zoom) as f32,
            )
    }
}

#[test]
fn every_kind_is_listed_and_search_ignores_case() {
    let mut w = Open::finding();
    let all = [
        "View    Lamp side",
        "Folder    People",
        "Set    People Other",
        "Set    People/Faces",
        "Set    People/Hands",
        LAMP,
        CHAIR,
        PICTURE,
        FIST,
    ];
    for label in all {
        assert!(w.shows(label), "{label}");
    }
    assert!(w.shows("9 results"), "a line is not listed");

    // Keys go to the search field, which has the focus from the start.
    w.type_text("LaMp");
    assert!(w.shows("3 results"));
    for label in ["View    Lamp side", LAMP, PICTURE] {
        assert!(w.shows(label), "{label}");
    }
    assert!(!w.shows(CHAIR) && !w.shows(FIST));

    w.retype("hands");
    assert!(w.shows("1 result") && w.shows("Set    People/Hands"));
    w.retype("folder");
    assert!(w.shows("1 result") && w.shows("Folder    People"));

    w.retype("nothing like it");
    assert!(w.shows("No matches"));
    assert!(!w.enabled("Go to") && !w.shows("Remove"));
    let view = w.view();
    w.key(Key::Enter);
    w.key(Key::ArrowDown);
    w.key(Key::Enter);
    assert!(w.is_finding());
    assert_eq!((w.view(), w.selection()), (view, vec![2]));
}

#[test]
fn keys_choose_while_typing_goes_on_and_escape_only_closes() {
    let mut w = Open::finding();
    w.type_text("note");
    // Down past the end stays on the last, up past the start on the first.
    for key in [Key::ArrowDown; 5] {
        w.key(key);
    }
    w.key(Key::ArrowUp);
    w.key(Key::Enter);
    assert!(!w.is_finding());
    assert_eq!(w.selection(), [2]);
    assert_eq!(w.view(), w.framing(&[2]));

    w.find();
    w.type_text("note");
    w.key(Key::ArrowDown);
    w.key(Key::ArrowUp);
    w.key(Key::ArrowUp);
    // The arrows left the caret at the end.
    w.type_text(" #4");
    assert!(w.shows("1 result"), "{:?}", w.selection());
    w.key(Key::Enter);
    assert_eq!(w.selection(), [4]);

    // Typing and Enter in one frame find before they go.
    w.find();
    w.h.event(Event::Text("chair".into()));
    w.key(Key::Enter);
    assert_eq!(w.selection(), [2]);
    // Nothing keeps the focus, so Space pans and keys are the board's.
    assert_eq!(w.h.ctx.memory(|m| m.focused()), None);

    let before = (w.view(), w.selection(), w.revision());
    w.find();
    w.type_text("fist");
    w.key(Key::Escape);
    assert!(!w.is_finding());
    assert_eq!((w.view(), w.selection(), w.revision()), before);
    assert_eq!(w.h.ctx.memory(|m| m.focused()), None);
    // It opens afresh.
    w.find();
    assert!(w.shows("9 results"));
}

#[test]
fn a_click_chooses_and_a_double_click_or_go_to_goes() {
    let mut w = Open::finding();
    let view = w.view();
    w.click(FIST);
    assert!(w.is_finding());
    assert_eq!((w.view(), w.selection()), (view, vec![2]), "only chosen");
    // The search field takes over again.
    w.key(Key::ArrowUp);
    w.key(Key::Enter);
    assert_eq!(w.selection(), [3]);

    w.find();
    w.click(FIST);
    w.click("Go to");
    assert_eq!(w.selection(), [4]);

    w.find();
    w.double_click(CHAIR);
    assert!(!w.is_finding());
    assert_eq!(w.selection(), [2]);
    assert_eq!(w.view(), w.framing(&[2]));
}

#[test]
fn an_item_frames_as_in_gtk_and_alt_left_returns() {
    let mut w = Open::new();
    w.key(Key::H);
    let start = (w.view(), w.selection());
    let revision = w.revision();
    w.find();
    w.type_text("red");
    w.key(Key::Enter);
    assert_eq!(w.selection(), [1]);
    assert_eq!(w.view(), w.framing(&[1]));
    assert_eq!(w.h.state().widget.tools.tool(), Tool::Select);

    // Looking on from there keeps where it started.
    w.find();
    w.type_text("Lamp.png");
    w.key(Key::Enter);
    assert_eq!(w.selection(), [3]);
    w.back();
    assert_eq!((w.view(), w.selection()), start);
    assert_eq!(w.revision(), revision, "looking is not an edit");
}

#[test]
fn views_and_nested_sets_are_recalled_and_leave_nothing_to_return_to() {
    let mut w = Open::finding();
    w.type_text("lamp side");
    w.key(Key::Enter);
    assert_eq!(w.view(), ([123., 45.], 2.));
    assert_eq!(w.selection(), [2], "a view keeps the selection");

    w.find();
    w.type_text("faces");
    w.key(Key::Enter);
    assert_eq!(w.selection(), [1]);
    assert_eq!(w.view(), w.framing(&[1]));

    // The folder stands for the sets below it, and not for "People Other".
    w.find();
    w.type_text("folder");
    w.key(Key::Enter);
    assert_eq!(w.selection(), [1, 4]);
    assert_eq!(w.view(), w.framing(&[1, 4]));

    // As in GTK, going to a view or set ends what an item could return to.
    w.find();
    w.type_text("chair");
    w.key(Key::Enter);
    w.find();
    w.type_text("hands");
    w.key(Key::Enter);
    let here = (w.view(), w.selection());
    w.back();
    assert_eq!((w.view(), w.selection()), here);
}

#[test]
fn saving_and_removing_are_each_one_undo_step_with_a_message() {
    let mut w = Open::new();
    let items = w.items();
    let start = w.revision();

    w.find();
    w.name("  Desk  ");
    w.click("Save current view");
    assert!(!w.is_finding());
    assert_eq!(w.revision(), start + 1);
    assert_eq!(w.views(), ["Desk", "Lamp side"]);
    assert!(w.says("View saved   ·   "));
    w.command(Key::Z);
    assert_eq!(w.views(), ["Lamp side"]);
    w.command(Key::Y);
    assert_eq!(w.views(), ["Desk", "Lamp side"]);

    lock(&w.h.state().board).selection = vec![1, 3];
    let start = w.revision();
    w.find();
    w.name("Art/Lamps");
    w.click("Save selection as set (2)");
    assert!(!w.is_finding());
    assert_eq!(w.revision(), start + 1);
    assert!(w.sets().contains(&"Art/Lamps".to_owned()));
    assert!(w.says("Set saved   ·   "));
    assert_eq!(w.selection(), [1, 3]);
    w.find();
    assert!(w.shows("Folder    Art") && w.shows("Set    Art/Lamps"));
    w.key(Key::Escape);
    w.command(Key::Z);
    assert!(!w.sets().contains(&"Art/Lamps".to_owned()));

    // Removing takes the name only, of sets and views alike.
    let start = w.revision();
    w.find();
    w.type_text("hands");
    w.click("Remove");
    assert!(!w.is_finding());
    assert_eq!(w.sets(), ["People Other", "People/Faces"]);
    assert_eq!((w.items(), w.revision()), (items, start + 1));
    assert!(w.says("Saved name removed   ·   "));
    w.command(Key::Z);
    assert_eq!(w.sets().len(), 3);

    w.find();
    w.type_text("desk");
    w.click("Remove");
    assert_eq!(w.views(), ["Lamp side"]);
    w.command(Key::Z);
    assert_eq!(w.views(), ["Desk", "Lamp side"]);
    assert!(!lock(&w.h.state().board).can_undo_ai(), "all by the person");

    // Folders and items have no name to remove.
    w.find();
    w.type_text("folder");
    assert!(w.shows("1 result") && !w.shows("Remove"));
    w.retype("fist");
    assert!(!w.shows("Remove"));
}

#[test]
fn saving_can_be_done_with_the_keyboard_alone() {
    let mut w = Open::finding();
    // To Go to, then the name, then the button that saves the view.
    let focus = |w: &mut Open, label: &str| {
        for _ in 0..8 {
            w.key(Key::Tab);
            if w.h.get_by_label(label).accesskit_node().is_focused() {
                return;
            }
        }
        panic!("Tab does not reach {label}");
    };
    focus(&mut w, "New name");
    w.type_text("By keys");
    // Enter in the name field neither goes nor closes.
    let view = w.view();
    w.key(Key::Enter);
    assert!(w.is_finding());
    assert_eq!(w.view(), view);
    w.h.get_by_label("New name").focus();
    w.h.run();
    focus(&mut w, "Save current view");
    w.key(Key::Enter);
    assert!(!w.is_finding());
    assert_eq!(w.views(), ["By keys", "Lamp side"]);
    assert!(!w.h.state().hidden, "Tab does not hide the controls");
}

#[test]
fn bad_and_taken_names_are_told_in_the_dialog() {
    let mut w = Open::finding();
    let revision = w.revision();
    let long = "x".repeat(161);
    for (name, save, why) in [
        ("", "Save current view", "Enter a name"),
        (
            "Lamp side",
            "Save current view",
            "View already exists: Lamp side",
        ),
        (long.as_str(), "Save current view", "up to 160 characters"),
        (
            "People/Hands",
            "Save selection as set (1)",
            "Set already exists: People/Hands",
        ),
        (
            "People / Hands",
            "Save selection as set (1)",
            "without spaces around /",
        ),
        (
            "a//b",
            "Save selection as set (1)",
            "Use a path like People/Hands",
        ),
    ] {
        w.name(name);
        w.click(save);
        assert!(w.is_finding() && w.says(why), "{name:?}: {why}");
        assert_eq!(w.revision(), revision);
    }
    w.name("Fine");
    assert!(!w.says("Use a path"), "typing clears the complaint");
    w.click("Save current view");
    assert!(!w.is_finding());
    assert_eq!(w.revision(), revision + 1);

    // With nothing selected there is no set to save.
    lock(&w.h.state().board).selection.clear();
    w.find();
    assert!(!w.enabled("Save selection as set (0)"));
}

#[test]
fn an_item_deleted_by_an_ai_is_never_swapped_for_its_neighbor() {
    let mut w = Open::finding();
    w.type_text("note");
    w.key(Key::ArrowDown);
    // Another goes: the choice stays with the chair.
    w.ai(json!([
        {"op": "delete", "id": 1},
        {"op": "note", "x": 0, "y": 900, "text": "a note from the AI"},
    ]));
    assert!(!w.shows(LAMP) && w.shows("Note #6    a note from the AI"));
    assert!(w.shows("3 results"));
    w.key(Key::Enter);
    assert_eq!(w.selection(), [2]);

    // The chosen one goes, in the very frame that Enter arrives.
    w.find();
    w.type_text("note");
    let view = w.view();
    w.ai_unseen(json!([{"op": "delete", "id": 2}]));
    w.key(Key::Enter);
    assert!(w.is_finding(), "nothing to go to");
    assert_eq!(w.view(), view);
    assert!(w.selection().is_empty());
    assert!(w.says("no longer in the list"));
    assert!(!w.shows(CHAIR) && !w.enabled("Go to"));
    // The keys choose again.
    w.key(Key::ArrowDown);
    assert!(!w.says("no longer in the list"));
    w.key(Key::Enter);
    assert_eq!(w.selection(), [4]);
}

#[test]
fn a_click_on_a_row_that_has_moved_takes_what_was_pressed_or_nothing() {
    let mut w = Open::finding();
    w.type_text("note");
    let at = w.h.get_by_label(CHAIR).rect().center();
    w.h.hover_at(at);
    w.h.run();
    w.pointer(at, true);
    w.h.step();
    // The rows move up under the pointer before the release.
    w.ai_unseen(json!([{"op": "delete", "id": 1}]));
    w.h.step();
    w.pointer(at, false);
    w.h.run();
    assert!(w.is_finding());
    w.key(Key::Enter);
    assert_eq!(w.selection(), [2], "not the row that moved in");

    // Two clicks in one place, with another row there for the second.
    let mut w = Open::finding();
    w.type_text("note");
    let view = w.view();
    let at = w.h.get_by_label(CHAIR).rect().center();
    w.click_at(at);
    w.ai_unseen(json!([{"op": "delete", "id": 1}]));
    w.h.step();
    w.click_at(at);
    w.h.run();
    assert!(w.is_finding(), "only chosen");
    assert_eq!(w.view(), view);
}

#[test]
fn saved_names_that_vanish_while_open_are_not_acted_on() {
    let mut w = Open::finding();
    w.type_text("lamp side");
    assert!(w.shows("Remove"));
    let view = w.view();
    let revision = {
        let mut board = lock(&w.h.state().board);
        board.as_ai("ai", |b| b.remove_view("Lamp side")).unwrap();
        board.doc.revision
    };
    w.h.run();
    assert!(w.shows("No matches") && !w.shows("Remove"));
    assert!(!w.enabled("Go to"));
    w.key(Key::Enter);
    assert_eq!((w.view(), w.revision()), (view, revision));

    // A set goes with the last of its items.
    w.retype("hands");
    w.ai(json!([{"op": "delete", "id": 4}]));
    assert!(w.shows("No matches") && !w.enabled("Go to"));
    w.key(Key::Enter);
    assert!(w.is_finding());
    w.retype("");
    assert!(!w.shows("Set    People/Hands") && w.shows("Folder    People"));
}

#[test]
fn a_view_or_selection_changed_by_an_ai_is_not_saved_unasked() {
    let mut w = Open::finding();
    w.name("Mine");
    let revision = w.revision();
    lock(&w.h.state().board).doc.view.center = [900., 900.];
    w.click("Save current view");
    assert!(w.is_finding() && w.says("The view changed"));
    assert_eq!(w.revision(), revision);
    w.click("Save current view");
    assert!(!w.is_finding());
    let saved = lock(&w.h.state().board).doc.navigation.views["Mine"].view();
    assert_eq!(saved.center, [900., 900.]);

    w.find();
    w.name("Picked");
    let revision = w.revision();
    lock(&w.h.state().board).selection = vec![4];
    w.click("Save selection as set (1)");
    assert!(w.is_finding() && w.says("The selection changed"));
    assert_eq!(w.revision(), revision);
    w.click("Save selection as set (1)");
    assert!(!w.is_finding());
    let saved = lock(&w.h.state().board).doc.navigation.groups["Picked"].clone();
    assert_eq!(saved, [4]);
}

#[test]
fn board_shortcuts_stay_out_while_the_dialog_is_up() {
    let mut w = Open::new();
    lock(&w.h.state().board).selection = vec![1, 2];
    w.key(Key::P);
    w.find();
    let before = (w.view(), w.selection(), w.revision(), w.items());
    for key in [
        Key::Delete,
        Key::Backspace,
        Key::F,
        Key::T,
        Key::M,
        Key::G,
        Key::V,
        Key::C,
        Key::PageDown,
        Key::OpenBracket,
        Key::Plus,
        Key::Num1,
    ] {
        w.key(key);
    }
    for key in [Key::A, Key::Z, Key::Y, Key::D, Key::P] {
        w.command(key);
    }
    w.h.event(Event::Copy);
    w.h.run();
    assert!(!w.h.state().clipboard.busy());
    // Also with a button focused, where keys are not typed anywhere.
    w.h.get_by_label("Save current view").focus();
    w.h.run();
    w.key(Key::Delete);
    w.command(Key::A);
    w.command(Key::Z);
    w.back();
    w.key(Key::Tab);
    // The wheel does not reach the board either.
    w.h.hover_at(Pos2::new(20., 300.));
    w.h.event(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0., 3.),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    w.h.run_steps(20);
    assert!(w.is_finding());
    assert_eq!((w.view(), w.selection(), w.revision(), w.items()), before);
    assert_eq!(w.h.state().widget.tools.tool(), Tool::Pen);
    assert!(!w.h.state().hidden && !w.h.state().widget.grid);

    w.key(Key::Escape);
    assert!(!w.is_finding());
    assert_eq!((w.view(), w.selection(), w.revision(), w.items()), before);
    assert_eq!(w.h.state().widget.tools.tool(), Tool::Pen);
    // And afterwards the keys are the board's again.
    w.key(Key::Delete);
    assert_eq!(w.items(), 3);
}

#[test]
fn the_button_opens_it_and_escape_keeps_the_clean_view() {
    let mut w = Open::new();
    w.click("Find");
    assert!(w.is_finding() && w.shows("9 results"));
    w.key(Key::Escape);
    w.key(Key::Tab);
    assert!(w.h.state().hidden);
    w.find();
    w.key(Key::Escape);
    assert!(!w.is_finding() && w.h.state().hidden);
}

#[test]
fn a_note_being_typed_is_finished_first() {
    let mut w = Open::new();
    let items = w.items();
    w.key(Key::N);
    let at = w.placed(100., -200.);
    w.h.hover_at(at);
    w.h.run();
    w.pointer(at, true);
    w.h.step();
    w.pointer(at, false);
    w.h.run();
    assert!(w.h.state().widget.editing());
    w.type_text("half");
    w.command(Key::F);
    assert!(!w.is_finding() && w.h.state().widget.editing());
    assert!(w.shows("Finish the current edit before navigating"));
    w.type_text(" done");
    assert_eq!(w.items(), items, "still being typed");

    // The button is a press outside the note, which saves it.
    w.click("Find");
    assert!(w.is_finding() && !w.h.state().widget.editing());
    assert_eq!(w.items(), items + 1);
    assert!(w.shows("Note #6    half done"));
}

#[test]
fn a_crop_is_kept_and_has_to_be_finished_first() {
    let mut w = Open::new();
    lock(&w.h.state().board).selection = vec![3];
    w.key(Key::C);
    assert_eq!(w.h.state().widget.tools.tool(), Tool::Crop);
    w.command(Key::F);
    assert!(!w.is_finding());
    w.click("Find");
    assert!(!w.is_finding());
    assert!(w.shows("Finish the current edit before navigating"));
    assert_eq!(w.h.state().widget.tools.tool(), Tool::Crop);
}

#[test]
fn it_does_not_open_during_a_drag_or_while_the_board_is_left() {
    let mut w = Open::new();
    let at = w.placed(100., 50.);
    w.h.hover_at(at);
    w.h.run();
    w.pointer(at, true);
    w.h.hover_at(at + vec2(30., 20.));
    w.h.run();
    w.command(Key::F);
    assert!(!w.is_finding() && w.h.state().widget.busy());
    w.pointer(at + vec2(30., 20.), false);
    w.h.run();
    assert!(!w.is_finding(), "and not later either");

    // Closing takes the dialog down, and it stays down.
    w.find();
    let root = w.h.input_mut().viewports.get_mut(&ViewportId::ROOT);
    root.unwrap().events.push(ViewportEvent::Close);
    w.h.step();
    assert!(!w.is_finding());
    w.h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    w.h.step();
    assert!(!w.is_finding());
}

#[test]
fn another_board_takes_nothing_of_the_first_one_with_it() {
    let mut w = Open::new();
    w.find();
    w.type_text("red");
    w.key(Key::Enter);
    w.find();
    let other = tempfile::tempdir().unwrap();
    w.h.state_mut().open(other.path().to_owned());
    let next = refdesk_engine::platform::canonical(other.path()).unwrap();
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while lock(&w.h.state().board).root != next {
        assert!(std::time::Instant::now() < limit, "never opened");
        std::thread::sleep(std::time::Duration::from_millis(1));
        w.h.step();
    }
    w.h.run();
    assert!(!w.is_finding());
    let view = w.view();
    w.back();
    assert_eq!(w.view(), view, "no return to a place on the other board");
}

#[test]
fn thousands_of_items_are_quick_and_the_window_stays_idle() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = Board::open(dir.path().to_owned()).unwrap();
    board
        .change(|items| {
            items.extend((1..=5000_u32).map(|n| {
                let x = f64::from(n % 100) * 220.;
                let mut item = note(u64::from(n), &format!("sketch number {n}"), x);
                item.bounds[1] = f64::from(n / 100) * 120.;
                item
            }));
            Ok(())
        })
        .unwrap();
    let mut w = Open::of(board, dir);
    let frame = |w: &mut Open| {
        let start = std::time::Instant::now();
        for _ in 0..100 {
            w.h.step();
        }
        start.elapsed() / 100
    };
    let closed = frame(&mut w);
    let start = std::time::Instant::now();
    w.h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    w.h.step();
    let opening = start.elapsed();
    w.h.run();
    let open = frame(&mut w);
    let start = std::time::Instant::now();
    w.h.event(Event::Text("sketch".into()));
    w.h.step();
    let typing = start.elapsed();
    w.h.run();
    println!(
        "5000 items: a frame takes {open:?} with Find up and {closed:?} without; \
         opening {opening:?}, a letter typed {typing:?}"
    );
    assert!(w.shows("5000 results"));
    let drawn = |w: &Open| w.h.query_all_by_label_contains("sketch number").count();
    assert!(drawn(&w) < 20, "only the rows in sight: {}", drawn(&w));

    // Nothing happens, so nothing asks to be drawn again.
    let delay = w.h.output().viewport_output[&ViewportId::ROOT].repaint_delay;
    assert_eq!(delay, std::time::Duration::MAX);

    // The choice stays in sight as it moves, both ways.
    for _ in 0..40 {
        w.h.key_press(Key::ArrowDown);
    }
    w.h.run();
    let row = |w: &Open, n: u32| {
        let label = format!("Note #{n}    sketch number {n}");
        w.h.query_by_label(&label).map(|node| node.rect())
    };
    let bottom = row(&w, 41).expect("scrolled to the choice");
    let save = w.h.get_by_label("Go to").rect();
    assert!(bottom.bottom() <= save.top(), "{bottom:?} {save:?}");
    for _ in 0..39 {
        w.h.key_press(Key::ArrowUp);
    }
    w.h.run();
    assert!(row(&w, 2).is_some());

    // Opening again starts at the top.
    for _ in 0..40 {
        w.h.key_press(Key::ArrowDown);
    }
    w.h.run();
    w.key(Key::Escape);
    w.find();
    assert!(row(&w, 1).is_some() && row(&w, 41).is_none());

    w.retype("number 4999");
    assert!(w.shows("1 result"));
    w.key(Key::Enter);
    assert_eq!(w.selection(), [4999]);
}
