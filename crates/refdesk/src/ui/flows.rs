//! What the window does while disk work is under way, and when it fails. Work
//! is held back by gates and waited for by its result, never by the clock.

use super::tests::{app, board};
use super::*;
use egui::{ViewportCommand, ViewportEvent, ViewportId, pos2};
use egui_kittest::{Harness, kittest::Queryable};
use refdesk_core::Shape;
use refdesk_mcp::{Agent, Host, Stop};
use serde_json::{Value, json};
use std::{
    fs,
    sync::{atomic::AtomicUsize, mpsc},
    thread,
    time::{Duration, Instant},
};

type Window = Harness<'static, BoardApp>;

/// Long enough that only a hang gets there.
const PATIENCE: Duration = Duration::from_secs(20);

struct Open {
    h: Window,
    dir: tempfile::TempDir,
    /// Every command the window has sent.
    sent: Vec<ViewportCommand>,
}

impl Open {
    fn new() -> Self {
        let (board, dir) = board();
        Self::of(board, dir)
    }

    fn of(board: Board, dir: tempfile::TempDir) -> Self {
        let socket = dir.path().join("live.sock");
        Self {
            h: app(board, &socket),
            dir,
            sent: Vec::new(),
        }
    }

    fn step(&mut self) {
        self.h.step();
        let root = &self.h.output().viewport_output[&ViewportId::ROOT];
        self.sent.extend(root.commands.iter().cloned());
    }

