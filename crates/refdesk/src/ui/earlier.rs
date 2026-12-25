//! Earlier versions of the board: a list to choose one from. The engine keeps
//! them while the board is edited. They are listed and read by workers, and what
//! has been read goes on the board at once, as one undo step.

use super::{BoardApp, Landing, Notice, dialog, jobs::Task, lock, scrolled, toolbar, width_for};
use crate::company::items;
use egui::{Align, Button, Context, Layout};
use refdesk_engine::{
    archive::Storage,
    versions::{Loaded, Version, Versions},
};
use std::{
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// How long the list waits for a version that is still behind a save.
const PATIENCE: Duration = Duration::from_secs(2);

pub(super) struct Earlier {
    versions: Versions,
    /// The files of the board that they are of.
    storage: Storage,
    doing: Doing,
}

enum Doing {
    Listing(Task<Vec<Version>>),
    Choosing(Vec<Version>),
    Reading(Task<anyhow::Result<Loaded>>),
}

/// How long ago `then` was, both in milliseconds since 1970. The clock on the
/// wall would need the time zone, which the standard library does not know.
fn ago(then: u64, now: u64) -> String {
    let minutes = now.saturating_sub(then) / 60_000;
    let (hours, days) = (minutes / 60, minutes / (24 * 60));
    let with = |first: String, n: u64, unit: &str| match n {
        0 => format!("{first} ago"),
        n => format!("{first} {n} {unit} ago"),
    };
    match (days, hours, minutes) {
        (0, 0, 0) => "Just now".into(),
        (0, 0, n) => format!("{n} min ago"),
        (0, n, _) => with(format!("{n} h"), minutes % 60, "min"),
        (1, ..) => with("1 day".into(), hours % 24, "h"),
        (n, ..) => with(format!("{n} days"), hours % 24, "h"),
    }
}

/// What to say of items that did not come back.
fn missing(lost: usize) -> Option<String> {
    match lost {
        0 => None,
        1 => Some("1 item is missing: its file is gone.".into()),
        n => Some(format!("{n} items are missing: their files are gone.")),
    }
}

impl BoardApp {
    /// Open the list, from the board menu.
    pub(super) fn list_versions(&mut self) {
        // The board did not take the note being typed, and `error` says why.
        if self.widget.editing() {
            return;
        }
        self.widget.end_crop();
        let board = lock(&self.board);
        let Some(versions) = board.earlier().cloned() else {
            return;
        };
        // One that is being kept now belongs in the list too.
        let (tx, kept) = mpsc::channel();
        board.after_save(move |_| {
            let _ = tx.send(());
        });
        board.hurry_saves();
        let storage = board.storage.clone();
        drop(board);
        let from = versions.clone();
        self.earlier = Some(Earlier {
            versions,
            storage,
            doing: Doing::Listing(Task::start(&self.wake, move || {
                let _ = kept.recv_timeout(PATIENCE);
                from.list()
            })),
        });
    }

    pub(super) fn poll_earlier(&mut self) {
        let Some(earlier) = &self.earlier else {
            return;
        };
        let landing = self.landing(&earlier.storage);
        let read = match &earlier.doing {
            _ if landing == Landing::Never => {
                self.earlier = None;
                return;
            }
            Doing::Listing(task) => {
                if let Some(list) = task.poll()
                    && let Some(earlier) = &mut self.earlier
                {
                    earlier.doing = Doing::Choosing(list.unwrap_or_default());
                }
                return;
            }
            Doing::Reading(task) if landing == Landing::Now => task.poll(),
            _ => return,
        };
        if let Some(read) = read {
            self.earlier = None;
            self.restore(read);
        }
    }

    fn restore(&mut self, read: Option<anyhow::Result<Loaded>>) {
        let mut board = lock(&self.board);
        let line = match read.map(|read| read.and_then(|loaded| board.restore(loaded))) {
            Some(Ok(lost)) => missing(lost),
            Some(Err(e)) => Some(format!("Not restored: {e:#}")),
            None => Some("Not restored: reading it failed unexpectedly.".into()),
        };
        self.wake.after_save(&board);
        drop(board);
        self.notices.extend(line.map(Notice::Text));
        self.wake.now();
    }

    pub(super) fn versions_dialog(&mut self, ctx: &Context) {
        let Some(earlier) = &mut self.earlier else {
            return;
        };
        let mut chosen = None;
        let shown = dialog("versions", "Earlier versions").show(ctx, |ui| {
            ui.set_width(width_for(ui.ctx(), 280.));
            ui.heading("Earlier versions");
            ui.add_space(8.);
            match &earlier.doing {
                Doing::Listing(_) => drop(ui.label("Looking…")),
                Doing::Reading(_) => drop(ui.label("Restoring…")),
                Doing::Choosing(list) if list.is_empty() => drop(ui.label("None yet")),
                Doing::Choosing(list) => {
                    let now = SystemTime::now().duration_since(UNIX_EPOCH);
                    let now = now.map_or(0, |d| d.as_millis() as u64);
                    toolbar::legible_keys(ui);
                    scrolled(ui, toolbar::LIST_ROOM, |ui| {
                        ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                            for version in list {
                                let row = Button::new(ago(version.id, now));
                                let row = row.shortcut_text(items(version.items));
                                if ui.add(row).clicked() {
                                    chosen = Some(version.id);
                                }
                            }
                        });
                    });
                }
            }
            ui.add_space(8.);
            ui.button("Close").clicked()
        });
        if let Some(id) = chosen {
            let (versions, storage) = (earlier.versions.clone(), earlier.storage.clone());
            earlier.doing =
                Doing::Reading(Task::start(&self.wake, move || versions.load(id, &storage)));
            ctx.request_repaint();
        } else if shown.inner || shown.should_close() {
            self.earlier = None;
            ctx.request_repaint();
        }
    }
}

