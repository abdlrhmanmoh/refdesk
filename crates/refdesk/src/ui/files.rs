//! Boards and files: the board to start with, new boards, Save as, export,
//! folders of pictures and dropped boards. Where the GTK editor, which shares
//! the data folder, keeps something, it is kept the same way here.

use super::jobs::{Near, Opened, Releases, Task};
use super::{BoardApp, Leaving, Notice, dialog, lock, name_of};
use crate::host::same_storage;
use anyhow::{Result, anyhow};
use refdesk_core::document::Document;
use refdesk_engine::{archive, archive::Storage, board::Board, lock as project_lock, platform};
use refdesk_render::ExportOptions;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

/// The board of someone who has not chosen one.
const DEFAULT: &str = "Workspace.refdesk";
/// Names the board opened last, as a JSON string.
const LAST: &str = "active.json";

/// Note `board` in the data folder `home` as the one to start with.
pub fn remember(home: &Path, board: &Path) -> Result<()> {
    fs::create_dir_all(home)?;
    let note = home.join(LAST);
    let mut out = platform::temp_beside(&note)?;
    out.write_all(&serde_json::to_vec(board)?)?;
    platform::persist(out, &note)
}

/// The board that was opened last.
pub fn last_board(home: &Path) -> Option<PathBuf> {
    serde_json::from_slice(&fs::read(home.join(LAST)).ok()?).ok()
}

/// The board for a start that names none, with what to tell the person: the one
/// opened last, or `Workspace.refdesk` in `home`. A last board that cannot be
/// opened is left as it is and stays noted, so that it comes back once it can
/// be. An error comes with what to say when there is no board at all.
pub fn startup(home: &Path) -> Result<(Board, Vec<String>), (String, anyhow::Error)> {
    let default = home.join(DEFAULT);
    let last = last_board(home);
    let mut why = None;
    if let Some(last) = &last {
        // A folder that has lost its board.json is not taken for an empty board.
        let opened = if last.is_dir() && !last.join("board.json").is_file() {
            Err(anyhow!("No board at {}", last.display()))
        } else {
            crate::open_board_reporting(last)
        };
        match opened {
            Ok((board, left)) => return Ok((board, left.sentence().into_iter().collect())),
            Err(e) => {
                let message = crate::dialog::open_message(last, &e);
                // It is the board to fall back to: there is nothing else.
                if default.exists()
                    && platform::canonical(last).ok() == platform::canonical(&default).ok()
                {
                    return Err((message, e));
                }
                why = Some(message);
            }
        }
    }
    let new = if default.exists() { "" } else { "a new " };
    match default_board(home) {
        Ok((board, mut notices)) => {
            if let Some(why) = why {
                let shown = format!("Showing {new}{DEFAULT} instead of the last board.");
                notices.insert(0, format!("{shown} {why}"));
            }
            Ok((board, notices))
        }
        Err(e) => {
            let mut message = crate::dialog::open_message(&default, &e);
            if let Some(why) = why {
                message = format!("{why}\n\n{message}");
            }
            Err((message, e))
        }
    }
}

/// `Workspace.refdesk` in `home`, made when it is not there.
fn default_board(home: &Path) -> Result<(Board, Vec<String>)> {
    fs::create_dir_all(home)?;
    let default = home.join(DEFAULT);
    if default.try_exists()? {
        let (board, left) = crate::open_board_reporting(&default)?;
        return Ok((board, left.sentence().into_iter().collect()));
    }
    // The oldest GTK boards lived in the data folder itself. It is copied, not
    // moved.
    if !home.join("board.json").is_file() {
        return Ok((crate::open_or_create(&default)?, Vec::new()));
    }
    let lock = project_lock::project(&default)?;
    let mut notices = Vec::new();
    if !default.try_exists()? {
        let old = Board::open_read_only(home)?;
        if old.lost > 0 {
            notices.push(format!(
                "{} damaged items of the old board in {} were not copied to {DEFAULT}.",
                old.lost,
                home.display()
            ));
        }
        notices.extend(crate::left_out::dropped(&old, &home.display().to_string()));
        notices.extend(crate::left_out::unreadable(archive::create(
            &default, &old,
        )?));
    }
    Ok((Board::open_locked(lock)?, notices))
}

