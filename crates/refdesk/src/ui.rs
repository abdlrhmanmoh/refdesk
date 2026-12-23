//! The desktop shell: toolbar and status around the shared board widget
//! (`refdesk-ui`), with the engine board adapted to it and the live MCP
//! server attached. Comment editing is not in the window yet;
//! those items arrive through MCP ops.
//!
//! The window thread leaves disk work to others (`jobs` and the engine's save
//! thread), under these rules:
//! - A failed save stays on screen until one succeeds.
//! - A board is left, to close or to open another, only once it is on disk or
//!   the person says to leave it anyway. AI edits are refused meanwhile.
//! - Files being added go to the board they were dropped or chosen for, all of
//!   one batch as one undo step, and nowhere if another board is opened.

use crate::host::{BoardHost, Desk, Wake, Waking, same_storage};
use refdesk_core::{Assets, Edit, Item, Pt, View};
use refdesk_engine::{archive::Storage, assets, board::Board, data_dir, platform};
use refdesk_ui::{BoardSource, BoardWidget, Command, Surface, Tool, commands};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

mod actions;
mod clipboard;
#[cfg(test)]
mod crop_pick;
mod eyedropper;
mod files;
#[cfg(test)]
mod flows;
mod jobs;
mod menu;
mod navigator;
#[cfg(test)]
mod notes;
mod toast;

pub use files::{remember, startup};

use actions::Action;
use clipboard::Clipboard;
use eyedropper::Eyedropper;
use files::Files;
use jobs::{Added, Adding, Importer, Opened, Opener, Pick, Picking, Releases, Task, block_on};
use menu::Menu;
use navigator::Navigator;
use toast::Toast;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The six inks of the GTK editor.
const COLORS: [&str; 6] = [
    refdesk_core::CORAL,
    refdesk_core::PAPER,
    "#8ae0b4",
    "#89bfff",
    "#c9a4ff",
    "#f5f5f3",
];

/// The engine board as the shared widget sees it.
struct EngineSource<'a> {
    board: &'a mut Board,
    error: &'a mut Option<String>,
}

impl EngineSource<'_> {
    fn note(&mut self, result: anyhow::Result<()>) {
        if let Err(e) = result {
            *self.error = Some(format!("{e:#}"));
        }
    }
}

impl BoardSource for EngineSource<'_> {
    fn items(&self) -> &Arc<Vec<Item>> {
        &self.board.doc.items
    }
    fn view(&self) -> View {
        self.board.doc.view
    }
    fn set_view(&mut self, view: View) {
        self.board.doc.view = view;
    }
    fn background(&self) -> Option<String> {
        self.board.doc.background.clone()
    }
    fn selection(&self) -> &[u64] {
        &self.board.selection
    }
    fn select(&mut self, ids: &[u64], add: bool) {
        self.board.select(ids, add);
    }
    fn toggle(&mut self, id: u64) {
        self.board.toggle(id);
    }
    fn apply(&mut self, edit: Edit) {
        let result = self.board.apply_edit(edit).map(|_| ());
        self.note(result);
    }
    fn fit(&mut self) {
        let result = self.board.focus(None);
        self.note(result);
    }
    fn focus_item(&mut self, id: u64) {
        let result = self.board.focus(Some(id));
        self.note(result);
    }
    fn set_screen_size(&mut self, size: Pt) {
        self.board.screen = size;
    }
    // Nothing is saved when a pan or zoom ends: the view goes with the next
    // edit, Ctrl+S or closing.
}

pub struct BoardApp {
    board: Arc<Mutex<Board>>,
    say: Arc<Mutex<String>>,
    desk: Arc<Desk>,
    /// What is typed for the AI and not yet sent.
    ask: String,
    widget: BoardWidget,
    assets: Arc<dyn Assets>,
    error: Option<String>,
    /// Known from the first frame on; other threads wake the window with it.
    window: Arc<OnceLock<egui::Context>>,
    wake: Arc<Wake>,
    /// Tells the MCP server that an edit would now be lost.
    refuse: Arc<AtomicBool>,
    pick: Box<dyn FnMut(Pick) -> Picking>,
    opener: Opener,
    importer: Importer,
    /// Why the last save failed, until one succeeds.
    failed: Option<String>,
    /// Revision and view as they are on disk since the board was opened.
    opened_as: (u64, [f64; 3]),
    /// The last copy asked for: where it is and of which revision, or why not.
    copy: Option<Result<(PathBuf, u64), String>>,
    notices: Vec<Notice>,
    /// A dialog that is up.
    dialog: Option<(Asked, Task<Vec<PathBuf>>)>,
    /// The name of the board being opened.
    opening: Option<(String, Task<Opened>)>,
    /// Boards let go of, which the next open has to wait for.
    releases: Releases,
    /// Tab hides the toolbar and status for a clean look at the board.
    hidden: bool,
    adding: Option<Adding>,
    /// Files waiting for the ones before them, each batch with its board and
    /// place, and whether it was dropped.
    queued: VecDeque<(Vec<PathBuf>, Storage, Pt, bool)>,
    copying: Option<(u64, Task<Result<PathBuf, String>>)>,
    /// Copied items and pasted pictures, through the system clipboard.
    clipboard: Clipboard,
    /// The right-click menu of the selection.
    menu: Menu,
    eyedropper: Eyedropper,
    toast: Toast,
    /// The last board, and a picture being exported.
    files: Files,
    /// The Find dialog, while it is up.
    navigator: Option<Navigator>,
    leaving: Option<Leaving>,
    may_close: bool,
    /// The server's end, for tests to call as several AIs at once.
    #[cfg(test)]
    host: Arc<Waking>,
    _server: Option<refdesk_mcp::Server>,
}

