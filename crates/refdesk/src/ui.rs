//! The desktop shell: toolbar and status around the shared board widget
//! (`refdesk-ui`), with the engine board adapted to it and the live MCP
//! server attached.
//!
//! The window thread leaves disk work to others (`jobs` and the engine's save
//! thread), under these rules:
//! - A failed save stays on screen until one succeeds.
//! - A board is left, to close or to open another, only once it is on disk or
//!   the person says to leave it anyway. AI edits are refused meanwhile.
//! - Files being added go to the board they were dropped or chosen for, all of
//!   one batch as one undo step, and nowhere if another board is opened. So does
//!   what is pasted (`landing`).

use crate::company::Company;
use crate::gate::Gate;
use crate::host::{BoardHost, Desk, Wake, Waking, same_storage};
use crate::left_out;
use crate::others::{Ear, Wish};
use crate::pdf;
use crate::settings;
use crate::theme::{self, Look};
use refdesk_core::{Assets, Edit, Item, Pt, View};
use refdesk_engine::{archive::Storage, assets, board::Board, data_dir};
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
mod assistants;
mod clipboard;
mod comments;
mod connect;
#[cfg(test)]
mod crop_pick;
#[cfg(all(test, unix))]
mod crowd;
mod drafts;
#[cfg(windows)]
mod drops;
mod earlier;
mod eyedropper;
mod files;
#[cfg(test)]
mod flows;
#[cfg(test)]
mod hostile;
mod icons;
mod jobs;
mod links;
#[cfg(test)]
mod looks;
mod menu;
#[cfg(test)]
mod names;
mod navigator;
#[cfg(test)]
mod notes;
mod pages;
mod pane;
mod pin;
mod props;
mod question;
mod slideshow;
#[cfg(test)]
pub(super) mod tests;
mod toast;
mod toolbar;
mod windows;

pub use files::{last_board, remember, startup};
#[cfg(test)]
pub use props::INKS;

use actions::Action;
use clipboard::Clipboard;
use comments::Comments;
use connect::Connect;
use drafts::Drafts;
use earlier::Earlier;
use eyedropper::Eyedropper;
use files::Files;
use jobs::{
    Added, Adding, Batch, Importer, Opened, Opener, Pick, Picking, Releases, Task, block_on,
};
use links::Links;
use menu::Menu;
use navigator::Navigator;
use question::Asking;
use slideshow::Slideshow;
use toast::Toast;
use toolbar::{Help, OnTop};

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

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
    company: Arc<Company>,
    desk: Arc<Desk>,
    /// What the AIs may read, and what they ask to.
    gate: Arc<Gate>,
    asking: Asking,
    comments: Comments,
    /// The side of the pane with them, and the room it takes from the board.
    pane_room: Option<(theme::Side, f32)>,
    connect: Connect,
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
    /// The last copy asked for: what to say of it and of which revision it is, or
    /// why there is none.
    copy: Option<Result<(String, u64), String>>,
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
    /// place.
    queued: VecDeque<(Batch, Storage, Pt)>,
    #[cfg(windows)]
    drops: drops::Drops,
    copying: Option<(u64, Task<Result<(PathBuf, Option<String>), String>>)>,
    /// Copied items and pasted pictures, through the system clipboard.
    clipboard: Clipboard,
    look_in_clipboard: clipboard::Look,
    put: clipboard::Put,
    /// The right-click menu of the selection.
    menu: Menu,
    eyedropper: Eyedropper,
    links: Links,
    toast: Toast,
    /// The last board, and a picture being exported.
    files: Files,
    /// The note being typed, kept in case of a crash.
    drafts: Drafts,
    /// The list of earlier versions, while it is up.
    earlier: Option<Earlier>,
    /// The Find dialog, while it is up.
    navigator: Option<Navigator>,
    /// The list of shortcuts or other help, while it is up.
    help: Option<Help>,
    slideshow: Slideshow,
    /// A property of the selection is being dragged to another value.
    changing: bool,
    look: Look,
    /// The look that is in the settings, or being written there.
    kept: Look,
    keeping: Option<Task<anyhow::Result<()>>>,
    on_top: OnTop,
    /// Since when pictures have been on their way, in egui's time.
    loading_since: Option<f64>,
    leaving: Option<Leaving>,
    may_close: bool,
    /// The end of the board that the AIs call.
    host: Arc<Waking>,
    socket: PathBuf,
    /// Whether the person wants AI assistants.
    ai: bool,
    /// The way in for them, of which there is one for all windows together.
    server: Option<refdesk_mcp::Server>,
    /// The other windows, and what they wished for since the last frame.
    others: Option<Ear>,
    wishes: Arc<Mutex<Vec<Wish>>>,
    /// Until when to try for the way in that another window lets go of.
    taking: Option<std::time::Instant>,
    focused: bool,
}