fn with_extension(mut path: PathBuf, extension: &str) -> PathBuf {
    if !has_extension(&path, extension) {
        path.as_mut_os_string().push(".");
        path.as_mut_os_string().push(extension);
    }
    path
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

/// Write a new `.refdesk` file, of `from` or empty, and open it. Like the GTK
/// editor it never replaces a file. `current` is the board on screen, and
/// `releases` those the window is letting go of.
fn create(
    path: &Path,
    current: &Path,
    releases: &Releases,
    from: Option<(Storage, Document)>,
) -> Opened {
    if platform::canonical(path).is_ok_and(|p| p == current) {
        // Saving a board as itself is saving it.
        return match from {
            Some(_) => Opened::Already,
            None => Opened::Failed(format!(
                "{} is the board on screen. Choose another name for a new board.",
                name_of(path)
            )),
        };
    }
    releases.wait();
    match write_new(path, from) {
        Ok((board, left)) => Opened::Ready(Box::new(board), left),
        Err(why) => Opened::Failed(why),
    }
}

/// The new board, and what could not be brought along.
fn write_new(
    path: &Path,
    from: Option<(Storage, Document)>,
) -> Result<(Board, Option<String>), String> {
    let shown = path.display();
    let failed = |e: anyhow::Error| format!("Could not save to {shown}: {e:#}");
    // Taken before the file is there, so nobody else can get in between.
    let lock = project_lock::project(path).map_err(|e| {
        if format!("{e:#}").contains("already open or locked") {
            format!("{shown} is open in another window or AI session. Choose another name.")
        } else {
            failed(e)
        }
    })?;
    if path.try_exists().map_err(|e| failed(e.into()))? {
        return Err(format!(
            "{shown} already exists. Refdesk never overwrites a board: choose another name."
        ));
    }
    let stage = tempfile::tempdir().map_err(|e| failed(e.into()))?;
    let source = match from {
        Some((storage, doc)) => Board::from_document(storage, doc),
        None => Board::open(stage.path().to_owned()).map_err(failed)?,
    };
    let lost = archive::create(path, &source).map_err(failed)?;
    Board::open_locked(lock)
        .and_then(|mut board| {
            board.background_saves()?;
            Ok((board, crate::left_out::unreadable(lost)))
        })
        .map_err(failed)
}

/// Write the board as it was to a PNG, or `only` some items of it, without the
/// background and also to a JPG. The dialog asked before replacing the name it
/// showed, so a name that still needs its ending replaces nothing. That also
/// keeps an export off a board.
fn write_picture(
    storage: Storage,
    doc: Document,
    path: PathBuf,
    only: Option<Vec<u64>>,
) -> Result<PathBuf, String> {
    let jpeg = only.is_some() && ["jpg", "jpeg"].iter().any(|e| has_extension(&path, e));
    let confirmed = jpeg || has_extension(&path, "png");
    let path = if jpeg {
        path
    } else {
        with_extension(path, "png")
    };
    let write = || -> Result<()> {
        let options = ExportOptions {
            only: only.as_deref(),
            jpeg,
            transparent: only.is_some(),
        };
        let picture = refdesk_render::export(&doc, &storage, &options)?;
        let mut out = platform::temp_beside(&path)?;
        out.write_all(&picture)?;
        out.as_file().sync_all()?;
        if confirmed {
            platform::replace(out, &path)
        } else {
            platform::persist_new(out, &path)
        }
    };
    match write() {
        Ok(()) => Ok(path),
        Err(e) => Err(format!("Could not export to {}: {e:#}", path.display())),
    }
}

/// The pictures that were asked for, folders gone through.
pub(super) struct Found {
    /// Each file with the place in its folder that it came from.
    pub files: Vec<(PathBuf, Option<String>)>,
    /// Folders that could not be read, and why.
    pub failed: Vec<String>,
    /// A folder was among what was asked for.
    pub folder: bool,
}

/// What the GTK editor takes from a folder, and the other pictures we can read.
const PICTURES: [&str; 11] = [
    "png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "tif", "tiff", "ico", "pdf",
];

/// As the GTK editor does it: files that were named are all taken; inside a
/// folder only pictures, and neither hidden entries, links nor `.refdesk`
/// folders. Without links there are no loops.
pub(super) fn find(paths: &[PathBuf], cancel: &AtomicBool) -> Found {
    // The folder that the places are told from. They are labels, so they never
    // start at the top of the disk.
    let base = match paths {
        [one] => one.is_dir().then_some(one.as_path()),
        [first, ..] => first.parent().and_then(|p| {
            p.ancestors()
                .find(|d| d.parent().is_some() && paths.iter().all(|p| p.starts_with(d)))
        }),
        [] => None,
    };
    let mut files = Vec::new();
    let mut failed = Vec::new();
    let mut dirs = Vec::new();
    for path in paths {
        if path.is_dir() {
            dirs.push(path.clone());
        } else {
            files.push(path.clone());
        }
    }
    let folder = !dirs.is_empty();
    while let Some(dir) = dirs.pop() {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        let entries = fs::read_dir(&dir).and_then(|entries| entries.collect::<Result<Vec<_>, _>>());
        let entries = match entries {
            Ok(entries) => entries,
            Err(e) => {
                failed.push(format!("{} ({e})", name_of(&dir)));
                continue;
            }
        };
        for entry in entries {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if entry.file_name().to_string_lossy().starts_with('.') || kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                if !has_extension(&path, "refdesk") {
                    dirs.push(path);
                }
            } else if kind.is_file() && PICTURES.iter().any(|e| has_extension(&path, e)) {
                files.push(path);
            }
        }
    }
    files.sort();
    let files = files
        .into_iter()
        .map(|path| {
            let place = base
                .and_then(|base| path.strip_prefix(base).ok())
                .map(platform::portable);
            (path, place)
        })
        .collect();
    Found {
        files,
        failed,
        folder,
    }
}

#[derive(Default)]
pub(super) struct Files {
    /// Refdesk's data folder, where the last board is noted. Only the real
    /// window has one, so that no test can write to the owner's.
    pub(super) home: Option<PathBuf>,
    /// The board noted last, or being noted.
    noted: PathBuf,
    noting: Option<Task<Result<(), String>>>,
    /// A picture being written.
    exporting: Option<Task<Result<PathBuf, String>>>,
}

impl Files {
    /// Whether closing has something here to wait for.
    pub(super) fn busy(&self) -> bool {
        self.noting.is_some() || self.exporting.is_some()
    }

    pub(super) fn exporting(&self) -> bool {
        self.exporting.is_some()
    }
}

impl BoardApp {
    /// From now on note in `home` which board the window has. The one it has
    /// now is left to whoever opened it: a board shown in place of the last one
    /// must not take its place. Earlier versions of its boards and a half-typed
    /// note are kept there too.
    pub(super) fn note_boards_in(&mut self, home: PathBuf) {
        // As boards name their place, to tell which are in there.
        let home = platform::canonical(&home).unwrap_or(home);
        let mut board = lock(&self.board);
        self.files.noted = board.root.clone();
        board.keep_versions(&home);
        self.drafts.start(&self.wake);
        self.drafts.of(&board);
        drop(board);
        self.files.home = Some(home);
    }