/// What a dialog was opened for.
enum Asked {
    Open,
    Add,
    /// A copy of the board with these files.
    Copy(Storage),
    New,
    Folder,
    /// The board with these files under a new name, or as a picture.
    SaveAs(Storage),
    Export(Storage),
}

/// One line for the person, until they dismiss it.
#[derive(PartialEq)]
enum Notice {
    Text(String),
    /// Items of this board could not be read.
    Damaged,
}

/// Leaving the board on screen, which first has to be on disk.
enum Leaving {
    Close,
    /// For another board, and what converting it left out.
    Open(Box<Board>, Option<String>),
    /// For the same board under a new name, once that is written. `close` is
    /// set when the window was asked to close meanwhile.
    SaveAs {
        path: PathBuf,
        task: Option<Task<Opened>>,
        close: bool,
    },
}

/// What the person answers while a board is being left or cannot be saved.
enum Choice {
    Retry,
    Copy,
    Discard,
    DontAdd,
    Stay,
}

fn revision_and_view(board: &Board) -> (u64, [f64; 3]) {
    let view = board.doc.view;
    (
        board.doc.revision,
        [view.center[0], view.center[1], view.zoom],
    )
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// What a failed save means for the person.
fn not_saved(name: &str, error: &str) -> String {
    let why = if error.contains("Project changed outside Refdesk") {
        format!("another program changed {name}")
    } else {
        format!("Refdesk could not write {name}")
    };
    format!(
        "Not saved: {why}. Your latest changes are only in this window. \
         “Save a copy…” keeps them in a new file."
    )
}

/// What became of a board that was read with damage.
fn damaged(board: &Board) -> String {
    let name = name_of(&board.root);
    let what = match board.lost {
        1 => format!("1 damaged item in {name} could not be read and is not shown."),
        n => format!("{n} damaged items in {name} could not be read and are not shown."),
    };
    match board.rescue_copy() {
        Some(copy) => format!("{what} The original is kept at {}.", copy.display()),
        None => format!(
            "{what} The file is unchanged so far; before saving over it, Refdesk copies it aside."
        ),
    }
}

fn discard_elsewhere(storage: Storage, items: Vec<Item>) {
    if !items.is_empty() {
        thread::spawn(move || assets::discard(&storage, &items));
    }
}

impl BoardApp {
    /// `notices` are told to the person, such as what a conversion left out.
    pub fn with_notice(board: Board, notices: Vec<String>) -> Self {
        let home = data_dir();
        let mut app = Self::with_socket(board, &home.join("ipc").join("live.sock"));
        app.note_boards_in(home);
        app.notices.extend(notices.into_iter().map(Notice::Text));
        app
    }

    fn with_socket(mut board: Board, socket: &Path) -> Self {
        let error = board.background_saves().err().map(|e| format!("{e:#}"));
        let opened_as = revision_and_view(&board);
        let notices = if board.lost > 0 {
            vec![Notice::Damaged]
        } else {
            Vec::new()
        };
        let assets: Arc<dyn Assets> = Arc::new(board.storage.clone());
        let say = Arc::new(Mutex::new(String::new()));
        let desk = Arc::new(Desk::new(&board));
        let shared = Arc::new(Mutex::new(board));
        let window = Arc::new(OnceLock::<egui::Context>::new());
        let ctx = window.clone();
        let wake = Wake::new(move || {
            if let Some(ctx) = ctx.get() {
                ctx.request_repaint();
            }
        });
        let refuse = Arc::new(AtomicBool::new(false));
        let host = Arc::new(Waking {
            host: BoardHost {
                board: shared.clone(),
                say: say.clone(),
            },
            desk: desk.clone(),
            wake: wake.clone(),
            leaving: refuse.clone(),
            #[cfg(test)]
            meanwhile: Mutex::default(),
        });
        #[cfg(test)]
        let tests_host = host.clone();
        let mut server = refdesk_mcp::Server::new(host);
        if let Err(e) = server.listen_socket(socket) {
            eprintln!("MCP socket: {e:#}");
        }
        Self {
            board: shared,
            say,
            desk,
            ask: String::new(),
            widget: BoardWidget::new(),
            assets,
            error,
            window,
            wake,
            refuse,
            pick: Box::new(jobs::system_dialog),
            opener: Arc::new(crate::open_board_reporting),
            importer: Arc::new(|storage, path| assets::import(storage, path, None)),
            failed: None,
            opened_as,
            copy: None,
            notices,
            dialog: None,
            opening: None,
            releases: Releases::default(),
            hidden: false,
            adding: None,
            queued: VecDeque::new(),
            copying: None,
            clipboard: Clipboard::default(),
            menu: Menu::default(),
            eyedropper: Eyedropper::default(),
            toast: Toast::default(),
            files: Files::default(),
            navigator: None,
            leaving: None,
            may_close: false,
            #[cfg(test)]
            host: tests_host,
            _server: Some(server),
        }
    }

    /// One line for the AI. Nothing else the person does calls one.
    fn ask_ai(&mut self, ui: &mut egui::Ui) {
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.ask)
                .id(ask_field())
                .hint_text("Message to the AI")
                .char_limit(1000)
                .desired_width(260.),
        );
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button("Ask AI").clicked() || entered {
            self.desk.ask(&lock(&self.board), &self.ask);
            self.ask.clear();
        }
        if self.desk.kept() {
            ui.weak("Kept: no AI is waiting")
                .on_hover_text("An AI gets it the next time it looks. Ask yours to look.");
        }
    }
}