    /// Run frames until `done`.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let limit = Instant::now() + PATIENCE;
        loop {
            self.step();
            if done(self) {
                return;
            }
            assert!(Instant::now() < limit, "never happened: {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn shows(&self, part: &str) -> bool {
        self.h.query_all_by_label_contains(part).next().is_some()
    }

    fn click(&mut self, label: &str) {
        // A window that has just appeared is still finding its place.
        self.h.run();
        self.h.get_by_label(label).click();
        self.step();
        self.step();
    }

    fn press(&mut self, key: egui::Key) {
        self.h.key_press(key);
        self.step();
    }

    /// Delete item `id` as the person does.
    fn delete(&mut self, id: u64) {
        lock(&self.h.state().board).selection = vec![id];
        self.press(egui::Key::Delete);
    }

    fn ask_to_close(&mut self) {
        let root = self.h.input_mut().viewports.get_mut(&ViewportId::ROOT);
        root.unwrap().events.push(ViewportEvent::Close);
        self.sent.clear();
        self.step();
    }

    fn told_to_close(&self) -> bool {
        self.sent.contains(&ViewportCommand::Close)
    }

    fn held_open(&self) -> bool {
        self.sent.contains(&ViewportCommand::CancelClose)
    }

    /// Items in `board.json` on disk.
    fn on_disk(&self) -> usize {
        items_in(&self.dir.path().join("board.json"))
    }

    fn settled(&mut self) {
        self.until("the save", |w| !lock(&w.h.state().board).save_pending());
    }

    /// Hold the save thread until the sender is used.
    fn stall_saves(&self) -> mpsc::Sender<()> {
        let (go, wait) = mpsc::channel::<()>();
        lock(&self.h.state().board).after_save(move |_| {
            let _ = wait.recv_timeout(PATIENCE);
        });
        go
    }

    /// Another program replaces `board.json`; the returned call puts ours back.
    fn change_outside(&self) -> impl FnOnce() + use<> {
        let file = self.dir.path().join("board.json");
        let kept = self.dir.path().join("kept.json");
        fs::rename(&file, &kept).unwrap();
        fs::write(&file, b"someone else's").unwrap();
        move || fs::rename(kept, file).unwrap()
    }

    /// The next dialog answers with `path`.
    fn choose_file(&mut self, path: PathBuf) {
        self.h.state_mut().pick = Box::new(move |_| {
            let path = path.clone();
            Box::pin(async move { vec![path] })
        });
    }
}

fn items_in(file: &Path) -> usize {
    let doc: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    doc["items"].as_array().unwrap().len()
}

#[test]
fn frames_run_while_a_save_is_held_and_the_edit_reaches_disk_after() {
    let mut w = Open::new();
    let go = w.stall_saves();
    w.delete(1);
    for _ in 0..5 {
        w.step();
    }
    w.delete(2);
    assert_eq!(lock(&w.h.state().board).doc.items.len(), 1);
    assert_eq!(w.on_disk(), 3);
    go.send(()).unwrap();
    w.settled();
    assert_eq!(w.on_disk(), 1);
    assert_eq!(w.h.state().failed, None);
}

#[test]
fn a_failed_save_stays_until_one_succeeds() {
    let mut w = Open::new();
    let put_back = w.change_outside();
    w.delete(1);
    w.until("the failure", |w| w.shows("Not saved:"));
    assert!(w.shows("another program changed"));
    // Still there after trying again, which fails the same way.
    w.click("Try again");
    w.settled();
    w.step();
    assert!(w.shows("Not saved:"));
    // An edit goes on being made and does not hide it.
    w.delete(2);
    w.settled();
    w.step();
    assert!(w.shows("Not saved:"));

    // The copy has everything and replaces nothing.
    let taken = w.dir.path().join("taken.refdesk");
    fs::write(&taken, b"mine").unwrap();
    w.choose_file(taken.clone());
    w.click("Save a copy…");
    w.until("the refusal", |w| w.shows("already exists"));
    assert_eq!(fs::read(&taken).unwrap(), b"mine");
    let copy = w.dir.path().join("rescued");
    w.choose_file(copy.clone());
    w.click("Save a copy…");
    w.until("the copy", |w| w.shows("A copy with these changes is at"));
    let copy = copy.with_extension("refdesk");
    assert_eq!(Board::open_read_only(&copy).unwrap().doc.items.len(), 1);
    assert!(w.shows("Not saved:"), "the board itself is still not saved");

    put_back();
    w.click("Try again");
    w.until("the success", |w| !w.shows("Not saved:"));
    assert_eq!(w.on_disk(), 1);
}

#[test]
fn closing_waits_for_the_save() {
    let mut w = Open::new();
    let go = w.stall_saves();
    w.delete(1);
    w.ask_to_close();
    assert!(w.held_open() && !w.told_to_close());
    for _ in 0..5 {
        w.step();
    }
    assert!(w.shows("Saving before closing"));
    // Asking again does not get round it.
    w.ask_to_close();
    assert!(w.held_open() && !w.told_to_close());
    go.send(()).unwrap();
    w.until("the close", Open::told_to_close);
    assert_eq!(w.on_disk(), 2);
}

#[test]
fn closing_stops_on_a_failed_save() {
    let mut w = Open::new();
    let _ = w.change_outside();
    w.delete(1);
    w.ask_to_close();
    assert!(w.held_open());
    w.until("the question", |w| w.shows("Not saved:"));
    assert!(!w.told_to_close());
    w.click("Keep the window open");
    w.h.run();
    assert!(!w.shows("Close without saving"));
    assert!(w.shows("Not saved:"), "the panel is still there");

    w.ask_to_close();
    w.settled();
    w.step();
    assert!(!w.told_to_close());
    w.click("Close without saving");
    assert!(w.told_to_close());
    // And the window obeys its own request.
    w.ask_to_close();
    assert!(!w.held_open());
}

#[test]
fn a_view_is_saved_on_close_and_not_when_a_pan_ends() {
    let mut w = Open::new();
    let file = w.dir.path().join("board.json");
    let before = fs::read(&file).unwrap();
    // Nothing done: nothing to wait for and nothing to write.
    w.ask_to_close();
    assert!(!w.held_open());
    assert_eq!(fs::read(&file).unwrap(), before);
    w.h.state_mut().may_close = false;
    w.h.state().refuse.store(false, Ordering::SeqCst);

    w.h.hover_at(pos2(30., 500.));
    w.step();
    // The middle button pans; the left one now selects with a box.
    let middle = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    w.h.event(middle(pos2(30., 500.), true));
    w.h.hover_at(pos2(90., 500.));
    w.h.event(middle(pos2(90., 500.), false));
    w.step();
    let center = lock(&w.h.state().board).doc.view.center;
    assert_ne!(center, [0., 0.], "it was a pan");
    assert!(!lock(&w.h.state().board).save_pending());
    assert_eq!(fs::read(&file).unwrap(), before);

    w.ask_to_close();
    w.until("the close", Open::told_to_close);
    let doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(doc["view"]["center"], json!(center));
}

/// A tool call by an AI of its own, on a thread of its own. An AI makes one
/// call at a time, so calls that must overlap come from different ones.
fn call(w: &Open, tool: &'static str, args: Value) -> mpsc::Receiver<Vec<String>> {
    static AGENTS: AtomicUsize = AtomicUsize::new(0);
    let id = format!("ai {}", AGENTS.fetch_add(1, Ordering::SeqCst));
    let agent = Agent {
        name: id.clone(),
        id,
        folder: None,
    };
    let host = w.h.state().host.clone();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let reply = match host.call(&agent, tool, args, &Stop::default()) {
            Ok(reply) => reply.text,
            Err(e) => vec![format!("error: {e}")],
        };
        let _ = tx.send(reply);
    });
    rx
}

fn answer(rx: &mpsc::Receiver<Vec<String>>) -> Vec<String> {
    rx.recv_timeout(PATIENCE).expect("no answer")
}

fn count(w: &Open) -> u64 {
    let read = answer(&call(w, "board_read", json!({"limit": 0})));
    serde_json::from_str::<Value>(&read[0]).unwrap()["total"]
        .as_u64()
        .unwrap()
}

fn note_op() -> Value {
    json!({"ops": [{"op": "note", "x": 0, "y": 0, "text": "from an AI"}]})
}