/// Every data folder and board here is a temporary one.
#[cfg(test)]
mod tests {
    use super::super::tests::{app, board};
    use super::super::*;
    use super::*;
    use egui::{Key, Modifiers};
    use egui_kittest::{Harness, kittest::NodeT, kittest::Queryable};
    use refdesk_core::{Picture, Shape};
    use refdesk_engine::archive;
    use refdesk_mcp::{Agent, Host, Stop};
    use serde_json::json;
    use std::{fs, time::Instant};

    struct Window {
        h: Harness<'static, BoardApp>,
        dir: tempfile::TempDir,
        home: tempfile::TempDir,
    }

    impl Window {
        fn of(board: Board, dir: tempfile::TempDir) -> Self {
            let home = tempfile::tempdir().unwrap();
            let mut h = app(board, &dir.path().join("live.sock"));
            h.state_mut().note_boards_in(home.path().to_owned());
            h.run();
            Self { h, dir, home }
        }
        /// On a folder of two notes and a line.
        fn new() -> Self {
            let (board, dir) = board();
            Self::of(board, dir)
        }
        fn until(&mut self, what: &str, done: impl Fn(&BoardApp) -> bool) {
            let limit = Instant::now() + Duration::from_secs(20);
            loop {
                self.h.step();
                if done(self.h.state()) {
                    return;
                }
                assert!(Instant::now() < limit, "never happened: {what}");
                thread::sleep(Duration::from_millis(1));
            }
        }
        fn saved(&mut self) {
            self.until("the save", |app| !lock(&app.board).save_pending());
        }
        fn count(&self) -> usize {
            lock(&self.h.state().board).doc.items.len()
        }
        fn items(&self) -> Arc<Vec<Item>> {
            lock(&self.h.state().board).doc.items.clone()
        }
        fn delete(&mut self, id: u64) {
            lock(&self.h.state().board).selection = vec![id];
            self.h.key_press(Key::Delete);
            self.h.run();
        }
        fn undo(&mut self) {
            self.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
            self.h.run();
        }
        fn click(&mut self, name: &str) {
            self.h.get_by_label_contains(name).click();
            self.h.run();
        }
        fn shows(&self, part: &str) -> bool {
            self.h.query_all_by_label_contains(part).next().is_some()
        }
        /// Open the list and wait for it.
        fn list(&mut self) -> Vec<String> {
            self.click("Board menu");
            self.click("Earlier versions…");
            self.until(
                "the list",
                |app| matches!(&app.earlier, Some(e) if matches!(e.doing, Doing::Choosing(_))),
            );
            self.h.run();
            let rows = self.h.query_all_by_label_contains("Just now");
            rows.map(|row| row.accesskit_node().label().unwrap())
                .collect()
        }
        fn restored(&mut self) {
            self.until("the restore", |app| app.earlier.is_none());
            self.h.run();
        }
        fn open(&mut self, path: &Path) {
            self.h.state_mut().open(path.to_owned());
            let root = refdesk_engine::platform::canonical(path).unwrap();
            self.until("the board", |app| lock(&app.board).root == root);
            self.h.run();
        }
        fn save_as(&mut self, name: &str) -> PathBuf {
            let path = self.dir.path().join(name);
            let storage = lock(&self.h.state().board).storage.clone();
            self.h.state_mut().save_as(storage, path.clone());
            self.until("the new file", |app| app.leaving.is_none());
            self.h.run();
            path
        }
    }