/// Opening boards and adding files.
impl BoardApp {
    /// Put up a dialog, one at a time.
    fn ask_for(&mut self, asked: Asked, pick: Pick) {
        if self.dialog.is_none() {
            let picking = (self.pick)(pick);
            self.dialog = Some((asked, Task::start(&self.wake, || block_on(picking))));
        }
    }

    fn poll_dialog(&mut self) {
        let Some(files) = self.dialog.as_ref().and_then(|(_, task)| task.poll()) else {
            return;
        };
        let Some((asked, _)) = self.dialog.take() else {
            return;
        };
        let files = files.unwrap_or_default();
        let Some(first) = files.first().cloned() else {
            return;
        };
        match asked {
            Asked::Open => self.open(first),
            Asked::Add | Asked::Folder => self.add(files, false),
            Asked::Copy(storage) => self.write_copy(storage, first),
            Asked::New => self.new_board(first),
            Asked::SaveAs(storage) => self.save_as(storage, first),
            Asked::Export(storage) => self.export(storage, first),
        }
    }

    fn open(&mut self, path: PathBuf) {
        if self.opening.is_some() || self.leaving.is_some() {
            return;
        }
        self.error = None;
        let name = name_of(&path);
        let current = lock(&self.board).root.clone();
        let (opener, releases) = (self.opener.clone(), self.releases.clone());
        self.opening = Some((
            name,
            Task::start(&self.wake, move || {
                jobs::open(&path, &current, &releases, &opener)
            }),
        ));
    }

    fn poll_opening(&mut self) {
        let Some(opened) = self.opening.as_ref().and_then(|(_, task)| task.poll()) else {
            return;
        };
        let Some((name, _)) = self.opening.take() else {
            return;
        };
        match opened {
            Some(Opened::Already) => {}
            Some(Opened::Ready(board, left)) => self.start_leaving(Leaving::Open(board, left)),
            Some(Opened::Failed(why)) => self.notices.push(Notice::Text(why)),
            None => self
                .notices
                .push(Notice::Text(format!("Opening {name} failed unexpectedly."))),
        }
    }

    /// Read `paths` for the board on screen, after any being read already.
    fn add(&mut self, paths: Vec<PathBuf>, dropped: bool) {
        if paths.is_empty() || matches!(self.leaving, Some(Leaving::Close)) || self.may_close {
            return;
        }
        let board = lock(&self.board);
        let (storage, at) = (board.storage.clone(), board.doc.view.center);
        drop(board);
        self.queued.push_back((paths, storage, at, dropped));
        self.add_next();
        // The line that says so is drawn above where this was asked.
        self.wake.now();
    }

    fn add_next(&mut self) {
        while self.adding.is_none() {
            let Some((paths, storage, at, dropped)) = self.queued.pop_front() else {
                return;
            };
            if same_storage(&lock(&self.board).storage, &storage) {
                let importer = self.importer.clone();
                self.adding = Some(Adding::start(
                    &self.wake, importer, storage, paths, at, dropped,
                ));
            } else {
                self.other_board(paths.len());
            }
        }
    }

    fn other_board(&mut self, files: usize) {
        let what = match files {
            0 => "The folder was".into(),
            1 => "1 file was".into(),
            n => format!("{n} files were"),
        };
        self.notices.push(Notice::Text(format!(
            "{what} not added: another board was opened before they were ready."
        )));
    }

    /// Put what has been read on the board, as one undo step.
    fn poll_adding(&mut self) {
        let Some(adding) = &mut self.adding else {
            return;
        };
        if adding.ready.is_none() {
            let Some(done) = adding.task.poll() else {
                return;
            };
            adding.ready = Some(done.unwrap_or_else(|| Added {
                failed: vec!["the files (reading them failed unexpectedly)".into()],
                ..Added::default()
            }));
        }
        let board = lock(&self.board);
        let here = same_storage(&board.storage, &adding.storage);
        let wanted = !adding.cancel.load(Ordering::SeqCst);
        // Not into the middle of a drag, nor into a board that is being written
        // under a new name.
        let writing = matches!(self.leaving, Some(Leaving::SaveAs { .. }));
        if here && wanted && (board.is_live() || self.widget.busy() || writing) {
            return;
        }
        drop(board);
        let Some(mut adding) = self.adding.take() else {
            return;
        };
        let Some(added) = adding.ready.take() else {
            return;
        };
        if !here {
            discard_elsewhere(adding.storage, added.items);
            self.other_board(adding.total.load(Ordering::SeqCst));
        } else if !wanted {
            discard_elsewhere(adding.storage, added.items);
        } else if let Some(board) = added.board {
            self.open(board);
        } else {
            self.put_on_board(added, adding.at);
        }
        self.add_next();
        self.wake.now();
    }

