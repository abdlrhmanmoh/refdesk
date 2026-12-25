//! The note being typed, kept on disk until the board has it. After a crash the
//! board gets it back as a note when it is opened again.
//!
//! The draft goes only once the save with the note has landed. What is found is
//! never trusted: a board opens the same without it, and `Draft::put_back` puts
//! nothing over newer words.

use super::{BoardApp, EngineSource, Landing, lock};
use crate::host::Wake;
use anyhow::{Context, Result, ensure};
use refdesk_core::{Item, Shape};
use refdesk_engine::{board::Board, platform};
use refdesk_ui::Draft;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

/// Between two writes, so that not every key costs one.
const EVERY: Duration = Duration::from_secs(1);
/// The most of a file that is read. A note of 8 KB is far smaller in any script.
const LONGEST: u64 = 256 << 10;

enum Work {
    Write(PathBuf, Box<Draft>),
    Remove(PathBuf),
    Read(PathBuf, mpsc::Sender<Option<Draft>>),
}

/// The thread that does it, in the order it is asked to.
struct Worker {
    tx: mpsc::Sender<Work>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Worker {
    fn start(wake: Arc<Wake>) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("refdesk-draft".into())
            .spawn(move || work(&rx, &wake))?;
        Ok(Self {
            tx,
            thread: Some(thread),
        })
    }
}

