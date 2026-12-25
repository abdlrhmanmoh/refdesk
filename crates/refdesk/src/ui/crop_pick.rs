//! The crop tool and the color picker in the whole window, on a real board with
//! a real picture.

use super::tests::app;
use super::*;
use egui::{Key, Modifiers, PointerButton, Pos2, ViewportId, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use refdesk_core::{BG, Rect, Shape};
use refdesk_mcp::{Agent, Host, Stop};
use serde_json::{Value, json};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

type Window = Harness<'static, BoardApp>;

/// The picture's quarters: top left, top right, bottom left, bottom right.
const COLORS_OF_FILE: [[u8; 3]; 4] = [[200, 0, 0], [0, 200, 0], [0, 0, 200], [90, 90, 90]];
const RED: &str = "#c80000";
const GREEN: &str = "#00c800";
const BLUE: &str = "#0000c8";
const GRAY: &str = "#5a5a5a";
const NOTE: &str = "#ffe4a1";
/// Where the picture, 400 by 200, is on the board.
const PICTURE: Rect = [-200., -100., 400., 200.];

fn file() -> Vec<u8> {
    let image = image::RgbaImage::from_fn(40, 20, |x, y| {
        let [r, g, b] = COLORS_OF_FILE[usize::from(x >= 20) + 2 * usize::from(y >= 10)];
        image::Rgba([r, g, b, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// The picture as item 1, selected, and a note as item 2 below it.
fn board() -> (Board, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut board = Board::open(dir.path().to_owned()).unwrap();
    let mut items = assets::import_bytes(&board.storage, "four.png", &file(), Some(400.)).unwrap();
    items[0].bounds = PICTURE;
    let note = Shape::Note {
        text: "a".into(),
        min_height: None,
    };
    items.push(Item::new(0, note, [-100., 150., 200., 60.], NOTE, 16.));
    board.apply_edit(Edit::Add(items)).unwrap();
    board.selection = vec![1];
    board.doc.view = View {
        center: [0., 0.],
        zoom: 1.,
    };
    (board, dir)
}

struct Open {
    h: Window,
    dir: tempfile::TempDir,
}

impl Open {
    fn new() -> Self {
        Self::of(|_| {})
    }

    fn of(change: impl FnOnce(&mut Item)) -> Self {
        let (mut board, dir) = board();
        board
            .change(|items| {
                change(&mut items[0]);
                Ok(())
            })
            .unwrap();
        let h = app(board, &dir.path().join("live.sock"));
        Self { h, dir }
    }

    /// Run the frames that follow. A message on screen may ask for more than
    /// `run` allows, so this does not insist that they stop.
    fn settle(&mut self) {
        let _ = self.h.try_run();
    }

    fn at(&self, x: f64, y: f64) -> Pos2 {
        let view = lock(&self.h.state().board).doc.view;
        let c = self.h.state().widget.rect().center();
        pos2(
            c.x + ((x - view.center[0]) * view.zoom) as f32,
            c.y + ((y - view.center[1]) * view.zoom) as f32,
        )
    }

    fn mouse(&self, at: Pos2, pressed: bool) {
        self.h.event(egui::Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }

    fn drag(&mut self, from: [f64; 2], by: egui::Vec2) {
        let from = self.at(from[0], from[1]);
        self.h.hover_at(from);
        self.settle();
        self.mouse(from, true);
        self.h.hover_at(from + by * 0.5);
        self.h.hover_at(from + by);
        self.mouse(from + by, false);
        self.settle();
    }

    fn click(&mut self, x: f64, y: f64) {
        self.drag([x, y], vec2(0., 0.));
    }

    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.settle();
    }

    fn button(&mut self, label: &str) {
        self.settle();
        self.h.get_by_label(label).click();
        self.settle();
    }

    fn until(&mut self, what: &str, done: impl Fn(&BoardApp) -> bool) {
        let limit = Instant::now() + Duration::from_secs(20);
        while !done(self.h.state()) {
            assert!(Instant::now() < limit, "never happened: {what}");
            std::thread::sleep(Duration::from_millis(1));
            self.h.step();
        }
    }

    /// Click with the picker and wait for what is read.
    fn pick(&mut self, x: f64, y: f64) -> String {
        if self.tool() != Tool::Picker {
            self.key(Key::I);
        }
        self.click(x, y);
        self.until("the color", |app| !app.eyedropper.busy());
        self.h.step();
        self.color()
    }

    fn tool(&self) -> Tool {
        self.h.state().widget.tools.tool()
    }

    fn color(&self) -> String {
        self.h.state().widget.tools.color.clone()
    }

    fn shows(&self, label: &str) -> bool {
        self.h.query_all_by_label(label).next().is_some()
    }

    fn revision(&self) -> u64 {
        lock(&self.h.state().board).doc.revision
    }

    fn picture(&self) -> Item {
        lock(&self.h.state().board).get(1).unwrap().clone()
    }

    fn idle(&self) -> bool {
        self.h.output().viewport_output[&ViewportId::ROOT].repaint_delay == Duration::MAX
    }

    /// An AI's edit, made while frames go on.
    fn ai(&mut self, op: Value) {
        let agent = Agent {
            name: "ai".into(),
            id: "ai".into(),
            folder: None,
        };
        let host = self.h.state().host.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let reply = host.call(&agent, "board_edit", json!({"ops": [op]}), &Stop::default());
            let _ = tx.send(reply.map(|r| r.text).map_err(|e| e.to_string()));
        });
        let limit = Instant::now() + Duration::from_secs(20);
        let reply = loop {
            self.h.step();
            if let Ok(reply) = rx.try_recv() {
                break reply;
            }
            assert!(Instant::now() < limit, "the edit was not answered");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert!(reply.is_ok(), "{reply:?}");
        self.settle();
    }
}

fn near(a: Rect, b: Rect) {
    assert!(
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3),
        "{a:?} is not {b:?}"
    );
}

#[test]
fn c_drag_and_enter_crop_in_one_step_that_undo_takes_back() {
    let mut w = Open::new();
    let revision = w.revision();
    w.key(Key::C);
    assert_eq!(w.tool(), Tool::Crop);
    w.drag([200., 0.], vec2(-200., 0.));
    w.drag([0., 100.], vec2(0., -100.));
    assert_eq!(w.revision(), revision, "not applied yet");
    w.key(Key::Enter);
    assert_eq!(w.revision(), revision + 1);
    near(w.picture().bounds, [-200., -100., 200., 100.]);
    assert_eq!(w.tool(), Tool::Select);
    // The file is as it was.
    let storage = lock(&w.h.state().board).storage.clone();
    let picture = w.picture();
    let (kind, key) = picture.asset().unwrap();
    assert_eq!(storage.bytes(kind, key).unwrap(), file());
    w.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    w.settle();
    near(w.picture().bounds, PICTURE);
}

#[test]
fn escape_cancels_and_an_unchanged_crop_is_no_step() {
    let mut w = Open::new();
    let revision = w.revision();
    w.key(Key::C);
    w.drag([200., 0.], vec2(-100., 0.));
    w.key(Key::Escape);
    assert_eq!(w.tool(), Tool::Select);
    assert_eq!(lock(&w.h.state().board).selection, [1]);
    w.key(Key::C);
    w.key(Key::Enter);
    w.key(Key::C);
    w.click(-300., 0.);
    assert_eq!(w.tool(), Tool::Select);
    assert_eq!(w.revision(), revision);
    near(w.picture().bounds, PICTURE);
}

#[test]
fn the_toolbar_and_the_menu_start_a_crop() {
    let mut w = Open::new();
    w.button("Crop");
    assert_eq!(w.tool(), Tool::Crop);
    w.button("Crop");
    assert_eq!(w.tool(), Tool::Select);
    // Enter after the button applies, and does not press it again.
    w.button("Crop");
    w.drag([200., 0.], vec2(-100., 0.));
    w.key(Key::Enter);
    assert_eq!(w.tool(), Tool::Select);
    near(w.picture().bounds, [-200., -100., 300., 200.]);
    w.button("Edit");
    w.button("Crop C");
    assert_eq!(w.tool(), Tool::Crop);
    assert!(!w.shows("Crop C"), "the menu has closed");
    // No menu over a crop.
    let at = w.at(0., 0.);
    for pressed in [true, false] {
        w.h.event(egui::Event::PointerButton {
            pos: at,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    w.settle();
    assert!(!w.shows("Delete Del"));
    assert_eq!(w.tool(), Tool::Crop);

    // Only one picture can be cropped.
    lock(&w.h.state().board).selection = vec![1, 2];
    w.key(Key::Escape);
    lock(&w.h.state().board).selection = vec![1, 2];
    w.button("Edit");
    assert!(!w.shows("Crop C"));
}

#[test]
fn without_a_picture_selected_c_crops_the_one_that_is_clicked() {
    let mut w = Open::new();
    lock(&w.h.state().board).selection = vec![2];
    w.key(Key::C);
    assert!(w.shows("Click a picture to crop"));
    // Not the board or the note.
    w.click(300., -200.);
    w.click(0., 180.);
    assert!(w.shows("Click a picture to crop"));
    w.click(-100., -50.);
    assert!(w.shows("Drag the edges · Enter to crop · Esc to cancel"));
    w.drag([200., 0.], vec2(-200., 0.));
    w.key(Key::Enter);
    let board = lock(&w.h.state().board);
    assert_eq!(board.doc.items[0].bounds, [-200., -100., 200., 200.]);
    assert_eq!(board.selection, [1]);
    drop(board);
    assert_eq!(w.tool(), Tool::Select);
}

#[test]
fn escape_or_c_again_leaves_a_crop_without_a_picture() {
    for key in [Key::Escape, Key::C, Key::V] {
        let mut w = Open::new();
        lock(&w.h.state().board).selection.clear();
        w.key(Key::C);
        assert_eq!(w.tool(), Tool::Crop);
        w.key(key);
        assert_eq!(w.tool(), Tool::Select);
    }
}

#[test]
fn an_ai_edit_during_a_crop_is_kept_and_the_crop_applies_on_top() {
    let mut w = Open::new();
    w.key(Key::C);
    w.drag([200., 0.], vec2(-200., 0.));
    w.ai(json!({"op": "rotate", "id": 1}));
    assert_eq!(w.tool(), Tool::Crop);
    let turned = w.picture();
    let revision = w.revision();
    w.key(Key::Enter);
    assert_eq!(w.revision(), revision + 1);
    // The half that was on the right is now at the bottom.
    let [x, y, width, height] = turned.bounds;
    near(w.picture().bounds, [x, y, width, height / 2.]);
    // The person's step is taken back, and the AI's stays.
    w.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    w.settle();
    assert_eq!(w.picture(), turned);
}

#[test]
fn an_ai_deleting_the_picture_ends_the_crop_quietly() {
    let mut w = Open::new();
    w.key(Key::C);
    let from = w.at(200., 0.);
    w.h.hover_at(from);
    w.mouse(from, true);
    w.h.hover_at(from - vec2(100., 0.));
    w.settle();
    w.ai(json!({"op": "delete", "id": 1}));
    let revision = w.revision();
    assert_eq!(w.tool(), Tool::Select);
    w.mouse(from - vec2(100., 0.), false);
    w.key(Key::Enter);
    assert_eq!(w.revision(), revision);
    assert_eq!(w.h.state().error, None);
}

#[test]
fn leaving_the_board_applies_the_crop_that_is_shown() {
    let mut w = Open::new();
    let revision = w.revision();
    w.key(Key::C);
    w.drag([200., 0.], vec2(-200., 0.));
    w.h.state_mut().start_leaving(Leaving::Close);
    assert_eq!(w.tool(), Tool::Select);
    assert_eq!(w.revision(), revision + 1);
    w.until("the save", |app| !lock(&app.board).save_pending());
    let file = std::fs::read(w.dir.path().join("board.json")).unwrap();
    let doc: Value = serde_json::from_slice(&file).unwrap();
    assert_eq!(doc["items"][0]["crop"], json!([0., 0., 0.5, 1.]));
}

#[test]
fn opening_another_board_ends_the_crop_on_the_one_left() {
    let mut w = Open::new();
    w.key(Key::C);
    let (other, _other_dir) = board();
    w.h.state_mut()
        .start_leaving(Leaving::Open(Box::new(other), None));
    w.until("the other board", |app| app.leaving.is_none());
    w.settle();
    assert_eq!(w.tool(), Tool::Select);
    near(w.picture().bounds, PICTURE);
}

#[test]
fn the_picker_takes_the_original_color_and_returns_to_the_arrow() {
    let mut w = Open::new();
    w.key(Key::A);
    // Grayscale and zoom are only how the board is shown.
    w.h.key_press_modifiers(Modifiers::SHIFT, Key::G);
    w.settle();
    lock(&w.h.state().board).doc.view.zoom = 0.1;
    w.settle();
    let revision = w.revision();
    w.key(Key::I);
    assert_eq!(w.tool(), Tool::Picker);
    let copied = Arc::new(Mutex::new(None));
    let system = copied.clone();
    w.h.state_mut().put = Arc::new(move |out| {
        *lock(&system) = Some(out.clone());
        Ok(out)
    });
    assert_eq!(w.pick(100., -50.), GREEN);
    w.until("the copy", |app| !app.clipboard.putting());
    w.h.step();
    assert!(w.shows(&format!("{GREEN} copied")));
    assert!(matches!(&*lock(&copied), Some(clipboard::Out::Text(text)) if text == GREEN));
    assert_eq!(w.tool(), Tool::Arrow);
    assert_eq!(w.revision(), revision);
}

#[test]
fn the_picker_follows_crop_turns_mirror_and_rotation() {
    let mut w = Open::new();
    for (x, y, color) in [(-100., -50., RED), (-100., 50., BLUE), (100., 50., GRAY)] {
        assert_eq!(w.pick(x, y), color, "at {x} {y}");
    }
    // Only the right half of the file, green above gray, in the same place.
    let cropped = |i: &mut Item| i.picture_mut().unwrap().crop = Some([0.5, 0., 0.5, 1.]);
    let mut w = Open::of(cropped);
    assert_eq!(w.pick(-100., -50.), GREEN);
    assert_eq!(w.pick(100., 50.), GRAY);
    // A quarter turn clockwise: blue, red, over gray, green.
    let mut w = Open::of(|i| i.picture_mut().unwrap().turns = 1);
    assert_eq!(w.pick(-100., -50.), BLUE);
    assert_eq!(w.pick(100., 50.), GREEN);
    let mut w = Open::of(|i| i.picture_mut().unwrap().mirror = true);
    assert_eq!(w.pick(-100., -50.), GREEN);
    // Turned about its centre, the top left quarter is at the top right.
    let mut w = Open::of(|i| i.rot = 90.);
    assert_eq!(w.pick(50., -100.), RED);
    assert_eq!(w.pick(-50., 100.), GRAY);
}

#[test]
fn notes_and_the_empty_board_have_colors_too() {
    let mut w = Open::new();
    assert_eq!(w.pick(0., 180.), NOTE);
    assert_eq!(w.tool(), Tool::Pen, "the drawing tool by default");
    assert_eq!(w.pick(300., 0.), BG);
}

#[test]
fn a_picture_that_cannot_be_read_says_so_and_keeps_the_picker() {
    let mut w = Open::of(|i| {
        if let Shape::Image(p) = &mut i.shape {
            p.asset = "gone.png".into();
        }
    });
    let color = w.color();
    assert_eq!(w.pick(0., 0.), color);
    assert!(w.shows("There is no colour to pick here"));
    assert_eq!(w.tool(), Tool::Picker);
}

#[test]
fn only_the_last_pick_counts() {
    let mut w = Open::new();
    w.key(Key::I);
    let at = w.at(-100., -50.);
    w.h.hover_at(at);
    w.settle();
    // The read starts, and is not looked at while the button is down.
    w.mouse(at, true);
    w.h.step();
    // Let go and click again within one frame, so that the second click is
    // taken in before what was read.
    let next = w.at(100., -50.);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let events = [button(at, false), button(next, true)];
    w.h.input_mut().events.extend(events);
    w.h.step();
    w.mouse(next, false);
    w.until("the color", |app| !app.eyedropper.busy());
    w.settle();
    assert_eq!(w.color(), GREEN);
}

#[test]
fn a_color_read_for_another_board_or_after_another_choice_is_dropped() {
    for other_board in [true, false] {
        let mut w = Open::new();
        w.key(Key::I);
        let at = w.at(-100., -50.);
        w.h.hover_at(at);
        w.settle();
        // The read starts, and is not looked at while the button is down.
        w.mouse(at, true);
        w.h.step();
        assert!(w.h.state().eyedropper.busy());
        if other_board {
            let (other, dir) = board();
            let ctx = w.h.ctx.clone();
            w.h.state_mut().show(&ctx, Box::new(other), None);
            w.dir = dir;
        } else {
            w.h.state_mut().widget.tools.color = "#8ae0b4".into();
        }
        let expected = w.color();
        w.mouse(at, false);
        w.until("the color", |app| !app.eyedropper.busy());
        w.settle();
        assert_eq!(w.color(), expected, "other board: {other_board}");
        assert!(!w.h.state().clipboard.putting());
    }
}

#[test]
fn a_toast_goes_away_and_the_window_is_idle_again() {
    let mut w = Open::new();
    lock(&w.h.state().board).selection.clear();
    w.h.key_press(Key::T);
    w.h.step();
    w.h.step();
    let toast = "Select an image first";
    assert!(w.shows(toast));
    // It asks for the frame that takes it away.
    let delay = w.h.output().viewport_output[&ViewportId::ROOT].repaint_delay;
    assert!(delay <= Duration::from_secs_f64(2.4), "{delay:?}");
    // Frames of a quarter second each.
    w.h.run_steps(6);
    assert!(w.shows(toast), "1.5 s is too soon");
    w.h.run_steps(6);
    assert!(!w.shows(toast));
    w.h.run();
    assert!(w.idle());
}