    fn put_on_board(&mut self, added: Added, at: Pt) {
        let count = added.items.len();
        let mut problem = !added.failed.is_empty() || added.folder && count == 0;
        if problem {
            let line = match added.failed.first() {
                Some(first) if added.folder => format!(
                    "Imported {count} · {} skipped. The first: {first}",
                    added.failed.len()
                ),
                Some(_) => format!("Not added: {}", added.failed.join("; ")),
                None => "No supported images found.".into(),
            };
            self.notices.push(Notice::Text(line));
        }
        if !added.items.is_empty() {
            let mut board = lock(&self.board);
            // As in GTK, several pictures are all brought into view.
            let added = board.add_new(added.items, Some(at));
            if let Err(e) = added.and_then(|ids| match ids.len() {
                1 => Ok(()),
                _ => board.focus(None),
            }) {
                problem = true;
                self.notices
                    .push(Notice::Text(format!("The files were not added: {e:#}")));
            }
            self.wake.after_save(&board);
        }
        // A window that was closing stays, so that this can be read.
        if problem && matches!(self.leaving, Some(Leaving::Close)) {
            self.stay();
        }
    }

    fn dont_add(&mut self) {
        self.queued.clear();
        if let Some(adding) = &self.adding {
            adding.cancel.store(true, Ordering::SeqCst);
        }
    }
}