#[test]
fn an_edit_over_mcp_answers_once_it_is_on_disk() {
    let mut w = Open::new();
    let go = w.stall_saves();
    let edit = call(&w, "board_edit", note_op());
    // The edit is on the board and reads go on while its save is held.
    let limit = Instant::now() + PATIENCE;
    while count(&w) != 4 {
        assert!(Instant::now() < limit);
        w.step();
    }
    assert_eq!(edit.try_recv(), Err(mpsc::TryRecvError::Empty));
    assert_eq!(w.on_disk(), 3);
    go.send(()).unwrap();
    let reply = answer(&edit);
    assert!(!reply[0].contains("saved"), "{reply:?}");
    assert_eq!(w.on_disk(), 4);

    let _ = w.change_outside();
    let reply = answer(&call(&w, "board_edit", note_op()));
    let first: Value = serde_json::from_str(&reply[0]).unwrap();
    assert_eq!(first["saved"], false, "{reply:?}");
    assert!(first["revision"].is_u64());
    assert!(reply[1].contains("NOT saved"), "{reply:?}");
    w.until("the person hears", |w| w.shows("Not saved:"));

    // While the window is leaving, an edit would be lost.
    w.ask_to_close();
    w.settled();
    let reply = answer(&call(&w, "board_edit", note_op()));
    assert!(reply[0].contains("nothing was changed"), "{reply:?}");
    assert_eq!(count(&w), 5);
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err("read from its path".into())
    }
}

/// Lets one held call through for each `send`, and all when dropped.
fn gate() -> (mpsc::Sender<()>, impl Fn() + Send + Sync + 'static) {
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    (go, move || {
        let _ = lock(&wait).recv_timeout(PATIENCE);
    })
}

impl Open {
    /// Small pictures, and for a name ending in `.txt` something that is none.
    fn files(&self, names: &[&str]) -> Vec<PathBuf> {
        let write = |name: &&str| {
            let path = self.dir.path().join(name);
            if name.ends_with(".txt") {
                fs::write(&path, "no picture").unwrap();
            } else {
                image::RgbaImage::new(8, 6).save(&path).unwrap();
            }
            path
        };
        names.iter().map(write).collect()
    }

    fn drop_files(&mut self, files: Vec<PathBuf>) {
        let dropped = &mut self.h.input_mut().dropped_files;
        for file in files {
            dropped.push(Arc::new(Dropped(file)));
        }
        self.step();
    }

    fn hold_imports(&mut self) -> mpsc::Sender<()> {
        let (go, held) = gate();
        self.h.state_mut().importer = Arc::new(move |storage, path| {
            held();
            assets::import(storage, path, None)
        });
        go
    }

    fn items(&self) -> usize {
        lock(&self.h.state().board).doc.items.len()
    }

    fn root(&self) -> PathBuf {
        lock(&self.h.state().board).root.clone()
    }

    fn idle(&mut self) {
        self.until("the files", |w| {
            let app = w.h.state();
            app.adding.is_none() && app.queued.is_empty()
        });
        self.settled();
    }

    /// Stored pictures of the first board.
    fn stored(&self) -> usize {
        fs::read_dir(self.dir.path().join("images"))
            .unwrap()
            .count()
    }
}

/// An empty folder board to switch to.
fn other() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    Board::open(dir.path().to_owned()).unwrap().save().unwrap();
    dir
}

#[test]
fn a_batch_is_read_away_from_the_window_and_added_as_one_step() {
    let mut w = Open::new();
    let go = w.hold_imports();
    let files = w.files(&["a.png", "bad.txt", "c.png"]);
    w.drop_files(files);
    for _ in 0..5 {
        w.step();
    }
    assert!(w.shows("Adding 1 of 3…"));
    assert_eq!(w.items(), 3);
    // Reads of the board go on meanwhile.
    assert_eq!(count(&w), 3);
    go.send(()).unwrap();
    w.until("progress", |w| w.shows("Adding 2 of 3…"));
    // A second batch waits its turn.
    let more = w.files(&["d.png"]);
    w.drop_files(more);
    w.step();
    assert!(w.shows("then 1 more…"));
    drop(go);
    w.idle();
    assert_eq!(w.items(), 6);
    assert_eq!(w.on_disk(), 6);
    assert!(w.shows("Not added: bad.txt (Refdesk cannot open this kind of file)"));
    let undo = |w: &mut Open| {
        lock(&w.h.state().board).history(false).unwrap();
        w.items()
    };
    assert_eq!(undo(&mut w), 5, "the second batch");
    assert_eq!(undo(&mut w), 3, "the whole first batch at once");
    w.click("Dismiss");
    w.h.run();
    assert!(!w.shows("Not added"));
}

#[test]
fn another_board_takes_nothing_that_was_meant_for_this_one() {
    let mut w = Open::new();
    let next = other();
    let go = w.hold_imports();
    let first = w.files(&["a.png", "b.png"]);
    w.drop_files(first);
    let second = w.files(&["c.png"]);
    w.drop_files(second);
    go.send(()).unwrap();
    w.until("the first file", |w| w.shows("Adding 2 of 2"));
    assert_eq!(w.stored(), 1, "staged");

    w.h.state_mut().open(next.path().to_owned());
    w.until("the other board", |w| {
        w.root().ends_with(next.path().file_name().unwrap())
    });
    drop(go);
    w.idle();
    assert_eq!(w.items(), 0);
    assert_eq!(w.stored(), 0, "staged files are gone");
    assert_eq!(w.on_disk(), 3);
    w.step();
    assert!(w.shows("2 files were not added: another board was opened"));
    assert!(w.shows("1 file was not added: another board was opened"));
}