    /// A packed board of a picture and a note.
    fn with_picture() -> Window {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.png");
        image::RgbaImage::new(8, 6).save(&file).unwrap();
        let mut stage = Board::open(dir.path().join("stage")).unwrap();
        let items = assets::import(&stage.storage, &file, None).unwrap();
        stage.add_new(items, None).unwrap();
        let note = Shape::Note {
            text: "a".into(),
            min_height: None,
        };
        let note = Item::new(0, note, [0., 100., 100., 50.], "#ffe4a1", 16.);
        stage.apply_edit(Edit::Add(vec![note])).unwrap();
        let path = dir.path().join("Study.refdesk");
        archive::create(&path, &stage).unwrap();
        Window::of(Board::open(path).unwrap(), dir)
    }

    #[test]
    fn a_version_is_chosen_from_the_list_and_ctrl_z_takes_it_back() {
        let mut w = Window::new();
        assert!(w.list().is_empty());
        assert!(w.shows("None yet"));
        // Its keys are not the board's.
        w.h.key_press(Key::Delete);
        w.h.key_press(Key::Escape);
        w.h.run();
        assert!(w.h.state().earlier.is_none());

        let before = w.items();
        w.delete(1);
        w.delete(2);
        assert_eq!(w.list(), ["Just now 3 items"]);
        w.click("Just now 3 items");
        w.restored();
        assert_eq!(w.items(), before);
        w.undo();
        assert_eq!(w.count(), 1, "one step");
        w.undo();
        assert_eq!(w.count(), 2);
        // What was there before is in the list too, newest first.
        assert_eq!(w.list(), ["Just now 1 item", "Just now 3 items"]);
        w.click("Close");
        assert!(w.h.state().earlier.is_none());
        assert_eq!(w.count(), 2);
        assert!(w.h.state().notices.is_empty() && w.h.state().error.is_none());
    }

    #[test]
    fn each_board_has_its_own_versions_however_it_got_here() {
        let mut w = Window::new();
        let first = w.dir.path().to_owned();
        w.delete(1);
        let new = w.save_as("new.refdesk");
        assert!(w.list().is_empty(), "nothing of the first one");
        w.click("Close");
        w.delete(2);
        assert_eq!(w.list(), ["Just now 2 items"]);
        w.click("Just now 2 items");
        w.restored();
        assert_eq!(w.count(), 2);
        w.saved();
        assert_eq!(Board::open_read_only(&first).unwrap().doc.items.len(), 2);

        w.open(&first);
        assert_eq!(w.list(), ["Just now 3 items"]);
        w.click("Just now 3 items");
        w.restored();
        assert_eq!(w.count(), 3);
        w.saved();
        assert_eq!(Board::open_read_only(&new).unwrap().doc.items.len(), 2);

        let made = w.dir.path().join("made.refdesk");
        w.h.state_mut().new_board(made.clone());
        w.until("the new board", |app| {
            lock(&app.board).root.ends_with("made.refdesk")
        });
        w.h.run();
        let note = w.items();
        assert!(note.is_empty());
        let place = Edit::Add(vec![Item::new(
            0,
            Shape::Rect,
            [0., 0., 9., 9.],
            "#ffffff",
            1.,
        )]);
        lock(&w.h.state().board).apply_edit(place.clone()).unwrap();
        lock(&w.h.state().board).apply_edit(place).unwrap();
        assert_eq!(w.list(), ["Just now 1 item"]);
    }

    #[test]
    fn a_picture_that_left_the_file_comes_back_unless_its_copy_is_gone() {
        for lost in [false, true] {
            let mut w = with_picture();
            let path = w.dir.path().join("Study.refdesk");
            w.delete(1);
            w.save_as("other.refdesk");
            // The file is as small as it gets once the board has been left.
            w.open(&path);
            let picture = |w: &Window| match &w.items()[0].shape {
                Shape::Image(Picture { asset, .. }) => {
                    let storage = lock(&w.h.state().board).storage.clone();
                    storage.has(refdesk_core::AssetKind::Image, asset)
                }
                _ => false,
            };
            assert!(!picture(&w));
            if lost {
                let versions = fs::read_dir(w.home.path().join("versions")).unwrap();
                for of_board in versions.flatten() {
                    let _ = fs::remove_dir_all(of_board.path().join("assets"));
                }
            }
            assert_eq!(w.list(), ["Just now 2 items"]);
            w.click("Just now 2 items");
            w.restored();
            assert_eq!(w.count(), if lost { 1 } else { 2 });
            assert_eq!(picture(&w), !lost);
            assert_eq!(w.shows("1 item is missing: its file is gone."), lost);
            w.saved();
            let on_disk = Board::open_read_only(&path).unwrap();
            assert_eq!((on_disk.doc.items.len(), on_disk.lost), (w.count(), 0));
        }
    }