/// Saving, saving a copy and leaving a board.
impl BoardApp {
    /// Take in what the save thread has finished.
    fn poll_saves(&mut self, ctx: &egui::Context) {
        let board = lock(&self.board);
        let mut newly = false;
        while let Some(result) = board.poll_save() {
            newly = result.is_err() && self.failed.is_none();
            self.failed = result.err().map(|e| format!("{e:#}"));
        }
        // Someone who closed a minimized window has to see why it stays.
        if newly && self.leaving.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn unsaved(&self, board: &Board) -> bool {
        self.failed.is_some() || board.save_pending() || revision_and_view(board) != self.opened_as
    }

    /// Ask for the board to be written, also the preview; used again to retry.
    fn save_now(&mut self, board: &Board) {
        if let Err(e) = board.request_save() {
            self.failed = Some(format!("{e:#}"));
        }
        self.wake.after_save(board);
    }

    fn save_a_copy(&mut self) {
        if self.copying.is_some() {
            return;
        }
        let board = lock(&self.board);
        let stem = board.root.file_stem().unwrap_or_default();
        let pick = Pick::Copy {
            folder: board.root.parent().unwrap_or(&board.root).to_owned(),
            name: format!("{} copy.refdesk", stem.to_string_lossy()),
        };
        let storage = board.storage.clone();
        drop(board);
        self.ask_for(Asked::Copy(storage), pick);
    }

    fn write_copy(&mut self, storage: Storage, path: PathBuf) {
        let board = lock(&self.board);
        if same_storage(&board.storage, &storage) {
            let (revision, doc) = (board.doc.revision, board.snapshot());
            drop(board);
            self.copy = None;
            self.copying = Some((
                revision,
                Task::start(&self.wake, move || jobs::save_copy(storage, doc, path)),
            ));
        }
    }

    fn poll_copy(&mut self) {
        let Some((revision, task)) = &self.copying else {
            return;
        };
        let (revision, Some(done)) = (*revision, task.poll()) else {
            return;
        };
        self.copy = Some(match done {
            Some(result) => result.map(|path| (path, revision)),
            None => Err("Saving the copy failed unexpectedly.".into()),
        });
        self.copying = None;
    }

    /// Stop AI edits and save what is not on disk yet. Stays when a note being
    /// typed cannot be saved.
    fn start_leaving(&mut self, leaving: Leaving) {
        self.navigator = None;
        let shared = self.board.clone();
        let mut board = lock(&shared);
        // What is being dragged is what the person sees.
        self.widget.finish(&mut EngineSource {
            board: &mut board,
            error: &mut self.error,
        });
        if self.widget.editing() {
            // The board did not take the note being typed, and `error` says why.
            // Leaving now would lose the text.
            if let Leaving::Open(fresh, _) = leaving {
                self.releases.add(move || drop(fresh));
            }
            return;
        }
        if let Err(e) = board.commit() {
            self.error = Some(format!("{e:#}"));
        }
        self.refuse.store(true, Ordering::SeqCst);
        if self.unsaved(&board) {
            self.save_now(&board);
        }
        self.leaving = Some(leaving);
    }

    fn stay(&mut self) {
        match self.leaving.take() {
            // Dropping waits for its save thread.
            Some(Leaving::Open(board, _)) => self.releases.add(move || drop(board)),
            // Still being written, and it holds the lock of the new file.
            Some(Leaving::SaveAs {
                task: Some(task), ..
            }) => self.releases.add(move || drop(task.wait())),
            _ => {}
        }
        self.refuse.store(false, Ordering::SeqCst);
    }

    /// Everything that leaving has to wait for is done.
    fn ready(&self) -> bool {
        // Files already on the way belong to a board that is closed with them,
        // and not to one that is being swapped for another.
        let adding = self.adding.is_some() || !self.queued.is_empty();
        self.failed.is_none()
            && self.copying.is_none()
            // Ends by itself, in `poll_files`.
            && !matches!(self.leaving, Some(Leaving::SaveAs { .. }))
            && !(self.files.busy() && matches!(self.leaving, Some(Leaving::Close)))
            && !(adding && matches!(self.leaving, Some(Leaving::Close)))
            && !lock(&self.board).save_pending()
    }

    fn close_requested(&mut self, ctx: &egui::Context) {
        if self.may_close || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        // The new file is written first; the close is asked for again then.
        if let Some(Leaving::SaveAs { close, .. }) = &mut self.leaving {
            *close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            return;
        }
        if !matches!(self.leaving, Some(Leaving::Close)) {
            if let Some((_, task)) = self.opening.take() {
                // Still at work, and it locks what it opens.
                self.releases.add(move || drop(task.wait()));
            }
            self.stay();
            self.start_leaving(Leaving::Close);
        }
        if self.leaving.is_some() && self.ready() {
            self.may_close = true;
            self.leaving = None;
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }

    fn leave(&mut self, ctx: &egui::Context) {
        match self.leaving.take() {
            Some(Leaving::Close) => {
                self.may_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(Leaving::Open(board, left)) => self.show(ctx, board, left),
            Some(Leaving::SaveAs { .. }) | None => {}
        }
    }

    /// Replace the board on screen.
    fn show(&mut self, ctx: &egui::Context, fresh: Box<Board>, left: Option<String>) {
        self.assets = Arc::new(fresh.storage.clone());
        self.opened_as = revision_and_view(&fresh);
        self.notices.clear();
        if fresh.lost > 0 {
            self.notices.push(Notice::Damaged);
        }
        self.notices.extend(left.map(Notice::Text));
        self.failed = None;
        self.copy = None;
        self.error = None;
        if let Some(adding) = &self.adding {
            adding.cancel.store(true, Ordering::SeqCst);
        }
        // Its ids are those of the board being left.
        self.widget.tools.cancel();
        self.widget.drop_note();
        self.widget.forget_return();
        let old = std::mem::replace(&mut *lock(&self.board), *fresh);
        self.releases.add(move || drop(old));
        self.refuse.store(false, Ordering::SeqCst);
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!(
            "Refdesk — {}",
            name_of(&lock(&self.board).root)
        )));
        ctx.request_repaint();
    }

    /// What happened to the last copy that was asked for.
    fn copy_status(&self, ui: &mut egui::Ui, revision: u64) {
        if self.copying.is_some() {
            ui.label("Saving a copy…");
        }
        match &self.copy {
            Some(Ok((path, of))) if *of == revision => {
                ui.label(format!(
                    "A copy with these changes is at {}",
                    path.display()
                ));
            }
            Some(Err(why)) => {
                ui.colored_label(egui::Color32::LIGHT_RED, why);
            }
            _ => {}
        }
    }

    /// The failed save, with what can be done about it.
    fn failure_panel(&mut self, ui: &mut egui::Ui) {
        let Some(error) = &self.failed else {
            return;
        };
        if self.leaving.is_some() {
            return;
        }
        let board = lock(&self.board);
        let (name, saving) = (name_of(&board.root), board.save_pending());
        let revision = board.doc.revision;
        drop(board);
        let mut choice = None;
        egui::Panel::top("not_saved").show(ui, |ui| {
            ui.colored_label(egui::Color32::LIGHT_RED, not_saved(&name, error));
            ui.weak(error);
            self.copy_status(ui, revision);
            ui.horizontal(|ui| {
                let again = egui::Button::new("Try again");
                if ui.add_enabled(!saving, again).clicked() {
                    choice = Some(Choice::Retry);
                }
                let copy = egui::Button::new("Save a copy…");
                if ui.add_enabled(self.dialog.is_none(), copy).clicked() {
                    choice = Some(Choice::Copy);
                }
            });
        });
        if let Some(choice) = choice {
            self.choose(ui.ctx(), choice);
        }
    }

    fn notice_lines(&mut self, ui: &mut egui::Ui) {
        if self.notices.is_empty() {
            return;
        }
        let damage = self
            .notices
            .contains(&Notice::Damaged)
            .then(|| damaged(&lock(&self.board)));
        let mut dismissed = None;
        egui::Panel::top("notices").show(ui, |ui| {
            for (n, notice) in self.notices.iter().enumerate() {
                let text = match notice {
                    Notice::Text(text) => text,
                    Notice::Damaged => damage.as_deref().unwrap_or_default(),
                };
                ui.horizontal(|ui| {
                    if ui.small_button("Dismiss").clicked() {
                        dismissed = Some(n);
                    }
                    ui.add(egui::Label::new(text).wrap());
                });
            }
        });
        if let Some(n) = dismissed {
            self.notices.remove(n);
        }
    }

    /// Over the board while it is being left.
    fn leaving_dialog(&mut self, ctx: &egui::Context) {
        let Some(leaving) = &self.leaving else {
            return;
        };
        let (discard, stay, wait) = match leaving {
            Leaving::Close => (
                "Close without saving",
                "Keep the window open",
                "before closing".to_owned(),
            ),
            Leaving::Open(board, _) => (
                "Open without saving",
                "Stay on this board",
                format!("before opening {}", name_of(&board.root)),
            ),
            Leaving::SaveAs { path, .. } => {
                let name = name_of(path);
                return self.saving_as_dialog(ctx, &name);
            }
        };
        let board = lock(&self.board);
        let (name, saving) = (name_of(&board.root), board.save_pending());
        let revision = board.doc.revision;
        drop(board);
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("leaving")).show(ctx, |ui| {
            ui.set_max_width(460.);
            match &self.failed {
                Some(error) if !saving => {
                    ui.colored_label(egui::Color32::LIGHT_RED, not_saved(&name, error));
                    ui.weak(error);
                    self.copy_status(ui, revision);
                    // A copy that is being written has to finish first.
                    ui.add_enabled_ui(self.copying.is_none(), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Try again").clicked() {
                                choice = Some(Choice::Retry);
                            }
                            let copy = egui::Button::new("Save a copy…");
                            if ui.add_enabled(self.dialog.is_none(), copy).clicked() {
                                choice = Some(Choice::Copy);
                            }
                            if ui.button(discard).clicked() {
                                choice = Some(Choice::Discard);
                            }
                            if ui.button(stay).clicked() {
                                choice = Some(Choice::Stay);
                            }
                        });
                    });
                }
                _ => {
                    match &self.adding {
                        Some(adding) if matches!(leaving, Leaving::Close) => {
                            ui.label(format!("{} {wait}…", adding.progress()));
                            if ui.button("Don’t add them").clicked() {
                                choice = Some(Choice::DontAdd);
                            }
                        }
                        _ => {
                            ui.label(format!("Saving {wait}…"));
                        }
                    }
                    self.copy_status(ui, revision);
                    if self.files.exporting() {
                        ui.label("Exporting…");
                    }
                    if ui.button(stay).clicked() {
                        choice = Some(Choice::Stay);
                    }
                }
            }
        });
        if let Some(choice) = choice {
            self.choose(ctx, choice);
        }
    }

    fn choose(&mut self, ctx: &egui::Context, choice: Choice) {
        match choice {
            Choice::Retry => {
                let shared = self.board.clone();
                self.save_now(&lock(&shared));
            }
            Choice::Copy => self.save_a_copy(),
            Choice::Discard => {
                self.failed = None;
                self.leave(ctx);
            }
            Choice::DontAdd => self.dont_add(),
            Choice::Stay => self.stay(),
        }
        ctx.request_repaint();
    }

    /// The work in progress, in a few words.
    fn busy(&self, ui: &mut egui::Ui) {
        let mut busy = Vec::new();
        if let Some((name, _)) = &self.opening {
            busy.push(format!("Opening {name}…"));
        }
        if let Some(adding) = &self.adding {
            let more: usize = self.queued.iter().map(|q| q.0.len()).sum();
            busy.push(match more {
                0 => format!("{}…", adding.progress()),
                n => format!("{}, then {n} more…", adding.progress()),
            });
        }
        if self.copying.is_some() {
            busy.push("Saving a copy…".into());
        }
        if self.files.exporting() {
            busy.push("Exporting…".into());
        }
        for line in busy {
            ui.separator();
            ui.label(line);
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let mut pick = None;
        let mut edit = None;
        let mut command = None;
        let mut find = false;
        egui::Panel::top("toolbar").show(ui, |ui| {
            // Narrow windows must not push buttons out of reach.
            ui.horizontal_wrapped(|ui| {
                let free = self.dialog.is_none() && self.leaving.is_none();
                pick = self.board_menu(ui);
                let open = egui::Button::new("Open…");
                if ui
                    .add_enabled(free && self.opening.is_none(), open)
                    .clicked()
                {
                    pick = Some((Asked::Open, Pick::Board));
                }
                let add = egui::Button::new("Add images…");
                if ui.add_enabled(free, add).clicked() {
                    pick = Some((Asked::Add, Pick::Files));
                }
                let mut board = lock(&self.board);
                if ui
                    .add_enabled(board.can_undo(), egui::Button::new("Undo"))
                    .clicked()
                {
                    self.widget.end_crop();
                    if let Err(e) = board.history(false) {
                        self.error = Some(format!("{e:#}"));
                    }
                }
                if ui
                    .add_enabled(board.can_redo(), egui::Button::new("Redo"))
                    .clicked()
                {
                    self.widget.end_crop();
                    if let Err(e) = board.history(true) {
                        self.error = Some(format!("{e:#}"));
                    }
                }
                if ui
                    .add_enabled(board.can_undo_ai(), egui::Button::new("Undo AI"))
                    .on_hover_text("Take back the AI's last change")
                    .clicked()
                {
                    self.widget.end_crop();
                    if let Err(e) = board.undo_ai() {
                        self.error = Some(format!("{e:#}"));
                    }
                }
                if ui.button("Fit").clicked() {
                    let _ = board.focus(None);
                }
                for (name, zoom, hint) in [
                    ("−", Command::ZoomOut, "Zoom out (−)"),
                    ("+", Command::ZoomIn, "Zoom in (+)"),
                ] {
                    if ui.button(name).on_hover_text(hint).clicked() {
                        command = Some(zoom);
                    }
                }
                let hint = platform::keys("Ctrl+F");
                find = ui.button("Find").on_hover_text(hint).clicked();
                let cropping = self.widget.tools.tool() == Tool::Crop;
                let menu = ui.add_enabled(!cropping, egui::Button::new("Edit"));
                if menu.clicked() {
                    edit = Some(menu.rect.left_bottom());
                }
                for (tool, name, hint) in [
                    (Tool::Select, "Select", "V"),
                    (Tool::Hand, "Hand", "H"),
                    (Tool::Pen, "Pen", "P"),
                    (Tool::Arrow, "Arrow", "A"),
                    (Tool::Rect, "Rectangle", "R"),
                    (Tool::Eraser, "Eraser", "E"),
                    (Tool::Note, "Note", "N"),
                    (Tool::Picker, "Picker", "I"),
                ] {
                    let active = self.widget.tools.tool() == tool;
                    let button = egui::Button::selectable(active, name);
                    if ui.add(button).on_hover_text(hint).clicked() {
                        self.widget.tools.set_tool(tool);
                    }
                }
                let crop = egui::Button::selectable(cropping, "Crop");
                if ui.add(crop).on_hover_text("C").clicked() {
                    command = Some(Command::Crop);
                }
                let drawing = matches!(
                    self.widget.tools.tool(),
                    Tool::Pen | Tool::Arrow | Tool::Rect | Tool::Note
                );
                if drawing {
                    ui.separator();
                    for color in COLORS {
                        if swatch(ui, color, self.widget.tools.color == color).clicked() {
                            self.widget.tools.color = color.into();
                        }
                    }
                    let mut picked = egui::Color32::from_hex(&self.widget.tools.color)
                        .unwrap_or(egui::Color32::WHITE);
                    if egui::color_picker::color_edit_button_srgba(
                        ui,
                        &mut picked,
                        egui::color_picker::Alpha::Opaque,
                    )
                    .changed()
                    {
                        self.widget.tools.color =
                            format!("#{:02x}{:02x}{:02x}", picked.r(), picked.g(), picked.b());
                    }
                    let size = self.widget.tools.weight;
                    // For a note the size is that of its letters.
                    let shown = if self.widget.tools.tool() == Tool::Note {
                        size * 2. + 12.
                    } else {
                        size
                    };
                    if ui
                        .button(format!("{shown} px"))
                        .on_hover_text("Cycle size")
                        .clicked()
                    {
                        self.widget.tools.weight = match size as i32 {
                            1 => 3.,
                            3 => 6.,
                            6 => 10.,
                            _ => 1.,
                        };
                    }
                }
                ui.label(name_of(&board.root));
            });
        });
        if let Some((asked, pick)) = pick {
            self.ask_for(asked, pick);
        }
        if let Some(at) = edit {
            let selection = !lock(&self.board).selection.is_empty();
            if selection {
                self.menu.show_at(at);
                self.widget.tools.set_tool(Tool::Select);
            }
        }
        if let Some(command) = command {
            self.command(command);
        }
        if find {
            self.find();
        }
    }

    /// A command of the widget's from a button or menu.
    fn command(&mut self, command: Command) {
        let mut board = lock(&self.board);
        let mut source = EngineSource {
            board: &mut board,
            error: &mut self.error,
        };
        self.widget.command(&mut source, command);
    }
}