#[test]
fn a_batch_waits_for_a_drag_to_end() {
    let mut w = Open::new();
    let go = w.hold_imports();
    let files = w.files(&["a.png"]);
    w.drop_files(files);
    lock(&w.h.state().board).begin();
    drop(go);
    w.until("the file to be read", |w| w.stored() == 1);
    for _ in 0..20 {
        w.step();
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(w.items(), 3);
    lock(&w.h.state().board).cancel();
    w.idle();
    assert_eq!(w.items(), 4);
}

#[test]
fn add_images_takes_what_the_dialog_gives() {
    let mut w = Open::new();
    let file = w.files(&["a.png"]).remove(0);
    w.choose_file(file);
    w.click("Add images…");
    w.until("the picture", |w| w.items() == 4);
}

#[test]
fn closing_waits_for_files_on_the_way_or_leaves_them_out() {
    let mut w = Open::new();
    let go = w.hold_imports();
    let files = w.files(&["a.png"]);
    w.drop_files(files);
    w.ask_to_close();
    assert!(w.held_open());
    w.step();
    assert!(w.shows("Adding 1 of 1 before closing…"));
    drop(go);
    w.until("the close", Open::told_to_close);
    assert_eq!(w.on_disk(), 4);

    let mut w = Open::new();
    let go = w.hold_imports();
    let files = w.files(&["a.png"]);
    w.drop_files(files);
    w.ask_to_close();
    w.click("Don’t add them");
    drop(go);
    w.until("the close", Open::told_to_close);
    assert_eq!((w.items(), w.stored()), (3, 0));
}

/// As a file on a network drive that does not answer.
#[test]
fn a_file_that_is_never_read_does_not_keep_the_window_open() {
    let mut w = Open::new();
    let (_go, never) = mpsc::channel::<()>();
    let never = Mutex::new(never);
    let (begun, begins) = mpsc::channel();
    w.h.state_mut().importer = Arc::new(move |_, _| {
        begun.send(()).unwrap();
        let _ = lock(&never).recv();
        anyhow::bail!("let go of when the test is over")
    });
    let files = w.files(&["a.png", "b.png"]);
    w.drop_files(files);
    begins.recv_timeout(PATIENCE).unwrap();
    w.ask_to_close();
    w.click("Don’t add them");
    w.until("the close", Open::told_to_close);
    assert_eq!((w.items(), w.on_disk()), (3, 3));
}

#[test]
fn a_window_that_could_not_add_something_while_closing_stays() {
    let mut w = Open::new();
    let go = w.hold_imports();
    let files = w.files(&["bad.txt"]);
    w.drop_files(files);
    w.ask_to_close();
    drop(go);
    w.idle();
    w.step();
    assert!(!w.told_to_close());
    assert!(w.shows("Not added: bad.txt"));
    assert!(!w.shows("before closing"));
}

#[test]
fn opening_happens_away_from_the_window() {
    let mut w = Open::new();
    let next = other();
    let (go, held) = gate();
    w.h.state_mut().opener = Arc::new(move |path| {
        held();
        let (board, mut left) = crate::open_board_reporting(path)?;
        left.drawings = 2;
        Ok((board, left))
    });
    w.choose_file(next.path().to_owned());
    w.click("Board menu");
    w.step();
    let open = w.h.get_by_label_contains("Open…");
    open.click();
    w.step();
    w.until("the dialog", |w| w.h.state().opening.is_some());
    w.step();
    assert!(w.shows("Opening "));
    w.delete(1);
    assert_eq!(w.items(), 2, "the board on screen still works");
    // Not a second one meanwhile.
    w.h.state_mut().open(w.dir.path().join("elsewhere"));
    drop(go);
    w.until("the other board", |w| w.items() == 0);
    assert_eq!(w.on_disk(), 2, "the board left behind is on disk");
    w.step();
    assert!(w.shows("Left out of the PureRef board: 2 drawings"));
    // It saves in the background like the first.
    let go = w.stall_saves();
    let reply = call(&w, "board_edit", note_op());
    w.until("the edit", |w| w.items() == 1);
    assert_eq!(items_in(&next.path().join("board.json")), 0);
    drop(go);
    answer(&reply);
    assert_eq!(items_in(&next.path().join("board.json")), 1);
}

#[test]
fn a_board_that_cannot_be_opened_says_why() {
    let mut w = Open::new();
    let bad = w.dir.path().join("bad.refdesk");
    fs::write(&bad, "not a board").unwrap();
    w.h.state_mut().open(bad);
    w.until("the answer", |w| w.shows("bad.refdesk is damaged"));
    assert_eq!(w.items(), 3);
}

#[test]
fn a_board_that_cannot_be_saved_is_not_left_without_asking() {
    let mut w = Open::new();
    let next = other();
    let _ = w.change_outside();
    w.delete(1);
    w.h.state_mut().open(next.path().to_owned());
    w.until("the question", |w| w.shows("Open without saving"));
    assert_eq!(w.items(), 2);
    w.click("Stay on this board");
    w.h.run();
    assert!(!w.shows("Open without saving"));
    assert_eq!(w.items(), 2);

    w.h.state_mut().open(next.path().to_owned());
    w.until("the question a second time", |w| {
        w.h.state().leaving.is_some() && !lock(&w.h.state().board).save_pending()
    });
    w.click("Open without saving");
    assert_eq!(w.items(), 0);
    w.h.run();
    assert!(!w.shows("Not saved:"));
}

impl Open {
    /// Receives when an open waits for a board the window let go of.
    fn watch_releases(&mut self) -> mpsc::Receiver<()> {
        let (held_up, waits) = mpsc::channel();
        self.h.state_mut().releases.held_up = Some(held_up);
        waits
    }

    /// Open `path` while what was let go of is still held, and run frames until
    /// the open waits for it or, wrongly, answers without.
    fn open_meanwhile(&mut self, path: PathBuf, waits: &mpsc::Receiver<()>) {
        self.h.state_mut().open(path);
        self.until("the wait or an answer", |w| {
            waits.try_recv().is_ok() || w.h.state().opening.is_none()
        });
        for _ in 0..5 {
            self.step();
        }
        assert!(!self.shows("already open"), "refused by its own lock");
        assert!(self.shows("Opening "), "frames go on while it waits");
    }

    /// Boards opened from now on keep their lock until the sender is used:
    /// their save thread, which dropping them waits for, is held.
    fn hold_opened_boards(&mut self) -> mpsc::Sender<()> {
        let (go, held) = gate();
        let held = Arc::new(held);
        self.h.state_mut().opener = Arc::new(move |path| {
            let (mut board, left) = crate::open_board_reporting(path)?;
            board.background_saves()?;
            let held = held.clone();
            board.after_save(move |_| held());
            Ok((board, left))
        });
        go
    }
}

#[test]
fn a_board_stayed_away_from_opens_though_it_is_still_closing() {
    let mut w = Open::new();
    let next = other();
    let go = w.hold_opened_boards();
    let waits = w.watch_releases();
    let _ = w.change_outside();
    w.delete(1);
    w.h.state_mut().open(next.path().to_owned());
    w.until("the question", |w| w.shows("Open without saving"));
    w.click("Stay on this board");

    w.open_meanwhile(next.path().to_owned(), &waits);
    drop(go);
    w.until("the question after waiting", |w| {
        w.shows("Open without saving")
    });
    w.click("Open without saving");
    assert_eq!(w.items(), 0);
}

#[test]
fn the_board_just_left_opens_again_though_it_is_still_closing() {
    let mut w = Open::new();
    let (first, next) = (w.root(), other());
    let waits = w.watch_releases();
    // Held on the first board's save thread, which dropping it waits for.
    let go = w.stall_saves();
    w.h.state_mut().open(next.path().to_owned());
    w.until("the other board", |w| w.items() == 0);

    w.open_meanwhile(first, &waits);
    drop(go);
    w.until("the first board again", |w| w.items() == 3);

    // One that someone else has is still refused.
    let taken = other();
    let _elsewhere = Board::open(taken.path().to_owned()).unwrap();
    w.h.state_mut().open(taken.path().to_owned());
    w.until("the refusal", |w| w.shows("already open"));
    assert_eq!(w.items(), 3);
}

#[test]
fn a_board_opens_though_an_open_given_up_on_still_has_it() {
    let mut w = Open::new();
    let next = other();
    let waits = w.watch_releases();
    let (go, held) = gate();
    let (locked, has_lock) = mpsc::channel();
    w.h.state_mut().opener = Arc::new(move |path| {
        let opened = crate::open_board_reporting(path)?;
        let _ = locked.send(());
        held();
        Ok(opened)
    });
    let _ = w.change_outside();
    w.delete(1);
    w.h.state_mut().open(next.path().to_owned());
    has_lock.recv_timeout(PATIENCE).unwrap();
    // Closing gives the open up, and the failed save keeps the window.
    w.ask_to_close();
    w.settled();
    w.click("Keep the window open");

    w.open_meanwhile(next.path().to_owned(), &waits);
    drop(go);
    w.until("the question", |w| w.shows("Open without saving"));
    w.click("Open without saving");
    assert_eq!(w.items(), 0);
}

#[test]
fn a_damaged_board_says_where_the_original_is() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("board.json");
    drop(board_in(dir.path()));
    let mut doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let items = doc["items"].as_array_mut().unwrap();
    items.push(json!({"id": 9, "kind": "note"}));
    fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
    let original = fs::read(&file).unwrap();

    let mut w = Open::of(Board::open(dir.path().to_owned()).unwrap(), dir);
    assert!(w.shows("1 damaged item in "));
    assert!(w.shows("The file is unchanged so far"));
    w.delete(1);
    w.until("the copy", |w| w.shows("The original is kept at "));
    let copy = w.dir.path().join("board (damaged copy).json");
    assert_eq!(fs::read(copy).unwrap(), original);
}