    /// Where to save something of the board on screen: beside it under its name.
    /// Nobody looks for their files in the data folder, where the workspace is.
    pub(super) fn near(&self, extension: &str) -> Near {
        let board = lock(&self.board);
        let hidden = self.files.home.as_ref();
        let hidden = hidden.is_some_and(|home| board.root.starts_with(home));
        let stem = board.root.file_stem().unwrap_or(board.root.as_os_str());
        Near {
            folder: board.root.parent().filter(|_| !hidden).map(Into::into),
            name: format!("{}.{extension}", stem.to_string_lossy()),
        }
    }

    /// A board dropped on its own is opened; everything else is added.
    pub(super) fn dropped(&mut self, paths: Vec<PathBuf>) {
        let board = |p: &PathBuf| {
            has_extension(p, "refdesk") || has_extension(p, "pur") || p.ends_with("board.json")
        };
        if !paths.iter().any(board) {
            let storage = lock(&self.board).storage.clone();
            self.add(paths, storage, true);
        } else if let [path] = &paths[..] {
            self.open(path.clone());
        } else {
            self.notices.push(Notice::Text(
                "Nothing was added. Drop a board on its own to open it.".into(),
            ));
        }
    }

    /// Make an empty board and go to it, the way another board is opened.
    pub(super) fn new_board(&mut self, path: PathBuf) {
        if self.opening.is_some() || self.leaving.is_some() {
            return;
        }
        self.error = None;
        let path = with_extension(path, "refdesk");
        let current = lock(&self.board).root.clone();
        let releases = self.releases.clone();
        self.opening = Some((
            name_of(&path),
            Task::start(&self.wake, move || create(&path, &current, &releases, None)),
        ));
    }

    /// Write the board `storage` belongs to under a new name and go there.
    pub(super) fn save_as(&mut self, storage: Storage, path: PathBuf) {
        // Whatever is on its way belongs to the board as it is about to be.
        let adding = self.adding.is_some() || !self.queued.is_empty() || self.clipboard.busy();
        let why = if !same_storage(&lock(&self.board).storage, &storage) {
            "Not saved as: another board was opened meanwhile."
        } else if adding {
            "Not saved as: files are still being added. Try again once they are there."
        } else if self.opening.is_some() || self.leaving.is_some() {
            "Not saved as: another board was being opened."
        } else {
            self.error = None;
            // Nothing may change between what is written and the switch to it.
            self.start_leaving(Leaving::SaveAs {
                path: with_extension(path, "refdesk"),
                task: None,
                close: false,
            });
            return;
        };
        self.notices.push(Notice::Text(why.into()));
    }

    fn poll_save_as(&mut self, ctx: &egui::Context) {
        let Some(Leaving::SaveAs { path, task, close }) = &mut self.leaving else {
            return;
        };
        let Some(running) = task else {
            let board = lock(&self.board);
            let from = Some((board.storage.clone(), board.snapshot()));
            let current = board.root.clone();
            drop(board);
            let (path, releases) = (path.clone(), self.releases.clone());
            *task = Some(Task::start(&self.wake, move || {
                create(&path, &current, &releases, from)
            }));
            return;
        };
        let Some(done) = running.poll() else {
            return;
        };
        let (name, mut close) = (name_of(path), *close);
        self.stay();
        // A window that was closing stays after a failure, so that it can be read.
        close &= matches!(done, Some(Opened::Ready(..) | Opened::Already));
        match done {
            Some(Opened::Ready(board, left)) => self.show(ctx, board, left),
            Some(Opened::Already) => {
                let shared = self.board.clone();
                self.save_now(&lock(&shared));
            }
            Some(Opened::Failed(why)) => self.notices.push(Notice::Text(why)),
            None => self.notices.push(Notice::Text(format!(
                "Saving as {name} failed unexpectedly."
            ))),
        }
        // Asked for while the file was being written.
        if close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }

    /// Over the board while it is written under its new name.
    pub(super) fn saving_as_dialog(&mut self, ctx: &egui::Context, name: &str) {
        let mut stay = false;
        dialog("leaving", "Save as").show(ctx, |ui| {
            ui.label(format!("Saving as {name}…"));
            stay = ui.button("Stay on this board").clicked();
        });
        if stay {
            self.stay();
            ctx.request_repaint();
        }
    }

    /// Write a picture of the board, or of `only` some items of it.
    pub(super) fn export(&mut self, storage: Storage, path: PathBuf, only: Option<Vec<u64>>) {
        let board = lock(&self.board);
        if !same_storage(&board.storage, &storage) {
            drop(board);
            self.notices.push(Notice::Text(
                "Not exported: another board was opened meanwhile.".into(),
            ));
            return;
        }
        let mut doc = board.snapshot();
        drop(board);
        // As it is on screen.
        doc.background = Some(self.widget.background(doc.background.as_deref()));
        self.files.exporting = Some(Task::start(&self.wake, move || {
            write_picture(storage, doc, path, only)
        }));
    }

    /// Take in what has been written, and note a board that is new here.
    pub(super) fn poll_files(&mut self, ctx: &egui::Context) {
        self.poll_save_as(ctx);
        if let Some(done) = self.files.exporting.as_ref().and_then(Task::poll) {
            self.files.exporting = None;
            let line = match done {
                Some(Ok(path)) => format!("Exported to {}", path.display()),
                other => {
                    // A window that was closing stays, so that this can be read.
                    if matches!(self.leaving, Some(Leaving::Close)) {
                        self.stay();
                    }
                    match other {
                        Some(Err(why)) => why,
                        _ => "Exporting failed unexpectedly.".into(),
                    }
                }
            };
            self.notices.push(Notice::Text(line));
        }
        if let Some(done) = self.files.noting.as_ref().and_then(Task::poll) {
            self.files.noting = None;
            if let Some(Err(why)) = done {
                self.notices.push(Notice::Text(why));
            }
        }
        // Whichever way the window got to another board. One note at a time.
        if let Some(home) = &self.files.home
            && self.files.noting.is_none()
        {
            let root = lock(&self.board).root.clone();
            if root != self.files.noted {
                self.files.noted = root.clone();
                let home = home.clone();
                self.files.noting = Some(Task::start(&self.wake, move || {
                    remember(&home, &root).map_err(|e| {
                        format!(
                            "Refdesk could not note that {} was opened last: {e:#}",
                            name_of(&root)
                        )
                    })
                }));
            }
        }
    }
}