impl eframe::App for BoardApp {
    /// Also runs while the window is minimized, when it can still be closed.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        // Before the board is read, so no edit falls between the two unseen.
        self.window.get_or_init(|| ctx.clone());
        self.poll_saves(ctx);
        self.poll_dialog();
        self.poll_files(ctx);
        self.poll_opening();
        self.poll_adding();
        self.poll_copy();
        self.poll_clipboard(ctx);
        self.close_requested(ctx);
        if self.leaving.is_some() && self.ready() {
            self.leave(ctx);
        }
        let board = lock(&self.board);
        self.wake.after_save(&board);
        self.desk.notice(&board);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // A press outside a note saves it before the control pressed acts.
        let shared = self.board.clone();
        self.widget.click_out(
            ui.ctx(),
            &mut EngineSource {
                board: &mut lock(&shared),
                error: &mut self.error,
            },
        );
        self.find_key(ui.ctx());
        // Also the frame in which Enter or Escape takes the focus from the field.
        // The Find dialog has all keys while it is up.
        let typing = self.widget.editing()
            || self.navigator.is_some()
            || ui.memory(|m| m.has_focus(ask_field()) || m.had_focus_last_frame(ask_field()));
        let leaving = self.leaving.is_some() || self.may_close;
        if !typing && !leaving && !self.widget.busy() && ui.input(|i| i.key_pressed(egui::Key::Tab))
        {
            self.hidden = !self.hidden;
        }
        // Escape also leaves the clean view, as in GTK.
        if self.hidden && !typing && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.hidden = false;
        }
        self.widget.hidden = self.hidden;
        if !self.hidden {
            self.toolbar(ui);
        }
        self.failure_panel(ui);
        self.notice_lines(ui);

        if !self.hidden {
            egui::Panel::bottom("status").show(ui, |ui| {
                ui.horizontal(|ui| {
                    let board = lock(&self.board);
                    ui.label(format!(
                        "{} items · rev {} · zoom {:.0}%",
                        board.doc.items.len(),
                        board.doc.revision,
                        board.doc.view.zoom * 100.
                    ));
                    drop(board);
                    self.busy(ui);
                    if self.widget.editing() {
                        ui.separator();
                        ui.label(if cfg!(target_os = "macos") {
                            "Cmd+Enter saves · Esc cancels"
                        } else {
                            "Ctrl+Enter saves · Esc cancels"
                        });
                    }
                    ui.separator();
                    self.ask_ai(ui);
                    let said = lock(&self.say).clone();
                    if !said.is_empty() {
                        ui.separator();
                        ui.label(said);
                    }
                    if let Some(error) = &self.error {
                        ui.separator();
                        ui.label(egui::RichText::new(error).color(egui::Color32::LIGHT_RED));
                    }
                });
            });
        }

        egui::CentralPanel::default().show(ui, |ui| {
            let surface = frame.wgpu_render_state().map(|state| Surface {
                device: state.device.clone(),
                queue: state.queue.clone(),
                format: state.target_format,
            });
            let mut board = lock(&self.board);
            // Keys typed into the message field are not meant for the board.
            let typing = typing || ui.memory(|m| m.has_focus(ask_field()));
            let leaving = self.leaving.is_some() || self.may_close;
            let mut source = EngineSource {
                board: &mut board,
                error: &mut self.error,
            };
            for command in commands(ui.ctx(), typing || leaving) {
                if let Some(command) = self.widget.command(&mut source, command) {
                    let result = shell_command(source.board, command);
                    source.note(result);
                }
            }
            self.widget
                .show(ui, &mut source, surface, self.assets.clone());
        });
        let busy = self.leaving.is_some() || self.may_close || self.widget.busy();
        self.file_keys(ui.ctx(), typing || busy);
        let dropped: Vec<PathBuf> = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| (!f.path().as_os_str().is_empty()).then(|| f.path().to_path_buf()))
                .collect()
        });
        self.dropped(dropped);
        // A batch that waited for a drag to end.
        self.poll_adding();
        self.eyedropper(ui.ctx());
        let off = typing || self.leaving.is_some() || self.may_close || self.widget.busy();
        self.clipboard(ui.ctx(), off);
        self.menu(
            ui.ctx(),
            typing
                || self.leaving.is_some()
                || self.may_close
                || self.hidden
                || self.widget.tools.tool() == Tool::Crop,
            self.widget.busy(),
        );
        self.navigator_dialog(ui.ctx());
        self.toast.ui(ui.ctx(), self.widget.rect());
        self.leaving_dialog(ui.ctx());
        // What the person did this frame; a comment of theirs calls an AI.
        let mut board = lock(&self.board);
        if let Some(left) = board.take_notice() {
            self.error = Some(left);
            ui.ctx().request_repaint();
        }
        self.wake.after_save(&board);
        self.desk.notice(&board);
    }
}