    #[test]
    fn a_version_that_cannot_be_read_is_said_and_changes_nothing() {
        let mut w = Window::new();
        w.delete(1);
        w.list();
        let versions = lock(&w.h.state().board).earlier().unwrap().clone();
        fs::remove_dir_all(versions.draft().parent().unwrap()).unwrap();
        w.click("Just now 3 items");
        w.restored();
        assert!(w.shows("Not restored: That earlier version is gone"));
        assert_eq!(w.count(), 2);
    }

    #[test]
    fn a_restore_waits_for_a_change_in_progress_and_keeps_what_an_ai_did() {
        let mut w = Window::new();
        w.delete(1);
        w.saved();
        w.list();
        lock(&w.h.state().board).begin();
        w.click("Just now 3 items");
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(5));
            w.h.step();
        }
        assert!(w.shows("Restoring…"));
        assert_eq!(w.count(), 2);
        lock(&w.h.state().board).commit().unwrap();

        // And the save thread is held up while an AI goes on working.
        let (go, wait) = mpsc::channel::<()>();
        lock(&w.h.state().board).after_save(move |_| {
            let _ = wait.recv_timeout(Duration::from_secs(20));
        });
        let agent = Agent {
            id: "ai".into(),
            name: "AI".into(),
            folder: None,
        };
        let host = w.h.state().host.clone();
        let edit = thread::spawn(move || {
            let note = json!({"ops": [{"op": "note", "x": 0, "y": 0, "text": "from an AI"}]});
            host.call(&agent, "board_edit", note, &Stop::default())
                .unwrap();
        });
        let limit = Instant::now() + Duration::from_secs(20);
        while w.count() != 3 {
            assert!(Instant::now() < limit);
            thread::sleep(Duration::from_millis(1));
        }
        let with_note = w.items();
        w.restored();
        assert_eq!(w.items()[0].id, 1);
        assert_eq!(w.count(), 3);
        go.send(()).unwrap();
        edit.join().unwrap();
        w.saved();
        assert_eq!(w.h.state().failed, None);
        let on_disk = Board::open_read_only(w.dir.path()).unwrap();
        assert_eq!(on_disk.doc.items, w.items());
        w.undo();
        assert_eq!(w.items(), with_note);
    }

    #[test]
    fn leaving_the_board_gives_up_a_restore() {
        let mut w = Window::new();
        w.delete(1);
        w.list();
        lock(&w.h.state().board).begin();
        w.click("Just now 3 items");
        let path = w.save_as("left.refdesk");
        assert!(w.h.state().earlier.is_none());
        assert_eq!(w.count(), 2);
        assert_eq!(Board::open_read_only(&path).unwrap().doc.items.len(), 2);
    }

    #[test]
    fn a_board_that_is_only_looked_at_has_none() {
        let (board, dir) = board();
        board.save().unwrap();
        let root = board.root.clone();
        drop(board);
        let mut w = Window::of(Board::open_read_only(&root).unwrap(), dir);
        w.click("Board menu");
        let entry = w.h.get_by_label_contains("Earlier versions…");
        assert!(entry.accesskit_node().is_disabled());
        assert!(!w.home.path().join("versions").exists());
    }

    #[test]
    fn times_are_told_in_a_few_words() {
        const MINUTE: u64 = 60_000;
        for (minutes, words) in [
            (0, "Just now"),
            (5, "5 min ago"),
            (60, "1 h ago"),
            (200, "3 h 20 min ago"),
            (24 * 60, "1 day ago"),
            (3 * 24 * 60 + 130, "3 days 2 h ago"),
        ] {
            assert_eq!(ago(MINUTE, MINUTE * (minutes + 1)), words);
        }
        assert_eq!(
            ago(2 * MINUTE, MINUTE),
            "Just now",
            "the clock was set back"
        );
    }
}