/// What a dialog was opened for.
enum Asked {
    Open,
    /// Files or a folder, for the board with these files.
    Add(Storage),
    /// A copy of the board with these files.
    Copy(Storage),
    New,
    /// The board with these files under a new name, or as a picture: all of it
    /// or only these items.
    SaveAs(Storage),
    Export(Storage, Option<Vec<u64>>),
}

/// One line for the person, until they dismiss it.
enum Notice {
    Text(String),
    /// Items of this board could not be read.
    Damaged,
    /// A newer version made items this one cannot show.
    Unseen,
    /// A newer version wrote something this one cannot keep.
    Dropped,
}

impl Notice {
    /// What there is to say about a board that has just been opened.
    fn about(board: &Board) -> Vec<Self> {
        [
            (board.lost > 0, Self::Damaged),
            (board.doc.unknown_items() > 0, Self::Unseen),
            (board.newer > 0, Self::Dropped),
        ]
        .into_iter()
        .filter_map(|(is, notice)| is.then_some(notice))
        .collect()
    }

    fn text(&self, board: &Board) -> String {
        let name = name_of(&board.root);
        let (what, saved_over) = match self {
            Self::Text(text) => return text.clone(),
            Self::Damaged => (left_out::damaged(board, &name), true),
            Self::Unseen => (left_out::unseen(board, &name), false),
            Self::Dropped => (left_out::dropped(board, &name), true),
        };
        let what = what.unwrap_or_default();
        match board.rescue_copy() {
            _ if !saved_over => what,
            Some(copy) => format!("{what} The original is kept at {}.", copy.display()),
            None => format!(
                "{what} The file is unchanged so far; before saving over it, Refdesk copies it aside."
            ),
        }
    }
}

/// When something made by a worker goes on the board it was made for.
#[derive(Clone, Copy, PartialEq)]
enum Landing {
    Now,
    Later,
    /// Another board is on screen.
    Never,
}

/// Whom the keys of a frame are for.
#[derive(Clone, Copy, PartialEq)]
enum KeyOwner {
    /// Text being typed or a dialog, which have all of them.
    Text,
    /// A menu, or a button reached by keyboard. It has Escape, Enter and Tab;
    /// the others still act on the board.
    Control,
    Board,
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

fn discard_elsewhere(storage: Storage, items: Vec<Item>) {
    if !items.is_empty() {
        thread::spawn(move || assets::discard(&storage, &items));
    }
}

impl BoardApp {
    /// `notices` are told to the person, such as what a conversion left out.
    pub fn with_notice(board: Board, notices: Vec<String>) -> Self {
        let home = data_dir();
        let ai = settings::ai(&home) == Some(true);
        let mut app = Self::build(board, home.join("ipc").join("live.sock"), ai);
        app.gate.set_asks(settings::asks_files(&home));
        app.look = settings::look(&home);
        app.kept = app.look;
        app.note_boards_in(home);
        app.meet_others();
        app.notices.extend(notices.into_iter().map(Notice::Text));
        app
    }

    /// With AI assistants switched on, as most tests want it.
    #[cfg(test)]
    fn with_socket(board: Board, socket: &Path) -> Self {
        assets::draw_svgs_with(crate::svg::to_png);
        Self::build(board, socket.to_owned(), true)
    }