/// The keyboard commands that act on the engine board.
fn shell_command(board: &mut Board, command: Command) -> anyhow::Result<()> {
    if let Some(action) = Action::from_command(command) {
        return action.run(board);
    }
    match command {
        Command::Undo => board.history(false)?,
        Command::Redo => board.history(true)?,
        Command::Delete if !board.selection.is_empty() => {
            board.delete_selected()?;
        }
        Command::Save => board.request_save()?,
        Command::Fit => board.focus(None)?,
        Command::FocusSelection => board.focus_selection(),
        _ => {}
    }
    Ok(())
}

fn ask_field() -> egui::Id {
    egui::Id::unique("ask_ai")
}

/// A small square of ink, ringed when it is the one in use.
fn swatch(ui: &mut egui::Ui, color: &str, chosen: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(16., 16.), egui::Sense::click());
    let ink = egui::Color32::from_hex(color).unwrap_or(egui::Color32::WHITE);
    ui.painter().rect_filled(rect, 2., ink);
    if chosen {
        ui.painter().rect_stroke(
            rect.expand(1.),
            2.,
            egui::Stroke::new(1., ui.visuals().strong_text_color()),
            egui::StrokeKind::Outside,
        );
    }
    response
}

#[cfg(test)]
pub(super) mod tests {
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