#[test]
fn a_board_from_a_newer_version_is_not_called_damaged() {
    // One item with an unknown field, one of an unknown kind and, in the second
    // round, a setting that cannot be kept.
    for (lost, kind) in [(false, "note"), (true, "model")] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("board.json");
        drop(board_in(dir.path()));
        let mut doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        doc["glow"] = json!([1, 2]);
        doc["next"] = json!(9);
        doc["items"][0]["glow"] = json!({"deep": true});
        let mut other = doc["items"][0].clone();
        (other["id"], other["kind"]) = (json!(2), json!(kind));
        if lost {
            (other["asset"], other["look"]) = (json!("a.glb"), json!("toon"));
        }
        let items = doc["items"].as_array_mut().unwrap();
        items.push(other);
        items.push(json!({"id": 3, "kind": "hologram"}));
        fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();

        let mut w = Open::of(Board::open(dir.path().to_owned()).unwrap(), dir);
        assert!(w.shows("1 item in "));
        assert!(w.shows("was made by a newer Refdesk. It is not shown here, but kept."));
        assert!(!w.shows("damaged"));
        assert_eq!(w.shows("1 detail in "), lost);
        assert!(w.shows("2 items"), "the unknown one is not counted");
        // Panning is enough for a save on the way out.
        lock(&w.h.state().board).doc.view.center = [40., 50.];
        w.ask_to_close();
        w.until("the close", |w| w.told_to_close());
        let saved: Value =
            serde_json::from_slice(&fs::read(w.dir.path().join("board.json")).unwrap()).unwrap();
        assert_eq!(saved["view"]["center"], json!([40.0, 50.0]));
        assert_eq!(saved["glow"], doc["glow"]);
        assert_eq!(saved["items"][0], doc["items"][0]);
        assert_eq!(saved["items"][2], doc["items"][2]);
        let copy = w.dir.path().join("board (newer copy).json");
        assert_eq!(copy.exists(), lost);
        assert_eq!(w.shows("The original is kept at "), lost);
        assert!(!w.dir.path().join("board (damaged copy).json").exists());
    }
}