    fn build(mut board: Board, socket: PathBuf, ai: bool) -> Self {
        let error = board.background_saves().err().map(|e| format!("{e:#}"));
        let opened_as = revision_and_view(&board);
        let notices = Notice::about(&board);
        let assets: Arc<dyn Assets> = Arc::new(board.storage.clone());
        let company = Arc::new(Company::default());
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
        let gate = Arc::new(Gate::new(wake.clone()));
        let host = Arc::new(Waking {
            host: BoardHost {
                board: shared.clone(),
                company: company.clone(),
                allow: Vec::new(),
            },
            desk: desk.clone(),
            wake: wake.clone(),
            gate: gate.clone(),
            leaving: refuse.clone(),
            #[cfg(test)]
            meanwhile: Mutex::default(),
        });
        let mut app = Self {
            board: shared,
            company,
            desk,
            gate,
            asking: Asking::default(),
            comments: Comments::default(),
            pane_room: None,
            connect: Connect::default(),
            widget: BoardWidget::new(),
            assets,
            error,
            window,
            #[cfg(windows)]
            drops: drops::Drops::new(wake.clone()),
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
            #[cfg(not(test))]
            look_in_clipboard: Arc::new(clipboard::look),
            // Never the clipboard of whoever runs the tests.
            #[cfg(test)]
            look_in_clipboard: Arc::new(|| clipboard::Found::Nothing),
            #[cfg(not(test))]
            put: clipboard::put(),
            #[cfg(test)]
            put: Arc::new(Ok),
            menu: Menu::default(),
            eyedropper: Eyedropper::default(),
            links: Links::default(),
            toast: Toast::default(),
            files: Files::default(),
            drafts: Drafts::default(),
            earlier: None,
            navigator: None,
            help: None,
            slideshow: Slideshow::default(),
            changing: false,
            look: Look::default(),
            kept: Look::default(),
            keeping: None,
            on_top: OnTop::default(),
            loading_since: None,
            leaving: None,
            may_close: false,
            host,
            socket,
            ai: false,
            server: None,
            others: None,
            wishes: Arc::default(),
            taking: None,
            focused: true,
        };
        app.switch_ai(ai);
        app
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
            Asked::Add(storage) => self.add(files, storage, false),
            Asked::Copy(storage) => self.write_copy(storage, first),
            Asked::New => self.new_board(first),
            Asked::SaveAs(storage) => self.save_as(storage, first),
            Asked::Export(storage, only) => self.export(storage, first, only),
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

    /// Read `paths` for the board with these files, after any being read already.
    fn add(&mut self, paths: Vec<PathBuf>, storage: Storage, dropped: bool) {
        self.add_batch(Batch::of(paths, dropped), storage);
    }

    fn add_batch(&mut self, batch: Batch, storage: Storage) {
        if batch.len() == 0 || matches!(self.leaving, Some(Leaving::Close)) || self.may_close {
            return;
        }
        let at = lock(&self.board).doc.view.center;
        self.queue(batch, storage, at);
    }

    fn queue(&mut self, batch: Batch, storage: Storage, at: Pt) {
        self.queued.push_back((batch, storage, at));
        self.add_next();
        // The line that says so is drawn above where this was asked.
        self.wake.now();
    }

    fn add_next(&mut self) {
        while self.adding.is_none() {
            let Some((batch, storage, at)) = self.queued.pop_front() else {
                return;
            };
            if same_storage(&lock(&self.board).storage, &storage) {
                let importer = self.importer.clone();
                self.adding = Some(Adding::start(&self.wake, importer, storage, batch, at));
            } else {
                self.other_board(batch.len());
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

    /// Whether something that a worker made for the board with these files can be
    /// put there.
    fn landing(&self, storage: &Storage) -> Landing {
        let board = lock(&self.board);
        // Not into the middle of a drag, nor into a board that is being written
        // under a new name.
        let writing = matches!(self.leaving, Some(Leaving::SaveAs { .. }));
        if !same_storage(&board.storage, storage) {
            Landing::Never
        } else if board.is_live() || self.widget.busy() || writing {
            Landing::Later
        } else {
            Landing::Now
        }
    }

    /// Put what has been read on the board, as one undo step.
    fn poll_adding(&mut self) {
        let Some(adding) = &self.adding else {
            return;
        };
        let landing = self.landing(&adding.storage);
        let wanted = !adding.cancel.load(Ordering::SeqCst);
        if wanted && landing == Landing::Later {
            return;
        }
        let Some(done) = adding.task.poll() else {
            return;
        };
        let Some(adding) = self.adding.take() else {
            return;
        };
        let added = done.unwrap_or_else(|| Added {
            failed: vec!["the files (reading them failed unexpectedly)".into()],
            ..Added::default()
        });
        if landing == Landing::Never {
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
                Some(only) if only == pdf::LOCKED => only.clone(),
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
        if let Some(adding) = &mut self.adding {
            adding.stop();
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
        self.failed.is_some()
            || board.save_pending()
            || revision_and_view(board) != self.opened_as
            || board.holds_unused()
    }

    /// Ask for the board to be written, also the preview; used again to retry.
    fn save_now(&mut self, board: &Board) {
        let asked = match self.leaving {
            Some(_) => board.request_last_save(),
            None => board.request_save(),
        };
        if let Err(e) = asked {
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
        } else {
            drop(board);
            self.notices.push(Notice::Text(
                "The copy was not saved: another board was opened meanwhile.".into(),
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
            Some(result) => result.map(|(path, left)| {
                let line = format!("A copy with these changes is at {}", path.display());
                let line = match left {
                    Some(left) => format!("{line}. {left}"),
                    None => line,
                };
                (line, revision)
            }),
            None => Err("Saving the copy failed unexpectedly.".into()),
        });
        self.copying = None;
    }

    /// Stop AI edits and save what is not on disk yet. Stays when a note being
    /// typed cannot be saved.
    fn start_leaving(&mut self, leaving: Leaving) {
        self.navigator = None;
        self.earlier = None;
        self.slideshow.end();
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
        self.gate.end_questions();
        self.leaving = Some(leaving);
        if self.unsaved(&board) {
            self.save_now(&board);
        }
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

    /// The board is on its way out and takes no more commands.
    fn leaving(&self) -> bool {
        self.leaving.is_some() || self.may_close
    }

    /// Everything that leaving has to wait for is done.
    fn ready(&self) -> bool {
        // Files already on the way belong to a board that is closed with them,
        // and not to one that is being swapped for another.
        let reading = self.adding.as_ref().is_some_and(|adding| !adding.hangs());
        let adding = reading || !self.queued.is_empty();
        self.failed.is_none()
            && self.copying.is_none()
            // Ends by itself, in `poll_files`.
            && !matches!(self.leaving, Some(Leaving::SaveAs { .. }))
            && !((self.files.busy() || self.keeping.is_some())
                && matches!(self.leaving, Some(Leaving::Close)))
            && !(adding && matches!(self.leaving, Some(Leaving::Close)))
            && !lock(&self.board).save_pending()
    }

    /// A paste that is on its way belongs to a board that is closed with it.
    fn may_leave(&self) -> bool {
        let pasting = self.clipboard.pasting() && matches!(self.leaving, Some(Leaving::Close));
        self.leaving.is_some() && !pasting && self.ready()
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
        if self.may_leave() {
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
    fn show(&mut self, ctx: &egui::Context, mut fresh: Box<Board>, left: Option<String>) {
        if let Some(home) = &self.files.home {
            fresh.keep_versions(home);
        }
        self.drafts.of(&fresh);
        self.assets = Arc::new(fresh.storage.clone());
        self.opened_as = revision_and_view(&fresh);
        self.notices = Notice::about(&fresh);
        self.notices.extend(left.map(Notice::Text));
        self.failed = None;
        self.copy = None;
        self.error = None;
        if let Some(adding) = &mut self.adding {
            adding.stop();
        }
        // Its ids are those of the board being left.
        self.widget.tools.cancel();
        self.widget.drop_note();
        self.widget.forget_return();
        let mut board = lock(&self.board);
        let old = std::mem::replace(&mut *board, *fresh);
        self.gate.forget();
        self.company.forget();
        self.comments = Comments::default();
        drop(board);
        self.releases.add(move || drop(old));
        self.refuse.store(false, Ordering::SeqCst);
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.title()));
        ctx.request_repaint();
    }

    fn title(&self) -> String {
        format!("Refdesk — {}", name_of(&lock(&self.board).root))
    }

    /// What happened to the last copy that was asked for.
    fn copy_status(&self, ui: &mut egui::Ui, revision: u64) {
        if self.copying.is_some() {
            ui.label("Saving a copy…");
        }
        match &self.copy {
            Some(Ok((line, of))) if *of == revision => {
                ui.label(line);
            }
            Some(Err(why)) => {
                ui.colored_label(ui.visuals().error_fg_color, why);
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
            ui.colored_label(ui.visuals().error_fg_color, not_saved(&name, error));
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
        let board = lock(&self.board);
        let texts: Vec<String> = self.notices.iter().map(|n| n.text(&board)).collect();
        drop(board);
        let mut dismissed = None;
        egui::Panel::top("notices").show(ui, |ui| {
            for (n, text) in texts.into_iter().enumerate() {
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
        let (title, discard, stay, wait) = match leaving {
            Leaving::Close => (
                "Closing",
                "Close without saving",
                "Keep the window open",
                "before closing".to_owned(),
            ),
            Leaving::Open(board, _) => (
                "Opening another board",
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
        dialog("leaving", title).show(ctx, |ui| {
            ui.set_max_width(width_for(ctx, 460.));
            match &self.failed {
                Some(error) if !saving => {
                    ui.colored_label(ui.visuals().error_fg_color, not_saved(&name, error));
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
                    let arriving = match &self.adding {
                        _ if !matches!(leaving, Leaving::Close) => None,
                        Some(adding) => Some(adding.progress()),
                        None => self.clipboard.pasting().then(|| "Pasting".into()),
                    };
                    match arriving {
                        Some(arriving) => {
                            ui.label(format!("{arriving} {wait}…"));
                            let stopped = |a: &Adding| a.cancel.load(Ordering::SeqCst);
                            if self.adding.as_ref().is_some_and(stopped) {
                                // To see whether it hangs.
                                ctx.request_repaint_after(jobs::STOPS);
                            }
                            if ui.button("Don’t add them").clicked() {
                                choice = Some(Choice::DontAdd);
                            }
                        }
                        None => {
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
            Choice::DontAdd => {
                self.dont_add();
                self.dont_paste();
            }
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
            let stop = match self.escape_stops_pages() {
                true => "   Esc to stop",
                false => "",
            };
            busy.push(match more {
                0 => format!("{}…{stop}", adding.progress()),
                n => format!("{}, then {n} more…{stop}", adding.progress()),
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

    /// Asked once in each frame, before anything in it acts on a key.
    fn key_owner(&self, ctx: &egui::Context) -> KeyOwner {
        let typing = self.widget.editing()
            || self.navigator.is_some()
            || self.earlier.is_some()
            || self.help.is_some()
            || self.slideshow.asking()
            || self.asks_pages()
            || self.leaving()
            || ctx.text_edit_focused();
        let menu = self.menu.at.is_some() || egui::Popup::is_any_open(ctx);
        if typing {
            KeyOwner::Text
        } else if menu || !self.widget.has_keys(ctx) {
            KeyOwner::Control
        } else {
            KeyOwner::Board
        }
    }

    /// Carry out a command, from a key, a button or a menu.
    fn command(&mut self, command: Command) {
        let mut board = lock(&self.board);
        let mut source = EngineSource {
            board: &mut board,
            error: &mut self.error,
        };
        let Some(command) = self.widget.command(&mut source, command) else {
            return;
        };
        if let Some(action) = Action::from_command(command) {
            drop(board);
            return self.act(action);
        }
        let result = shell_command(source.board, command);
        source.note(result);
        drop(board);
        if let Some((asked, pick)) = self.wanted(command) {
            self.ask_for(asked, pick);
        }
    }
}

impl eframe::App for BoardApp {
    /// Also runs while the window is minimized, when it can still be closed.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // Before the board is read, so no edit falls between the two unseen.
        self.window.get_or_init(|| ctx.clone());
        self.look.apply(ctx);
        self.widget.colors = theme::colors(ctx).of_board();
        self.poll_saves(ctx);
        self.poll_dialog();
        self.poll_files(ctx);
        self.poll_opening();
        self.poll_adding();
        self.poll_earlier();
        self.poll_copy();
        self.poll_clipboard(ctx);
        self.keep_look();
        self.close_requested(ctx);
        if self.may_leave() {
            self.leave(ctx);
        }
        self.keep_draft();
        self.call_to_question(ctx);
        self.poll_others(ctx, frame);
        let board = lock(&self.board);
        if self.leaving.is_some() {
            // Also what arrived since leaving began, such as files being added.
            board.hurry_saves();
        }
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
        self.size_keys(ui.ctx());
        let dropped: Vec<PathBuf> = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter(|&f| !f.path().as_os_str().is_empty())
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        self.dropped(dropped);
        #[cfg(windows)]
        self.take_drops(frame);
        // What the AIs did meanwhile is told once it is over.
        if self.slideshow(ui, frame) {
            return;
        }
        self.poll_assistants(ui.ctx());
        self.find_key(ui.ctx());
        let keys = self.key_owner(ui.ctx());
        if keys == KeyOwner::Board {
            if !self.widget.busy() && ui.input(|i| i.key_pressed(egui::Key::Tab)) {
                self.hidden = !self.hidden;
                // Or egui takes it to a button, which Space then presses.
                ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            }
            self.stop_pages(ui.ctx());
            self.close_comment(ui.ctx());
            // Escape also leaves the clean view, as in GTK.
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.hidden = false;
            }
        }
        self.widget.hidden = self.hidden;
        if !self.hidden {
            self.toolbar(ui, frame);
        }
        self.failure_panel(ui);
        self.notice_lines(ui);

        if !self.hidden {
            self.status_bar(ui);
        }
        self.pane(ui);

        let typing = keys == KeyOwner::Text;
        if !typing && !self.widget.busy() {
            self.help_key(ui.ctx());
            if self.ai() {
                self.comment_keys(ui.ctx());
            }
        }
        for command in commands(ui.ctx(), typing) {
            let control = matches!(command, Command::Escape | Command::Enter);
            if keys == KeyOwner::Board || !control {
                self.command(command);
            }
        }
        let behind = egui::Frame::new().fill(self.widget.colors.board);
        let board_panel = egui::CentralPanel::default().frame(behind);
        board_panel.show(ui, |ui| {
            let mut board = lock(&self.board);
            let mut source = EngineSource {
                board: &mut board,
                error: &mut self.error,
            };
            self.widget
                .show(ui, &mut source, surface(frame), self.assets.clone());
            drop(board);
            self.welcome(ui);
        });
        self.eyedropper(ui.ctx());
        self.links(ui.ctx());
        self.clipboard(ui.ctx(), typing || self.widget.busy());
        self.menu(
            ui.ctx(),
            typing || self.hidden || self.widget.tools.tool() == Tool::Crop,
            self.widget.busy(),
        );
        let place = self.widget.take_place();
        if self.ai() {
            if let Some(at) = place {
                self.comment_at(at);
            }
            self.comments(ui.ctx());
        }
        self.navigator_dialog(ui.ctx());
        self.versions_dialog(ui.ctx());
        self.help_dialog(ui.ctx());
        self.slideshow_dialog(ui.ctx());
        self.pages_dialog(ui.ctx());
        self.check_on_top(ui.ctx(), frame);
        self.question(ui.ctx());
        self.toast.ui(ui.ctx(), self.widget.rect());
        self.leaving_dialog(ui.ctx());
        self.keep_draft();
        // What the person did this frame.
        let mut board = lock(&self.board);
        if let Some(left) = board.take_notice() {
            self.error = Some(left);
            ui.ctx().request_repaint();
        }
        self.wake.after_save(&board);
        self.desk.notice(&board);
    }
}

/// What the widget draws the board with.
fn surface(frame: &eframe::Frame) -> Option<Surface> {
    frame.wgpu_render_state().map(|state| Surface {
        device: state.device.clone(),
        queue: state.queue.clone(),
        format: state.target_format,
    })
}

/// The keyboard commands that act on the engine board.
fn shell_command(board: &mut Board, command: Command) -> anyhow::Result<()> {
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

/// A dialog over the window.
struct Dialog(egui::Modal);

/// `name` is for screen readers.
fn dialog(id: &'static str, name: &str) -> Dialog {
    let id = egui::Id::unique(id);
    Dialog(egui::Modal::new(id).area(egui::Modal::default_area(id).accessible_name(name)))
}

impl Dialog {
    fn show<T>(
        self,
        ctx: &egui::Context,
        contents: impl FnOnce(&mut egui::Ui) -> T,
    ) -> egui::ModalResponse<T> {
        let margin = if ctx.content_rect().width() < 400. {
            8
        } else {
            16
        };
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(margin);
        let around = 16. + 2. * f32::from(margin);
        self.0
            .frame(frame)
            .show(ctx, |ui| scrolled(ui, around, contents))
    }
}

/// The width of a dialog's contents, or what a narrow window has for them.
fn width_for(ctx: &egui::Context, width: f32) -> f32 {
    width.min(ctx.content_rect().width() - 40.).max(0.)
}

/// Contents that scroll where they are higher than the window without `room`
/// points of it, as with large controls in a small one.
fn scrolled<T>(ui: &mut egui::Ui, room: f32, contents: impl FnOnce(&mut egui::Ui) -> T) -> T {
    let height = (ui.ctx().content_rect().height() - room).max(60.);
    // Shown also at rest, or nobody would know that there is more.
    let scroll = &mut ui.spacing_mut().scroll;
    (
        scroll.dormant_handle_opacity,
        scroll.floating_allocated_width,
    ) = (0.6, 6.);
    egui::ScrollArea::vertical()
        .id_salt("scrolled")
        .max_height(height)
        // At once, or a dialog grows with every frame and its button moves away
        // from the pointer.
        .min_scrolled_height(height)
        .show(ui, contents)
        .inner
}