/// Every data folder and board here is a temporary one. A window notes boards
/// only once a test names such a folder for it.
#[cfg(test)]
mod tests {
    use super::super::{
        Batch, Pick,
        tests::{app, board},
    };
    use super::*;
    use egui::{Key, Modifiers, ViewportCommand, ViewportEvent, ViewportId};
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_core::{Item, Shape};
    use std::{
        sync::{Arc, Mutex},
        thread,
        time::{Duration, Instant},
    };

    type Window = Harness<'static, BoardApp>;

    fn note(id: u64, bounds: [f64; 4]) -> Item {
        let shape = Shape::Note {
            text: "a".into(),
            min_height: None,
        };
        Item::new(id, shape, bounds, "#ffe4a1", 16.)
    }

    /// A packed board holding `items` at `path`.
    fn packed(path: &Path, items: Vec<Item>) {
        let stage = tempfile::tempdir().unwrap();
        let mut board = Board::open(stage.path().to_owned()).unwrap();
        board
            .change(|list| {
                list.extend(items);
                Ok(())
            })
            .unwrap();
        archive::create(path, &board).unwrap();
    }

    fn items_of(path: &Path) -> usize {
        Board::open_read_only(path).unwrap().doc.items.len()
    }

    fn canonical(path: &Path) -> PathBuf {
        platform::canonical(path).unwrap()
    }

    fn noted(home: &Path) -> Option<PathBuf> {
        serde_json::from_slice(&fs::read(home.join(LAST)).ok()?).ok()
    }

    fn until(h: &mut Window, what: &str, done: impl Fn(&BoardApp) -> bool) {
        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            h.step();
            if done(h.state()) {
                return;
            }
            assert!(Instant::now() < limit, "never happened: {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Until no dialog, board or file is on its way.
    fn idle(h: &mut Window) {
        until(h, "the work", |app| {
            app.dialog.is_none()
                && app.opening.is_none()
                && !matches!(app.leaving, Some(Leaving::SaveAs { .. }))
                && app.adding.is_none()
                && app.queued.is_empty()
                && !app.files.busy()
                && !lock(&app.board).save_pending()
        });
        // One more for what the last of it asked for.
        h.step();
        until(h, "the note", |app| !app.files.busy());
        h.run();
    }

    fn shows(h: &Window, part: &str) -> bool {
        h.query_all_by_label_contains(part).next().is_some()
    }

    fn root(h: &Window) -> PathBuf {
        lock(&h.state().board).root.clone()
    }

    fn count(h: &Window) -> usize {
        lock(&h.state().board).doc.items.len()
    }

    /// Every dialog from now on answers with `path`.
    fn choose(h: &mut Window, path: &Path) {
        let path = path.to_owned();
        h.state_mut().pick = Box::new(move |_| {
            let path = path.clone();
            Box::pin(async move { vec![path] })
        });
    }

    /// Pick `entry` in the Board menu and answer its dialog with `path`.
    fn menu(h: &mut Window, entry: &str, path: &Path) {
        choose(h, path);
        h.run();
        h.get_by_label("Board menu").click();
        h.run();
        h.get_by_label_contains(entry).click();
        h.step();
        h.step();
    }

    fn delete(h: &mut Window, id: u64) {
        lock(&h.state().board).selection = vec![id];
        h.key_press(Key::Delete);
        h.step();
    }

    /// Another program replaces `board.json`, so that saving fails.
    fn change_outside(folder: &Path) {
        let file = folder.join("board.json");
        fs::rename(&file, folder.join("kept.json")).unwrap();
        fs::write(file, b"someone else's").unwrap();
    }

    /// The window on the fixture board, noting boards in a folder of its own.
    fn window() -> (Window, tempfile::TempDir, tempfile::TempDir) {
        let (board, dir) = board();
        let home = tempfile::tempdir().unwrap();
        let mut h = app(board, &dir.path().join("live.sock"));
        h.state_mut().note_boards_in(home.path().to_owned());
        (h, dir, home)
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

    fn drop_files(h: &mut Window, files: &[&Path]) {
        for file in files {
            let file = Arc::new(Dropped(file.to_path_buf()));
            h.input_mut().dropped_files.push(file);
        }
        h.step();
    }

    fn picture(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::RgbaImage::new(8, 6).save(path).unwrap();
    }

    #[test]
    fn a_start_without_a_board_makes_the_workspace_once() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path().join("data");
        let (mut board, notices) = startup(&home).unwrap();
        assert_eq!(board.root, canonical(&home.join(DEFAULT)));
        assert!(notices.is_empty(), "{notices:?}");
        board
            .change(|items| {
                items.push(note(1, [0., 0., 100., 50.]));
                Ok(())
            })
            .unwrap();
        drop(board);
        let (again, _) = startup(&home).unwrap();
        assert_eq!(again.doc.items.len(), 1);
    }

    #[test]
    fn a_start_without_a_board_reopens_the_last_one() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let last = home.join("last.refdesk");
        packed(&last, vec![note(1, [0., 0., 100., 50.])]);
        remember(home, &canonical(&last)).unwrap();
        // Written as the GTK editor does it, which reads it too.
        let text = serde_json::to_string(&canonical(&last)).unwrap();
        assert_eq!(fs::read_to_string(home.join(LAST)).unwrap(), text);
        let (board, notices) = startup(home).unwrap();
        assert_eq!(board.root, canonical(&last));
        assert!(notices.is_empty(), "{notices:?}");
        assert!(!home.join(DEFAULT).exists());
    }

    #[test]
    fn a_last_board_that_cannot_be_opened_is_said_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let missing = home.join("gone.refdesk");
        let damaged = home.join("bad.refdesk");
        fs::write(&damaged, "not a board").unwrap();
        let locked = home.join("held.refdesk");
        packed(&locked, vec![note(1, [0., 0., 100., 50.])]);
        let holder = Board::open(locked.clone()).unwrap();
        let bare = home.join("bare");
        fs::create_dir(&bare).unwrap();
        for (path, why) in [
            (&missing, "There is no board at"),
            (&damaged, "bad.refdesk is damaged"),
            (&locked, "held.refdesk is already open somewhere else"),
            (&bare, "There is no board at"),
        ] {
            remember(home, path).unwrap();
            let before = fs::read(path).ok();
            let new = !home.join(DEFAULT).exists();
            let (board, notices) = startup(home).unwrap();
            assert_eq!(board.root, canonical(&home.join(DEFAULT)), "{path:?}");
            let shown = if new { "a new " } else { "" };
            let shown = format!("Showing {shown}{DEFAULT} instead of the last board. {why}");
            assert!(notices[0].starts_with(&shown), "{notices:?}");
            assert_eq!(fs::read(path).ok(), before, "{path:?}");
            // It stays the last board, to come back once it can.
            assert_eq!(noted(home).as_ref(), Some(path));
        }
        assert!(!missing.exists());
        assert_eq!(fs::read_dir(&bare).unwrap().count(), 0);
        drop(holder);
    }