    /// The whole window, with its server on a socket of its own.
    /// Frames `run` may take. Saves and other threads wake the window when they
    /// finish, which on a busy computer can be during any of them.
    pub(super) const SETTLES: u64 = 60;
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
        assert!(!repaints("board_read", json!({})));
        let op = json!({"op": "note", "x": 0, "y": 0, "text": "hi"});
        assert!(repaints("board_edit", json!({"ops": [op]})), "board");
        assert!(repaints("board_focus", json!({"id": 1})), "selection");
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

    fn ask_field_of(h: &mut Harness<BoardApp>) {
        h.get_by_role(Role::TextInput).focus();
        h.run();
        assert!(h.ctx.memory(|m| m.has_focus(ask_field())));
    }

    #[test]
    fn typing_a_message_does_nothing_to_the_board() {
        let (mut board, dir) = board();
        board.selection = vec![1];
        let view = board.doc.view;
        let revision = board.doc.revision;
        let mut h = app(board, &dir.path().join("live.sock"));
        ask_field_of(&mut h);
        h.get_by_role(Role::TextInput).type_text("fit");
        h.run();
        assert_eq!(h.state().ask, "fit");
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
        // With the field left, the keys act on the board again.
        h.key_press(egui::Key::Escape);
        h.run();
        h.key_press(egui::Key::Delete);
        h.run();
        assert_eq!(lock(&h.state().board).doc.items.len(), 2);

        // So does a click on the board, without Enter or Escape.
        ask_field_of(&mut h);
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
        assert!(!h.ctx.memory(|m| m.has_focus(ask_field())));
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
        ask_field_of(&mut h);
        h.get_by_role(Role::TextInput).type_text("warmer, please");
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
        assert_eq!(h.state().ask, "");
        assert!(h.query_by_label("Kept: no AI is waiting").is_some());
        assert_eq!(watch()["message"], "warmer, please");
        h.run();
        assert!(h.query_by_label("Kept: no AI is waiting").is_none());
        assert_eq!(watch(), json!({"asked": false}));

        h.get_by_label("Ask AI").click();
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
        assert!(
            h.state()
                .error
                .as_deref()
                .is_some_and(|e| e.contains("image")),
            "{:?}",
            h.state().error
        );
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
        until(&mut h, |app| app.clipboard.clip.is_some());
        let marker = h.state().clipboard.clip.as_ref().unwrap().0.clone();
        h.event(egui::Event::Paste(marker));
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
        assert!(h.query_by_label("Open…").is_none());
        h.key_press(egui::Key::Escape);
        h.run();
        assert!(!h.state().hidden);
        assert!(h.query_by_label("Open…").is_some());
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
}