fn board_in(dir: &Path) -> Board {
    let mut board = Board::open(dir.to_owned()).unwrap();
    let note = Shape::Note {
        text: "a".into(),
        min_height: None,
    };
    let note = Item::new(1, note, [0., 0., 100., 50.], "#ffe4a1", 16.);
    board
        .change(|items| {
            items.push(note);
            Ok(())
        })
        .unwrap();
    board
}

/// A window whose board has just been saved by copying it, so that automatic
/// saves pause for longer than any test waits.
fn paced() -> Open {
    let (mut board, dir) = board();
    board
        .background_saves_with(|_, _| Duration::from_secs(3600))
        .unwrap();
    let mut w = Open::of(board, dir);
    w.delete(1);
    w.settled();
    assert_eq!(w.on_disk(), 2);
    w
}

#[test]
fn a_pausing_save_counts_as_unsaved_and_ctrl_s_ends_the_pause() {
    let mut w = paced();
    w.delete(2);
    for _ in 0..20 {
        w.step();
        thread::sleep(Duration::from_millis(5));
    }
    assert!(lock(&w.h.state().board).save_pending());
    assert_eq!(w.on_disk(), 2);
    w.h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    w.step();
    w.settled();
    assert_eq!(w.on_disk(), 1);
}

#[test]
fn an_ai_that_waits_for_the_disk_ends_the_pause() {
    let mut w = paced();
    w.delete(2);
    for n in 2..5 {
        let reply = answer(&call(&w, "board_edit", note_op()));
        assert!(!reply[0].contains("saved"), "{reply:?}");
        assert_eq!(w.on_disk(), n, "with what the person did before");
    }
}

#[test]
fn leaving_ends_the_pause_also_for_what_arrives_meanwhile() {
    let mut w = paced();
    w.delete(2);
    let go = w.hold_imports();
    let files = w.files(&["a.png"]);
    w.drop_files(files);
    w.ask_to_close();
    w.settled();
    assert_eq!(w.on_disk(), 1);
    // Saved after the save that closing asked for.
    drop(go);
    w.until("the close", Open::told_to_close);
    assert_eq!(w.on_disk(), 2);

    let mut w = paced();
    w.delete(2);
    let next = other();
    w.h.state_mut().open(next.path().to_owned());
    w.until("the other board", |w| w.items() == 0);
    assert_eq!(w.on_disk(), 1);

    let mut w = paced();
    w.delete(2);
    let path = w.dir.path().join("copy.refdesk");
    let storage = lock(&w.h.state().board).storage.clone();
    w.h.state_mut().save_as(storage, path.clone());
    w.until("the new name", |w| w.root().ends_with("copy.refdesk"));
    assert_eq!(w.items(), 1);
}

#[test]
fn files_dropped_during_a_slideshow_are_added() {
    let mut w = Open::new();
    let files = w.files(&["a.png"]);
    w.drop_files(files);
    w.idle();
    w.h.state_mut().ask_slideshow();
    w.click("Start");
    assert!(w.shows("1 / 1"));
    let files = w.files(&["b.png"]);
    w.drop_files(files);
    w.idle();
    assert_eq!(w.items(), 5);
    assert!(w.shows("1 / 1"), "it goes on");
}