    #[test]
    fn a_workspace_that_cannot_be_opened_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let default = home.join(DEFAULT);
        fs::write(&default, "not a board").unwrap();
        let failure = |home: &Path| match startup(home) {
            Ok((board, _)) => panic!("opened {}", board.root.display()),
            Err((message, _)) => message,
        };
        let damaged = "Workspace.refdesk is damaged";
        assert!(failure(home).starts_with(damaged));
        // Also when it was the last board, and said only once.
        remember(home, &canonical(&default)).unwrap();
        assert_eq!(failure(home).matches(damaged).count(), 1);
        // With another last board that fails too, both are said.
        remember(home, &home.join("gone.refdesk")).unwrap();
        let both = failure(home);
        assert!(both.starts_with("There is no board at"), "{both}");
        assert!(both.contains(damaged), "{both}");
        assert_eq!(fs::read(&default).unwrap(), b"not a board");
    }

    #[test]
    fn the_oldest_gtk_board_is_copied_into_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let mut old = Board::open(home.to_owned()).unwrap();
        old.change(|items| {
            items.push(note(1, [0., 0., 100., 50.]));
            Ok(())
        })
        .unwrap();
        drop(old);
        let before = fs::read(home.join("board.json")).unwrap();
        let (board, _) = startup(home).unwrap();
        assert_eq!(board.root, canonical(&home.join(DEFAULT)));
        assert_eq!(board.doc.items.len(), 1);
        assert_eq!(fs::read(home.join("board.json")).unwrap(), before);
    }

    #[test]
    fn a_new_board_is_shown_and_reopened_next_time() {
        let (mut h, dir, home) = window();
        assert_eq!(noted(home.path()), None, "the first board is its opener's");
        delete(&mut h, 1);
        // The ending is added.
        menu(&mut h, "New…", &dir.path().join("fresh"));
        idle(&mut h);
        let fresh = canonical(&dir.path().join("fresh.refdesk"));
        assert_eq!(root(&h), fresh);
        assert_eq!(count(&h), 0);
        assert_eq!(items_of(dir.path()), 2, "the board left behind is on disk");
        assert_eq!(noted(home.path()), Some(fresh.clone()));
        drop(h);
        // Its lock is let go on another thread.
        let limit = Instant::now() + Duration::from_secs(20);
        while project_lock::project(&fresh).is_err() {
            assert!(Instant::now() < limit);
            thread::sleep(Duration::from_millis(1));
        }
        let (board, notices) = startup(home.path()).unwrap();
        assert_eq!(board.root, fresh);
        assert!(notices.is_empty(), "{notices:?}");
    }

    #[test]
    fn a_new_board_does_not_leave_unsaved_work_without_asking() {
        let (mut h, dir, home) = window();
        change_outside(dir.path());
        delete(&mut h, 1);
        menu(&mut h, "New…", &dir.path().join("fresh.refdesk"));
        until(&mut h, "the question", |app| {
            app.leaving.is_some() && !lock(&app.board).save_pending()
        });
        h.run();
        assert!(shows(&h, "Open without saving"));
        h.get_by_label("Stay on this board").click();
        h.run();
        assert_eq!(root(&h), canonical(dir.path()));
        assert_eq!(count(&h), 2);
        assert_eq!(noted(home.path()), None);
    }

    #[test]
    fn new_and_save_as_never_replace_a_file_or_take_one_in_use() {
        let (mut h, dir, home) = window();
        let taken = dir.path().join("taken.refdesk");
        fs::write(&taken, b"mine").unwrap();
        let held = dir.path().join("held.refdesk");
        packed(&held, Vec::new());
        let holder = Board::open(held.clone()).unwrap();
        let before = fs::read(&held).unwrap();
        for entry in ["New…", "Save as…"] {
            for (path, why) in [
                (&taken, "already exists"),
                (&held, "is open in another window"),
            ] {
                menu(&mut h, entry, path);
                idle(&mut h);
                assert!(shows(&h, why), "{entry} {why}");
                assert_eq!(root(&h), canonical(dir.path()));
                h.get_by_label("Dismiss").click();
                h.run();
            }
        }
        assert_eq!(fs::read(&taken).unwrap(), b"mine");
        assert_eq!(fs::read(&held).unwrap(), before);
        drop(holder);
        assert_eq!(noted(home.path()), None);
        // Edits and AIs are welcome again.
        assert!(!h.state().refuse.load(Ordering::SeqCst));
        delete(&mut h, 1);
        assert_eq!(count(&h), 2);
    }

    #[test]
    fn the_board_on_screen_is_not_made_anew_and_saving_as_it_saves_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mine.refdesk");
        packed(&path, vec![note(1, [0., 0., 100., 50.])]);
        let board = Board::open(path.clone()).unwrap();
        let mut h = app(board, &dir.path().join("live.sock"));
        menu(&mut h, "New…", &path);
        idle(&mut h);
        assert!(shows(&h, "mine.refdesk is the board on screen"));
        assert_eq!(items_of(&path), 1);
        // Only the view has changed, which waits for a save.
        lock(&h.state().board).doc.view.center = [5., 6.];
        menu(&mut h, "Save as…", &dir.path().join("mine"));
        idle(&mut h);
        assert_eq!(root(&h), canonical(&path));
        let saved = Board::open_read_only(&path).unwrap();
        assert_eq!(saved.doc.view.center, [5., 6.]);
        assert!(!lock(&h.state().board).can_undo());
    }

    #[test]
    fn save_as_moves_the_window_to_the_new_file() {
        let (mut h, dir, home) = window();
        let path = dir.path().join("Study.refdesk");
        menu(&mut h, "Save as…", &path);
        idle(&mut h);
        assert_eq!(root(&h), canonical(&path));
        assert_eq!(count(&h), 3);
        assert_eq!(noted(home.path()), Some(canonical(&path)));
        delete(&mut h, 1);
        idle(&mut h);
        assert_eq!(items_of(&path), 2);
        assert_eq!(items_of(dir.path()), 3, "the old board is as it was");
    }

    #[test]
    fn save_as_rescues_a_board_that_cannot_be_saved() {
        let (mut h, dir, _home) = window();
        change_outside(dir.path());
        delete(&mut h, 1);
        until(&mut h, "the failure", |app| app.failed.is_some());
        let path = dir.path().join("rescued.refdesk");
        // No question: the changes go with the person.
        menu(&mut h, "Save as…", &path);
        idle(&mut h);
        assert_eq!(root(&h), canonical(&path));
        assert_eq!(items_of(&path), 2);
        assert!(!shows(&h, "Not saved:"));
    }

    #[test]
    fn save_as_that_cannot_be_written_stays() {
        let (mut h, dir, home) = window();
        menu(&mut h, "Save as…", &dir.path().join("nowhere/a.refdesk"));
        idle(&mut h);
        assert!(shows(&h, "Could not save to"));
        assert_eq!(root(&h), canonical(dir.path()));
        assert!(!h.state().refuse.load(Ordering::SeqCst));
        assert_eq!(noted(home.path()), None);
    }

    fn ask_to_close(h: &mut Window) -> Vec<ViewportCommand> {
        let input = h.input_mut().viewports.get_mut(&ViewportId::ROOT);
        input.unwrap().events.push(ViewportEvent::Close);
        h.step();
        h.output().viewport_output[&ViewportId::ROOT]
            .commands
            .clone()
    }

    #[test]
    fn closing_waits_for_save_as() {
        let (mut h, dir, home) = window();
        let path = dir.path().join("late.refdesk");
        let storage = lock(&h.state().board).storage.clone();
        h.state_mut().save_as(storage, path.clone());
        assert!(
            h.state().refuse.load(Ordering::SeqCst),
            "no edits meanwhile"
        );
        let sent = ask_to_close(&mut h);
        assert!(sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
        // The harness does not act on the close that is asked for again.
        until(&mut h, "the new board", |app| app.leaving.is_none());
        assert_eq!(items_of(&path), 3);
        idle(&mut h);
        let sent = ask_to_close(&mut h);
        assert!(!sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
        assert_eq!(noted(home.path()), Some(canonical(&path)));
    }

    #[test]
    fn a_save_as_given_up_on_does_not_lock_its_file_against_us() {
        let (mut h, dir, _home) = window();
        let path = dir.path().join("late.refdesk");
        // A board this window left a moment ago still has the lock.
        let ours = project_lock::project(&path).unwrap();
        let (go, held) = std::sync::mpsc::channel::<()>();
        h.state_mut().releases.add(move || {
            let _ = held.recv();
            drop(ours);
        });
        let storage = lock(&h.state().board).storage.clone();
        h.state_mut().save_as(storage, path.clone());
        for _ in 0..5 {
            h.step();
        }
        assert!(shows(&h, "Saving as late.refdesk"));
        h.get_by_label("Stay on this board").click();
        h.run();
        assert_eq!(root(&h), canonical(dir.path()));

        h.state_mut().open(path.clone());
        drop(go);
        idle(&mut h);
        assert_eq!(root(&h), canonical(&path));
        assert_eq!(count(&h), 3);
    }

    /// A window on a board with these items, and the folder to export to.
    fn exporting(items: Vec<Item>) -> (Window, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("board.refdesk");
        packed(&path, items);
        let board = Board::open(path).unwrap();
        (app(board, &dir.path().join("live.sock")), dir)
    }

    fn size(path: &Path) -> (u32, u32) {
        let picture = image::load_from_memory(&fs::read(path).unwrap()).unwrap();
        (picture.width(), picture.height())
    }

    fn export_to(h: &mut Window, path: &Path) {
        choose(h, path);
        h.key_press_modifiers(Modifiers::COMMAND, Key::E);
        h.step();
        idle(h);
    }

    #[test]
    fn export_writes_the_board_as_a_png_within_the_limits() {
        let mut far = note(2, [90_000., 0., 100., 100.]);
        far.hidden = true;
        let (mut h, dir) = exporting(vec![note(1, [0., 0., 1000., 500.]), far]);
        let out = dir.path().join("small.png");
        fs::write(&out, "replaced, as the dialog asked").unwrap();
        export_to(&mut h, &out);
        // Twice the board's size at most, with a margin of 48; nothing of the
        // hidden note.
        assert_eq!(size(&out), (2096, 1096));
        assert!(shows(&h, "Exported to"));

        let (mut h, dir) = exporting(vec![note(1, [0., 0., 8000., 1000.])]);
        let out = dir.path().join("large.png");
        export_to(&mut h, &out);
        assert_eq!(size(&out), (3296, 496));
    }

    #[test]
    fn save_as_picture_writes_only_the_selection() {
        let mut other = note(2, [1000., 0., 100., 100.]);
        other.color = "#89bfff".into();
        let (mut h, dir) = exporting(vec![note(1, [0., 0., 100., 50.]), other]);
        let save = |h: &mut Window, name: &str| {
            let path = dir.path().join(name);
            choose(h, &path);
            lock(&h.state().board).selection = vec![1];
            let at = h.state().widget.rect().center();
            h.state_mut().menu.show_at(at);
            h.run();
            h.get_by_label("Save as picture…").click();
            h.step();
            idle(h);
            path
        };
        let png = save(&mut h, "one.png");
        assert_eq!(size(&png), (296, 196));
        let picture = image::open(&png).unwrap().into_rgba8();
        assert_eq!(picture.get_pixel(0, 0).0, [0; 4], "no background");
        assert_eq!(picture.get_pixel(240, 140).0, [255, 228, 161, 255]);
        for name in ["one.jpg", "two.JPEG"] {
            let bytes = fs::read(save(&mut h, name)).unwrap();
            assert!(bytes.starts_with(&[0xff, 0xd8, 0xff]), "{name}");
        }
        // Without an ending it is a PNG.
        save(&mut h, "three");
        size(&dir.path().join("three.png"));
        // The whole board stays a PNG.
        export_to(&mut h, &dir.path().join("all.jpg"));
        assert_eq!(size(&dir.path().join("all.jpg.png")), (2296, 296));
    }

    #[test]
    fn dialogs_start_beside_the_board_but_not_in_the_data_folder() {
        let (mut h, dir) = exporting(vec![note(1, [0., 0., 100., 50.])]);
        let folder = Some(canonical(dir.path()));
        let near = |folder: &Option<PathBuf>, name: &str| Near {
            folder: folder.clone(),
            name: name.into(),
        };
        assert_eq!(h.state().near("png"), near(&folder, "board.png"));
        h.state_mut().note_boards_in(dir.path().to_owned());
        assert_eq!(h.state().near("png"), near(&None, "board.png"));
    }

    #[test]
    fn export_replaces_no_file_the_dialog_did_not_name() {
        let (mut h, dir) = exporting(vec![note(1, [0., 0., 100., 50.])]);
        let kept = dir.path().join("picture.png");
        fs::write(&kept, "mine").unwrap();
        export_to(&mut h, &dir.path().join("picture"));
        assert_eq!(fs::read(&kept).unwrap(), b"mine");
        assert!(shows(&h, "Could not export to"));
        // A board that is picked gets a picture beside it.
        let board = dir.path().join("board.refdesk");
        export_to(&mut h, &board);
        assert_eq!(items_of(&board), 1);
        size(&dir.path().join("board.refdesk.png"));
    }

    #[test]
    fn a_failed_export_is_reported_and_keeps_a_closing_window() {
        let (mut h, dir) = exporting(Vec::new());
        export_to(&mut h, &dir.path().join("nowhere/a.png"));
        assert!(shows(&h, "Could not export to"));
        h.get_by_label("Dismiss").click();
        h.run();

        let storage = lock(&h.state().board).storage.clone();
        h.state_mut()
            .export(storage, dir.path().join("nowhere/b.png"), None);
        let sent = ask_to_close(&mut h);
        assert!(sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
        idle(&mut h);
        assert!(h.state().leaving.is_none() && !h.state().may_close);
        assert!(shows(&h, "b.png"));
    }

    #[test]
    fn a_folder_of_pictures_is_added_and_what_is_skipped_is_counted() {
        let (mut h, dir, _home) = window();
        let folder = dir.path().join("refs");
        picture(&folder.join("a.png"));
        picture(&folder.join("sub/deeper/b.PNG"));
        picture(&folder.join(".hidden.png"));
        picture(&folder.join(".more/c.png"));
        picture(&folder.join("board.refdesk/d.png"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(folder.join("a.png"), folder.join("link.png")).unwrap();
            std::os::unix::fs::symlink(&folder, folder.join("loop")).unwrap();
        }
        fs::write(folder.join("broken.png"), "no picture").unwrap();
        fs::write(folder.join("notes.txt"), "not taken").unwrap();

        choose(&mut h, &folder);
        h.key_press_modifiers(Modifiers::COMMAND, Key::I);
        h.step();
        idle(&mut h);
        assert_eq!(count(&h), 5);
        assert!(shows(&h, "Imported 2 · 1 skipped. The first: broken.png"));
        let sources: Vec<String> = lock(&h.state().board)
            .doc
            .items
            .iter()
            .filter_map(|i| match &i.shape {
                Shape::Image(picture) => picture.source.clone(),
                _ => None,
            })
            .collect();
        assert_eq!(sources, ["a.png", "sub/deeper/b.PNG"]);
        lock(&h.state().board).history(false).unwrap();
        assert_eq!(count(&h), 3, "one step");

        let empty = dir.path().join("empty");
        fs::create_dir(&empty).unwrap();
        menu(&mut h, "Add folder…", &empty);
        idle(&mut h);
        assert!(shows(&h, "No supported images found."));
        // A folder that is dropped is gone through too.
        drop_files(&mut h, &[&folder]);
        idle(&mut h);
        assert_eq!(count(&h), 5);
    }

    #[test]
    fn files_without_a_path_are_added_and_leave_nothing_behind() {
        let (mut h, _dir, _home) = window();
        let mut png = std::io::Cursor::new(Vec::new());
        let picture = image::RgbaImage::new(8, 6);
        picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let read = Arc::new(Mutex::new(Vec::new()));
        let seen = read.clone();
        h.state_mut().importer = Arc::new(move |storage, path| {
            lock(&seen).push(path.to_owned());
            refdesk_engine::assets::import(storage, path, None)
        });
        let names = [
            r"..\..\x.png",
            "/etc/x.png",
            "../..",
            "a:b\n.png",
            "NUL.png",
        ];
        let mut loose: Vec<_> = names
            .iter()
            .map(|name| (name.to_string(), Ok(png.get_ref().clone())))
            .collect();
        loose.push(("gone.png".into(), Err("it could not be read".into())));
        let storage = lock(&h.state().board).storage.clone();
        let batch = Batch {
            loose,
            ..Batch::of(Vec::new(), false)
        };
        h.state_mut().add_batch(batch, storage);
        idle(&mut h);
        assert_eq!(count(&h), 8);
        assert!(shows(&h, "Not added: gone.png (it could not be read)"));
        let read = std::mem::take(&mut *lock(&read));
        let root = read[0].parent().unwrap().parent().unwrap();
        let safe = ["x.png", "x.png", "Picture", "a_b_.png", "NUL.png"];
        for (n, name) in safe.iter().enumerate() {
            assert_eq!(read[n], root.join(n.to_string()).join(name));
        }
        assert!(!root.exists());
        lock(&h.state().board).history(false).unwrap();
        assert_eq!(count(&h), 3, "one step");
    }

    #[test]
    fn a_dropped_board_is_opened() {
        let (mut h, dir, home) = window();
        let next = dir.path().join("next.refdesk");
        packed(&next, Vec::new());
        drop_files(&mut h, &[&next]);
        idle(&mut h);
        assert_eq!(root(&h), canonical(&next));
        assert_eq!(noted(home.path()), Some(canonical(&next)));

        // A board folder too, by itself or by its board.json.
        let folder = dir.path().join("folder");
        Board::open(folder.clone()).unwrap().save().unwrap();
        for dropped in [folder.clone(), folder.join("board.json")] {
            drop_files(&mut h, &[&next]);
            idle(&mut h);
            drop_files(&mut h, &[&dropped]);
            idle(&mut h);
            assert_eq!(root(&h), canonical(&folder), "{dropped:?}");
        }
    }

    #[test]
    fn a_board_dropped_with_other_files_does_nothing() {
        let (mut h, dir, _home) = window();
        let next = dir.path().join("next.refdesk");
        packed(&next, Vec::new());
        let file = dir.path().join("a.png");
        picture(&file);
        drop_files(&mut h, &[&file, &next]);
        idle(&mut h);
        assert!(shows(&h, "Drop a board on its own to open it."));
        assert_eq!(root(&h), canonical(dir.path()));
        assert_eq!(count(&h), 3);
        // Pictures alone are added as before.
        drop_files(&mut h, &[&file]);
        idle(&mut h);
        assert_eq!(count(&h), 4);
    }

    #[test]
    fn save_as_waits_for_files_on_the_way() {
        let (mut h, dir, _home) = window();
        let file = dir.path().join("a.png");
        picture(&file);
        let (go, held) = std::sync::mpsc::channel::<()>();
        let held = Mutex::new(held);
        h.state_mut().importer = Arc::new(move |storage, path| {
            let _ = lock(&held).recv_timeout(Duration::from_secs(20));
            refdesk_engine::assets::import(storage, path, None)
        });
        drop_files(&mut h, &[&file]);
        let path = dir.path().join("early.refdesk");
        choose(&mut h, &path);
        h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::S);
        h.step();
        until(&mut h, "the dialog", |app| app.dialog.is_none());
        h.step();
        assert!(shows(&h, "files are still being added"));
        assert!(!path.exists());
        drop(go);
        idle(&mut h);
        assert_eq!(count(&h), 4);
    }

    #[test]
    fn the_keys_ask_for_what_gtk_asks_for() {
        let (board, dir) = board();
        let mut h = app(board, &dir.path().join("live.sock"));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        h.state_mut().pick = Box::new(move |pick| {
            lock(&seen).push(pick);
            Box::pin(async { Vec::new() })
        });
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        for (modifiers, key) in [
            (shift, Key::O),
            (shift, Key::S),
            (Modifiers::COMMAND, Key::O),
            (Modifiers::COMMAND, Key::I),
            (Modifiers::COMMAND, Key::E),
        ] {
            h.key_press_modifiers(modifiers, key);
            h.step();
            until(&mut h, "the dialog", |app| app.dialog.is_none());
        }
        let expected = [
            Pick::Board,
            Pick::SaveAs(h.state().near("refdesk")),
            Pick::Files,
            Pick::Folder,
            Pick::Export(h.state().near("png")),
        ];
        assert_eq!(*lock(&asked), expected);

        // Not while a comment is typed.
        super::super::tests::begin_comment(&mut h);
        h.key_press_modifiers(Modifiers::COMMAND, Key::I);
        h.run();
        assert_eq!(lock(&asked).len(), 5);
    }
}