/// Finishes what was asked for, as the program may end right afterwards.
impl Drop for Worker {
    fn drop(&mut self) {
        drop(std::mem::replace(&mut self.tx, mpsc::channel().0));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn work(rx: &mpsc::Receiver<Work>, wake: &Wake) {
    let mut waiting: Option<(PathBuf, Box<Draft>)> = None;
    let mut earliest = Instant::now();
    loop {
        let next = match &waiting {
            None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
            Some(_) => rx.recv_timeout(earliest.saturating_duration_since(Instant::now())),
        };
        match next {
            Ok(Work::Write(file, draft)) => waiting = Some((file, draft)),
            Ok(Work::Remove(file)) => {
                waiting = None;
                remove(&file);
            }
            Ok(Work::Read(file, found)) => {
                let _ = found.send(read(&file));
                wake.now();
            }
            Err(end) => {
                if let Some((file, draft)) = waiting.take() {
                    // Typing goes on without it.
                    if let Err(e) = write(&file, &draft) {
                        eprintln!("Refdesk could not keep the note being typed: {e:#}");
                    }
                    earliest = Instant::now() + EVERY;
                }
                if end == mpsc::RecvTimeoutError::Disconnected {
                    return;
                }
            }
        }
    }
}

fn write(file: &Path, draft: &Draft) -> Result<()> {
    platform::private_dir(platform::parent(file))?;
    let mut out = platform::temp_beside(file)?;
    let draft = json!({"note": draft.note, "before": draft.before});
    out.write_all(&serde_json::to_vec(&draft)?)?;
    platform::persist(out, file)
}

fn remove(file: &Path) {
    if let Err(e) = fs::remove_file(file)
        && e.kind() != io::ErrorKind::NotFound
    {
        eprintln!("Refdesk could not remove {}: {e}", file.display());
    }
}

/// The draft in `file`. One that is damaged is removed.
fn read(file: &Path) -> Option<Draft> {
    let input = fs::File::open(file).ok()?;
    let draft = parse(input);
    if let Err(e) = &draft {
        eprintln!("Refdesk could not read {}: {e:#}", file.display());
        remove(file);
    }
    draft.ok()
}

fn parse(input: fs::File) -> Result<Draft> {
    let mut bytes = Vec::new();
    input.take(LONGEST).read_to_end(&mut bytes)?;
    let mut draft: Value = serde_json::from_slice(&bytes)?;
    let before = draft["before"].as_str().context("no words")?.to_owned();
    let note: Item = serde_json::from_value(draft["note"].take())?;
    ensure!(matches!(note.shape, Shape::Note { .. }), "not a note");
    note.valid()?;
    Ok(Draft { note, before })
}

#[derive(Default)]
pub(super) struct Drafts {
    /// Only a window with a data folder has one.
    worker: Option<Worker>,
    /// Where the draft of the board on screen is, if that board can be edited.
    file: Option<PathBuf>,
    /// What a crash left of it, on its way.
    found: Option<mpsc::Receiver<Option<Draft>>>,
    /// The words that were given to the worker last, until the file is gone.
    kept: Option<String>,
}

impl Drafts {
    pub(super) fn start(&mut self, wake: &Arc<Wake>) {
        match Worker::start(wake.clone()) {
            Ok(worker) => self.worker = Some(worker),
            Err(e) => eprintln!("Refdesk cannot keep the note being typed: {e}"),
        }
    }

    fn ask(&self, work: Work) {
        if let Some(worker) = &self.worker {
            let _ = worker.tx.send(work);
        }
    }

    /// `board` comes on the screen, and the one before it has been left.
    pub(super) fn of(&mut self, board: &Board) {
        self.done();
        self.found = None;
        self.file = board.earlier().map(|versions| versions.draft());
        if let Some(file) = &self.file {
            let (tx, found) = mpsc::channel();
            self.ask(Work::Read(file.clone(), tx));
            self.found = Some(found);
        }
    }

    fn keep(&mut self, draft: Draft) {
        let text = draft.text();
        let last = self.kept.as_deref().unwrap_or(&draft.before);
        if text != last
            && let Some(file) = &self.file
        {
            let (file, text) = (file.clone(), text.to_owned());
            self.ask(Work::Write(file, Box::new(draft)));
            self.kept = Some(text);
        }
    }

    /// The board has the note, or the person gave it up.
    fn done(&mut self) {
        if self.kept.take().is_some()
            && let Some(file) = &self.file
        {
            self.ask(Work::Remove(file.clone()));
        }
    }
}

impl BoardApp {
    /// Bring back what a crash left, and look after what is being typed now.
    pub(super) fn keep_draft(&mut self) {
        if self.drafts.found.is_some() && !self.recover_draft() {
            return;
        }
        if let Some(draft) = self.widget.draft() {
            self.drafts.keep(draft);
        } else if self.failed.is_none() && !lock(&self.board).save_pending() {
            self.drafts.done();
        }
    }

    /// False while it has to wait.
    fn recover_draft(&mut self) -> bool {
        let storage = lock(&self.board).storage.clone();
        if self.leaving() || self.landing(&storage) != Landing::Now {
            return false;
        }
        let found = match self.drafts.found.as_ref().map(|found| found.try_recv()) {
            Some(Err(mpsc::TryRecvError::Empty)) => return false,
            Some(Ok(found)) => found,
            _ => None,
        };
        self.drafts.found = None;
        let Some(draft) = found else {
            return true;
        };
        self.drafts.kept = Some(draft.text().to_owned());
        let mut board = lock(&self.board);
        let put = draft.put_back(&mut EngineSource {
            board: &mut board,
            error: &mut self.error,
        });
        if put {
            // Where the person was looking when it crashed may not have been saved.
            let [x, y, w, h] = board.doc.view.region(board.screen);
            let note = board.selection.first().and_then(|id| board.get(*id));
            if let Some([a, b]) = note.map(Item::center)
                && !(x..x + w).contains(&a) | !(y..y + h).contains(&b)
            {
                board.doc.view.center = [a, b];
            }
            self.toast.show("The note you were typing is back");
            self.wake.after_save(&board);
            self.wake.now();
        }
        true
    }
}

/// Every data folder and board here is a temporary one. A window that goes away
/// while a note is typed is what a crash leaves: nothing is ended or saved.
#[cfg(test)]
mod tests {
    use super::super::tests::{SETTLES, board};
    use super::super::*;
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton, ViewportEvent, ViewportId, vec2};
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_core::Change;

    struct Place {
        dir: tempfile::TempDir,
        home: tempfile::TempDir,
    }

    impl Place {
        /// A folder of two notes that read "a" and a line, at half zoom.
        fn new() -> Self {
            let (board, dir) = board();
            board.save().unwrap();
            let home = tempfile::tempdir().unwrap();
            Self { dir, home }
        }
        fn board(&self) -> Board {
            // The window before this one lets go of it on another thread.
            let limit = Instant::now() + Duration::from_secs(20);
            loop {
                match Board::open(self.dir.path().to_owned()) {
                    Ok(board) => return board,
                    Err(e) => assert!(Instant::now() < limit, "{e:#}"),
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
        fn file(&self) -> PathBuf {
            let mut board = Board::open_read_only(self.dir.path()).unwrap().root;
            board = platform::canonical(&board).unwrap();
            let home = platform::canonical(self.home.path()).unwrap();
            refdesk_engine::versions::Versions::new(&home, &board).draft()
        }
        fn open(&self) -> Window {
            self.show(self.board())
        }
        fn show(&self, board: Board) -> Window {
            let socket = self.dir.path().join("live.sock");
            let mut h = Harness::builder()
                .with_step_dt(1. / 60.)
                .with_max_steps(SETTLES)
                .build_eframe(|_| BoardApp::with_socket(board, &socket));
            h.state_mut().note_boards_in(self.home.path().to_owned());
            let mut w = Window {
                h,
                file: self.file(),
            };
            w.until("the draft is looked for", |w| {
                w.h.state().drafts.found.is_none()
            });
            w.h.run();
            w
        }
    }

    struct Window {
        h: Harness<'static, BoardApp>,
        file: PathBuf,
    }

    impl Window {
        fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
            let limit = Instant::now() + Duration::from_secs(20);
            loop {
                self.h.step();
                if done(self) {
                    return;
                }
                assert!(Instant::now() < limit, "never happened: {what}");
                thread::sleep(Duration::from_millis(1));
            }
        }
        fn click(&mut self, x: f64, y: f64, times: usize) {
            // Not as another click of the one before.
            self.h.run_steps(30);
            let view = lock(&self.h.state().board).doc.view;
            let by = [x - view.center[0], y - view.center[1]].map(|v| (v * view.zoom) as f32);
            let pos = self.h.state().widget.rect().center() + vec2(by[0], by[1]);
            self.h.hover_at(pos);
            self.h.run();
            for pressed in [true, false].repeat(times) {
                self.h.event(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
                self.h.step();
            }
            self.h.run();
            assert!(self.h.state().widget.editing());
        }
        /// Start a new note.
        fn place(&mut self) {
            self.h.key_press(Key::N);
            self.h.run();
            self.click(100., -200., 1);
        }
        /// Start typing into note 1, which reads "a".
        fn edit_first(&mut self) {
            self.click(-280., -90., 2);
        }
        /// Type, and wait until it is on disk.
        fn type_text(&mut self, text: &str) {
            self.h.event(Event::Text(text.into()));
            self.h.run();
            let text = text.to_owned();
            self.until("the draft", |w| {
                fs::read_to_string(&w.file).is_ok_and(|draft| draft.contains(&text))
            });
        }
        fn gone(&mut self) {
            self.until("the draft goes", |w| !w.file.exists());
        }
        fn items(&self) -> Arc<Vec<Item>> {
            lock(&self.h.state().board).doc.items.clone()
        }
        fn words(&self) -> Vec<String> {
            words(&self.items())
        }
        fn undo(&mut self) {
            self.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
            self.h.run();
        }
    }

    fn words(items: &[Item]) -> Vec<String> {
        let words = |item: &Item| match &item.shape {
            Shape::Note { text, .. } => Some(text.clone()),
            _ => None,
        };
        items.iter().filter_map(words).collect()
    }

    const BACK: &str = "The note you were typing is back";

    #[test]
    fn a_new_note_comes_back_after_a_crash_as_one_step_and_only_once() {
        let place = Place::new();
        let mut w = place.open();
        w.place();
        w.type_text("a thought");
        w.type_text(", half do");
        drop(w);
        assert_eq!(words(&place.board().doc.items), ["a", "a"]);

        let mut w = place.open();
        assert!(w.h.query_by_label(BACK).is_some());
        assert_eq!(w.words(), ["a", "a", "a thought, half do"]);
        let note = w.items()[3].clone();
        assert!((note.bounds[0] - 100.).abs() < 1. && (note.bounds[1] + 200.).abs() < 1.);
        assert_eq!(lock(&w.h.state().board).selection, [note.id]);
        w.gone();
        w.undo();
        assert_eq!(w.words(), ["a", "a"]);
        assert!(!lock(&w.h.state().board).can_undo());
        w.h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
        w.h.run();
        w.until("the save", |w| !lock(&w.h.state().board).save_pending());
        drop(w);

        let w = place.open();
        assert_eq!(w.words(), ["a", "a", "a thought, half do"]);
        assert!(w.h.query_by_label(BACK).is_none());
    }

    #[test]
    fn words_typed_into_a_note_come_back_in_it() {
        let place = Place::new();
        let mut w = place.open();
        w.edit_first();
        w.type_text(" better one");
        drop(w);
        let mut w = place.open();
        assert_eq!(w.words(), ["a better one", "a"]);
        assert_eq!(w.items().len(), 3);
        w.undo();
        assert_eq!(w.words(), ["a", "a"]);
    }

    #[test]
    fn a_note_out_of_sight_is_brought_into_it() {
        let place = Place::new();
        let mut w = place.open();
        lock(&w.h.state().board).doc.view.center = [50_000., 0.];
        w.h.run();
        w.h.key_press(Key::N);
        w.h.run();
        w.click(50_000., 0., 1);
        w.type_text("far away");
        drop(w);
        let w = place.open();
        let center = lock(&w.h.state().board).doc.view.center;
        assert!((center[0] - 50_000.).abs() < 1000., "{center:?}");
    }

    #[test]
    fn a_note_that_is_done_or_given_up_leaves_no_draft() {
        let place = Place::new();
        let mut w = place.open();
        for (key, modifiers, notes) in [
            (Key::Enter, Modifiers::COMMAND, 3),
            (Key::Escape, Modifiers::NONE, 3),
        ] {
            w.place();
            w.type_text("typed");
            w.h.key_press_modifiers(modifiers, key);
            w.gone();
            assert_eq!(w.words().len(), notes);
        }
        // Closing takes the note along, and so does saving under a new name.
        w.place();
        w.type_text("before leaving");
        let storage = lock(&w.h.state().board).storage.clone();
        let path = place.dir.path().join("new.refdesk");
        w.h.state_mut().save_as(storage, path.clone());
        w.until("the new file", |w| w.h.state().leaving.is_none());
        w.gone();
        w.place();
        w.h.event(Event::Text("before closing".into()));
        w.h.run();
        let root = w.h.input_mut().viewports.get_mut(&ViewportId::ROOT);
        root.unwrap().events.push(ViewportEvent::Close);
        w.until("the close", |w| w.h.state().may_close);
        drop(w);
        let saved = Board::open_read_only(&path).unwrap();
        assert_eq!(saved.doc.items.len(), 6);
        let mut left = Vec::new();
        for of_board in fs::read_dir(place.home.path().join("versions")).unwrap() {
            left.push(of_board.unwrap().path().join("draft.json").exists());
        }
        assert!(left.len() == 2 && !left.contains(&true), "{left:?}");
    }

    #[test]
    fn a_draft_stays_until_its_note_is_on_disk() {
        let place = Place::new();
        let mut w = place.open();
        w.place();
        w.type_text("not yet safe");
        let (go, wait) = mpsc::channel::<()>();
        lock(&w.h.state().board).after_save(move |_| {
            let _ = wait.recv_timeout(Duration::from_secs(20));
        });
        w.h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
        w.h.run();
        assert_eq!(w.words().len(), 3);
        thread::sleep(Duration::from_millis(50));
        w.h.run();
        assert!(w.file.exists());
        go.send(()).unwrap();
        w.gone();
    }

    /// `change` what a crash left of the board and open it again.
    fn after_change(into_first: bool, change: impl FnOnce(&mut Board)) -> Window {
        let place = Place::new();
        let mut w = place.open();
        match into_first {
            true => w.edit_first(),
            false => w.place(),
        }
        w.type_text(" typed");
        drop(w);
        let mut board = place.board();
        change(&mut board);
        drop(board);
        let mut w = place.open();
        w.gone();
        w
    }

    fn reads(board: &mut Board, text: &str) {
        let bounds = board.get(1).unwrap().bounds;
        let text = text.to_owned();
        let edit = Edit::Change(vec![(1, Change::Text { text, bounds })]);
        board.apply_edit(edit).unwrap();
    }

    #[test]
    fn a_draft_never_goes_over_newer_words() {
        let mut w = after_change(true, |board| reads(board, "newer"));
        assert_eq!(w.words(), ["newer", "a", "a typed"]);
        let (first, back) = (w.items()[0].clone(), w.items()[3].clone());
        assert!(back.bounds[1] >= first.bounds[1] + first.bounds[3], "below");
        w.undo();
        assert_eq!(w.words(), ["newer", "a"]);

        let gone = |board: &mut Board| drop(board.apply_edit(Edit::Remove(vec![1])).unwrap());
        let w = after_change(true, gone);
        assert_eq!(w.words(), ["a", "a typed"]);

        // It is not taken for the note of another board that has its number.
        let w = after_change(true, |board| {
            board
                .change(|items| {
                    items[0] = Item::new(1, Shape::Rect, [0., 0., 9., 9.], "#ffffff", 1.);
                    Ok(())
                })
                .unwrap();
        });
        assert!(matches!(w.items()[0].shape, Shape::Rect));
        assert_eq!(w.words(), ["a", "a typed"]);
    }

    #[test]
    fn a_draft_of_a_note_that_was_saved_after_all_brings_no_second_one() {
        let w = after_change(true, |board| reads(board, "a typed"));
        assert_eq!(w.words(), ["a typed", "a"]);
        assert!(!lock(&w.h.state().board).can_undo());

        let place = Place::new();
        let mut w = place.open();
        w.place();
        w.type_text("typed");
        let draft = fs::read(&w.file).unwrap();
        w.h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
        w.gone();
        drop(w);
        fs::write(place.file(), draft).unwrap();
        let mut w = place.open();
        w.gone();
        assert_eq!(w.words(), ["a", "a", "typed"]);
    }

    #[test]
    fn a_damaged_draft_stops_nothing() {
        let place = Place::new();
        let mut w = place.open();
        w.place();
        w.type_text("typed");
        drop(w);
        let whole = fs::read(place.file()).unwrap();
        let text = String::from_utf8(whole.clone()).unwrap();
        let long = format!(r#"{{"before":"{}"}}"#, "x".repeat(LONGEST as usize));
        for damaged in [
            Vec::new(),
            whole[..whole.len() / 2].to_vec(),
            b"\xff\0\xfe".to_vec(),
            b"[1, 2]".to_vec(),
            b"null".to_vec(),
            br#"{"before": "a"}"#.to_vec(),
            br#"{"before": "", "note": 7}"#.to_vec(),
            text.replace("\"note\",", "\"rect\",").into_bytes(),
            text.replace("typed", "").into_bytes(),
            text.replace("typed", &"x".repeat(9000)).into_bytes(),
            long.into_bytes(),
        ] {
            let what = String::from_utf8_lossy(&damaged[..damaged.len().min(80)]).into_owned();
            fs::write(place.file(), &damaged).unwrap();
            let mut w = place.open();
            assert_eq!(w.words(), ["a", "a"], "{what}");
            assert_eq!(w.h.state().error, None);
            w.gone();
        }
    }

    #[test]
    fn a_board_that_is_only_looked_at_keeps_no_draft() {
        let place = Place::new();
        let mut w = place.show(Board::open_read_only(place.dir.path()).unwrap());
        w.place();
        w.h.event(Event::Text("nowhere to go".into()));
        w.h.run();
        assert!(w.h.state().drafts.kept.is_none());
        drop(w);
        assert!(!place.home.path().join("versions").exists());
    }

    #[test]
    fn not_every_key_is_written() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("board/draft.json");
        let draft = |text: &str| {
            let shape = Shape::Note {
                text: text.into(),
                min_height: None,
            };
            Work::Write(
                file.clone(),
                Box::new(Draft {
                    note: Item::new(0, shape, [0., 0., 9., 9.], "#ffffff", 1.),
                    before: String::new(),
                }),
            )
        };
        let worker = Worker::start(Wake::new(|| ())).unwrap();
        worker.tx.send(draft("first")).unwrap();
        while !file.exists() {
            thread::sleep(Duration::from_millis(1));
        }
        let since = Instant::now();
        for n in 0..50 {
            worker.tx.send(draft(&format!("key {n}"))).unwrap();
        }
        thread::sleep(Duration::from_millis(100));
        let text = read(&file).unwrap().text().to_owned();
        // Unless this computer was busy with something else for all that time.
        if since.elapsed() < EVERY - Duration::from_millis(100) {
            assert_eq!(text, "first");
        }
        drop(worker);
        assert_eq!(read(&file).unwrap().text(), "key 49");
    }
}