fn picture() -> clipboard::Found {
    clipboard::Found::Picture(egui::ColorImage::filled([4, 2], egui::Color32::RED))
}

impl Open {
    /// Ctrl+V of what `find` gives once the sender is used.
    fn paste_held(&mut self, find: fn() -> clipboard::Found) -> mpsc::Sender<()> {
        let (go, held) = gate();
        self.h.state_mut().look_in_clipboard = Arc::new(move || {
            held();
            find()
        });
        self.h.event(egui::Event::Paste("x".into()));
        self.step();
        go
    }

    fn mouse(&mut self, pos: egui::Pos2, pressed: bool) {
        self.h.hover_at(pos);
        self.h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        self.step();
    }
}

#[test]
fn a_paste_waits_for_a_stroke_to_end() {
    let mut w = Open::new();
    let go = w.paste_held(picture);
    w.press(egui::Key::P);
    let from = w.h.state().widget.rect().center();
    w.mouse(from, true);
    w.h.hover_at(from + egui::vec2(40., 30.));
    drop(go);
    for _ in 0..50 {
        w.step();
        thread::sleep(Duration::from_millis(2));
    }
    assert!(w.h.state().widget.busy(), "still drawing");
    assert_eq!(w.items(), 3);
    w.mouse(from + egui::vec2(60., 60.), false);
    w.until("the picture", |w| !w.h.state().clipboard.busy());
    assert_eq!(w.items(), 5);
    assert_eq!(w.h.state().widget.tools.tool(), Tool::Pen);

    // It comes at once also after a drag that changes nothing.
    w.press(egui::Key::V);
    let empty = from + egui::vec2(-200., -200.);
    let go = w.paste_held(picture);
    w.settled();
    w.mouse(empty, true);
    drop(go);
    w.until("the picture is read", |w| w.stored() == 2);
    thread::sleep(Duration::from_millis(100));
    w.h.run();
    w.mouse(empty + egui::vec2(20., 20.), false);
    assert!(w.h.ctx.has_requested_repaint());
    w.step();
    assert_eq!(w.items(), 6);
}

#[test]
fn closing_waits_for_a_paste_or_leaves_it_out() {
    let mut w = Open::new();
    let go = w.paste_held(picture);
    w.ask_to_close();
    assert!(w.held_open());
    w.step();
    assert!(w.shows("Pasting before closing…"));
    drop(go);
    w.until("the close", Open::told_to_close);
    assert_eq!(w.on_disk(), 4);

    // Another program may never hand over what it has.
    let mut w = Open::new();
    let go = w.paste_held(picture);
    w.ask_to_close();
    w.click("Don’t add them");
    w.until("the close", Open::told_to_close);
    assert_eq!(w.items(), 3);
    drop(go);
}

#[test]
fn files_pasted_before_closing_are_added() {
    let mut w = Open::new();
    let file = w.files(&["a.png"]).remove(0);
    let (go, held) = gate();
    w.h.state_mut().look_in_clipboard = Arc::new(move || {
        held();
        clipboard::Found::Files(vec![file.clone()])
    });
    w.h.event(egui::Event::Paste("a.png".into()));
    w.step();
    w.ask_to_close();
    drop(go);
    w.until("the close", Open::told_to_close);
    assert_eq!(w.on_disk(), 4);
}

#[test]
fn a_paste_that_fails_while_closing_keeps_the_window() {
    let mut w = Open::new();
    let go = w.paste_held(|| {
        clipboard::Found::Picture(egui::ColorImage::filled([0, 0], egui::Color32::RED))
    });
    w.ask_to_close();
    assert!(w.held_open());
    drop(go);
    w.until("the paste", |w| !w.h.state().clipboard.busy());
    for _ in 0..5 {
        w.step();
    }
    assert!(!w.told_to_close());
    assert!(w.h.state().error.is_some());
}

#[test]
fn a_paste_does_not_go_to_another_board() {
    let mut w = Open::new();
    let next = other();
    let go = w.paste_held(picture);
    w.h.state_mut().open(next.path().to_owned());
    w.until("the other board", |w| w.items() == 0);
    drop(go);
    w.until("the paste", |w| !w.h.state().clipboard.busy());
    w.step();
    assert_eq!(w.items(), 0);
    assert!(w.shows("What you pasted was not added: another board was opened"));
}

#[test]
fn files_chosen_for_a_board_do_not_go_to_another() {
    let mut w = Open::new();
    let next = other();
    let file = w.files(&["a.png"]).remove(0);
    let (go, wait) = mpsc::channel::<()>();
    let mut held = Some((wait, file));
    w.h.state_mut().pick = Box::new(move |_| {
        let (wait, file) = held.take().unwrap();
        Box::pin(async move {
            let _ = wait.recv_timeout(PATIENCE);
            vec![file]
        })
    });
    w.click("Add images…");
    w.h.state_mut().open(next.path().to_owned());
    w.until("the other board", |w| w.items() == 0);
    drop(go);
    w.until("the choice", |w| w.h.state().dialog.is_none());
    w.idle();
    w.step();
    assert_eq!(w.items(), 0);
    assert!(w.shows("1 file was not added: another board was opened"));
}

#[test]
fn a_copy_that_could_not_be_saved_after_another_board_was_opened_is_told() {
    let mut w = Open::new();
    let next = other();
    let storage = lock(&w.h.state().board).storage.clone();
    w.h.state_mut().open(next.path().to_owned());
    w.until("the other board", |w| w.items() == 0);
    // The dialog was still up.
    let path = w.dir.path().join("copy.refdesk");
    w.choose_file(path.clone());
    let pick = Pick::Copy {
        folder: w.dir.path().to_owned(),
        name: "copy.refdesk".into(),
    };
    w.h.state_mut().ask_for(Asked::Copy(storage), pick);
    w.until("the choice", |w| w.h.state().dialog.is_none());
    w.step();
    assert!(!path.exists());
    assert!(w.shows("The copy was not saved: another board was opened"));
}

/// How many pictures the packed board at `root` holds, and in how many bytes.
fn pictures_in(root: &Path) -> (usize, u64) {
    let index = refdesk_core::archive::Index::open(root).unwrap().0;
    (index.images.len(), fs::metadata(root).unwrap().len())
}

#[test]
fn a_deleted_picture_is_out_of_the_file_once_the_board_is_closed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Study.refdesk");
    let board = crate::open_or_create(&root).unwrap();
    let mut w = Open::of(board, dir);
    let files = w.files(&["a.png", "b.png"]);
    w.drop_files(files);
    w.idle();
    assert_eq!(pictures_in(&root).0, 2);
    w.delete(1);
    w.settled();
    lock(&w.h.state().board).history(false).unwrap();
    assert_eq!(w.items(), 2, "it can be brought back");
    w.settled();
    w.delete(1);
    // Changed their mind about closing: it still can.
    w.ask_to_close();
    w.h.state_mut().stay();
    w.settled();
    lock(&w.h.state().board).history(false).unwrap();
    w.settled();
    assert_eq!((w.items(), pictures_in(&root).0), (2, 2));
    let storage = lock(&w.h.state().board).storage.clone();
    let items = lock(&w.h.state().board).doc.items.clone();
    for (kind, key) in items.iter().filter_map(Item::asset) {
        storage.bytes(kind, key).unwrap();
    }
    w.delete(1);
    w.ask_to_close();
    w.until("the close", Open::told_to_close);
    assert_eq!(pictures_in(&root).0, 1);
}

/// As after a crash, or from a version that never took any out.
#[test]
fn closing_takes_out_what_an_earlier_session_left_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Study.refdesk");
    let board = crate::open_or_create(&root).unwrap();
    let mut w = Open::of(board, dir);
    let files = w.files(&["a.png", "b.png"]);
    w.drop_files(files);
    w.idle();
    w.delete(1);
    w.settled();
    // The window is killed here.
    let killed = w.dir.path().join("Killed.refdesk");
    fs::copy(&root, &killed).unwrap();
    assert_eq!(pictures_in(&killed).0, 2);

    let mut w = Open::of(Board::open(killed.clone()).unwrap(), w.dir);
    w.ask_to_close();
    w.until("the close", |w| w.told_to_close() || !w.held_open());
    assert_eq!(pictures_in(&killed).0, 1);
    // And then there is nothing to do for the next one.
    let before = fs::metadata(&killed).unwrap().modified().unwrap();
    let Open { h, dir, .. } = w;
    drop(h);
    let mut w = Open::of(Board::open(killed.clone()).unwrap(), dir);
    w.ask_to_close();
    assert!(!w.held_open());
    assert_eq!(fs::metadata(&killed).unwrap().modified().unwrap(), before);
}

#[test]
fn a_lost_picture_is_told_when_the_board_is_saved_under_another_name() {
    let mut w = Open::new();
    let files = w.files(&["a.png", "b.png", "c.png"]);
    w.drop_files(files);
    w.idle();
    let images = w.dir.path().join("images");
    let mut stored = fs::read_dir(images).unwrap();
    fs::remove_file(stored.next().unwrap().unwrap().path()).unwrap();

    // Nothing else is left when the board itself cannot be saved.
    let put_back = w.change_outside();
    w.delete(1);
    w.until("the failure", |w| w.shows("Not saved:"));
    let copy = w.dir.path().join("rescued.refdesk");
    w.choose_file(copy.clone());
    w.click("Save a copy…");
    w.until("the copy", |w| w.shows("A copy with these changes is at"));
    assert!(w.shows("1 picture could not be saved: its file is missing or damaged."));
    let copy = Board::open_read_only(&copy).unwrap();
    assert_eq!((copy.lost, copy.doc.items.len()), (0, 4));
    put_back();
    w.click("Try again");
    w.until("the success", |w| !w.shows("Not saved:"));

    fs::remove_file(stored.next().unwrap().unwrap().path()).unwrap();
    let storage = lock(&w.h.state().board).storage.clone();
    let path = w.dir.path().join("other.refdesk");
    w.h.state_mut().save_as(storage, path);
    w.until("the new name", |w| w.root().ends_with("other.refdesk"));
    w.step();
    assert!(w.shows("2 pictures could not be saved: their files are missing or damaged."));
    assert_eq!(w.items(), 3);
}
