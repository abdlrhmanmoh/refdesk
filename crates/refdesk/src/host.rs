//! The board side of the MCP protocol: tool calls on the engine `Board`.
//!
//! The window, the headless stdio server and the one-shot CLI all run the
//! same [`handle`] function, so automation never forks the UI code path.
//!
//! In the window the board is not held while a picture of it is drawn or while
//! the files of a call are read, so the person and other AIs go on.
//!
//! In the window a `board_edit`, `board_add_image` or `board_history` answers
//! only once its save is on disk, and says `"saved": false` when that failed.
//!
//! Every file a client names goes through the [`gate`](crate::gate).
//!
//! In the window there is also a person, and they decide when an AI is woken:
//! `board_watch` ends for a message or a comment of theirs and for nothing
//! else, and only one AI gets each. See [`Desk`].

use crate::company::{self, Company, News, STARTING, THINKING, WORKING};
use crate::gate::{Allowed, Gate, LEAVING};
use crate::pdf::{self, Pages};
use crate::settings::AI_OFF;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use refdesk_core::{BG, Extra, Item, Pt, Rect, Shape, View, bounds, check_rect, document::Comment};
use refdesk_engine::{
    archive::Storage,
    assets,
    board::{Board, By, Op, Unknown},
};
use refdesk_mcp::{Agent, DEFAULT_WAIT, Host, LONGEST_WAIT, Reply, Stop};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub struct BoardHost {
    pub board: Arc<Mutex<Board>>,
    /// Who calls, and what they say to the person.
    pub company: Arc<Company>,
    /// Without a window: the folders the AI may read besides the board's.
    pub allow: Vec<PathBuf>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Without a window there is no person, so there is nothing to wait for.
impl Host for BoardHost {
    fn call(&self, agent: &Agent, tool: &str, args: Value, _: &Stop) -> Result<Reply, String> {
        if tool == "board_watch" {
            return Ok(Reply::json(&json!({"asked": false,
                "note": "There is no window, so nobody can ask for you. Do not wait."})));
        }
        let allowed = |storage: &Storage| Allowed::headless(storage, &self.allow);
        let done = self
            .read_files(tool, &args, allowed, || ())
            .and_then(|files| {
                let mut board = lock(&self.board);
                run(&mut board, &self.company, agent, tool, &args, files)
            });
        done.map_err(|e| format!("{e:#}"))
    }
}

/// A host that answers nothing while the person has AI assistants switched off.
pub struct Switched<H, F> {
    pub host: H,
    pub off: F,
}

impl<H: Host, F: Fn() -> bool + Send + Sync> Host for Switched<H, F> {
    fn call(&self, agent: &Agent, tool: &str, args: Value, stop: &Stop) -> Result<Reply, String> {
        match (self.off)() {
            true => Err(AI_OFF.into()),
            false => self.host.call(agent, tool, args, stop),
        }
    }
}

/// Wakes the sleeping window.
pub struct Wake {
    call: Box<dyn Fn() + Send + Sync>,
    /// A wake-up is already waiting behind a save.
    queued: AtomicBool,
}

impl Wake {
    pub fn new(call: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            call: Box::new(call),
            queued: AtomicBool::new(false),
        })
    }

    pub fn now(&self) {
        (self.call)();
    }

    /// Wake the window once what is waiting to be saved has been written, so
    /// that it hears of a failure. The callback runs on the save thread and
    /// must not lock the board.
    pub fn after_save(self: &Arc<Self>, board: &Board) {
        if board.save_pending() && !self.queued.swap(true, Ordering::SeqCst) {
            let wake = self.clone();
            board.after_save(move |_| {
                wake.queued.store(false, Ordering::SeqCst);
                wake.now();
            });
        }
    }
}

/// The window's host: the same calls with a person at the board, followed by a
/// wake-up when one changed something the window shows. The window sleeps
/// until then.
pub struct Waking {
    pub host: BoardHost,
    pub desk: Arc<Desk>,
    pub wake: Arc<Wake>,
    pub gate: Arc<Gate>,
    /// Set, with the board locked, while the window is closing or opening
    /// another board: an edit then would be lost.
    pub leaving: Arc<AtomicBool>,
    /// Runs once where a call works without the board, for tests to hold it.
    #[cfg(test)]
    pub meanwhile: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// The answer with more in it, if it is an object.
fn with(mut reply: Reply, news: Map<String, Value>) -> Reply {
    if let Some(first) = reply.text.first_mut()
        && let Ok(Value::Object(mut all)) = serde_json::from_str(first)
    {
        all.extend(news);
        *first = Value::Object(all).to_string();
    }
    reply
}

impl Host for Waking {
    fn call(&self, agent: &Agent, tool: &str, args: Value, stop: &Stop) -> Result<Reply, String> {
        let company = &self.host.company;
        if company.is_off() {
            return Err(AI_OFF.into());
        }
        // The window shows who is there, so it hears when that changes.
        let visit = company.enter(agent, tool == "board_watch");
        if visit.news {
            self.wake.now();
        }
        let before = self.desk.mail();
        let caller = self.desk.begin(&agent.id, stop);
        if self.desk.mail() != before {
            self.wake.now();
        }
        let reply = self.work(agent, tool, args, &caller);
        // These two bring the message itself.
        let reply = match tool {
            "board_read" | "board_watch" => reply,
            _ => reply.map(|r| {
                let before = self.desk.mail();
                let reply = self.desk.hint(&caller, company.is_here(&agent.id), r);
                if self.desk.mail() != before {
                    self.wake.now();
                }
                reply
            }),
        };
        if let Some(waited) = self.desk.given(&agent.id) {
            // Its app may have given up on a wait long ago.
            let time = if waited { STARTING } else { THINKING };
            company.works(&agent.id, time);
        }
        // Closed meanwhile, it may have been given something since.
        let closed = self.closed(&agent.id);
        if visit.leave() || closed {
            self.wake.now();
        }
        reply
    }

    fn here(&self, agent: &Agent, there: bool) {
        let news = self.host.company.here(agent, there);
        if self.closed(&agent.id) || news {
            self.wake.now();
        }
    }

    fn lost(&self, agent: &Agent, stop: &Stop) {
        let company = &self.host.company;
        if self.desk.lost(&agent.id, stop, company.is_here(&agent.id)) {
            company.works(&agent.id, WORKING);
            self.closed(&agent.id);
            self.wake.now();
        }
    }

    /// Ask the person about the files a call names. What cannot work anyway is
    /// refused first, so that they are not asked for nothing.
    fn ask(&self, agent: &Agent, tool: &str, args: &Value, stop: &Stop) -> Result<(), String> {
        let paths = paths(tool, args);
        if paths.is_empty() {
            return Ok(());
        }
        let ask = || {
            if tool == "board_edit" {
                parse_ops(args)?;
            }
            let board = lock(&self.host.board);
            ensure!(!self.leaving.load(Ordering::SeqCst), LEAVING);
            check_revision(&board, args)?;
            let (storage, round) = (board.storage.clone(), self.gate.round());
            // Looked at after the round: switched off before it, this sees that, and
            // afterwards the round is over.
            ensure!(!self.host.company.is_off(), AI_OFF);
            drop(board);
            // It is there, also if this is the first that it asks for.
            let visit = self.host.company.enter(agent, false);
            // The question names it as the rest of the window does.
            let agent = Agent {
                id: agent.id.clone(),
                name: self.host.company.called(agent),
                folder: None,
            };
            let done = self.gate.admit(&agent, &storage, &paths, round, stop);
            drop(visit);
            // The window has to see that this is over, to tell when it no longer works.
            self.wake.now();
            done
        };
        ask().map_err(|e| match self.host.company.is_off() {
            true => AI_OFF.into(),
            false => format!("{e:#}"),
        })
    }
}

impl Waking {
    /// If the app of this AI was closed, what waits for it is for the person to give
    /// to another, or for the next AI if there is none. To be asked again after
    /// something was given to an AI that was open just before. True if there is any.
    pub fn closed(&self, id: &str) -> bool {
        let company = &self.host.company;
        if !company.has_left(id) {
            return false;
        }
        lock(&self.host.board).ai_closed(id);
        let called = company.name(id).unwrap_or_default();
        let held = company.is_anyone_here().then_some(&*called);
        self.desk.release(id, held)
    }

    fn work(
        &self,
        agent: &Agent,
        tool: &str,
        args: Value,
        caller: &Caller,
    ) -> Result<Reply, String> {
        let company = &self.host.company;
        if tool == "board_watch" {
            let seconds = args["seconds"].as_u64().unwrap_or(DEFAULT_WAIT);
            let time = Duration::from_secs(seconds.clamp(1, LONGEST_WAIT));
            let paused = || company.is_off();
            let reply = self.desk.watch(&self.host.board, caller, time, &paused);
            self.wake.now();
            return Ok(reply);
        }
        let say = |e: anyhow::Error| format!("{e:#}");
        if tool == "board_view" {
            let snapshot = self.snapshot(&args).map_err(say)?;
            self.meanwhile();
            return view(&snapshot, &args).map_err(say);
        }
        let files = self
            .host
            .read_files(tool, &args, |s| self.gate.allowed(s), || self.meanwhile())
            .map_err(say)?;
        // A view is not claimed to be saved, so only these wait for the disk.
        let waits = matches!(tool, "board_edit" | "board_add_image" | "board_history");
        let changes = waits || tool == "board_focus";
        let before = (self.host.shown(), self.desk.mail());
        let mut written = None;
        let reply = {
            let mut board = lock(&self.host.board);
            if changes && self.leaving.load(Ordering::SeqCst) {
                if let Some(files) = files {
                    files.discard();
                }
                return Err(LEAVING.into());
            }
            if self.host.company.is_off() {
                if let Some(files) = files {
                    files.discard();
                }
                return Err(AI_OFF.into());
            }
            // What differs now is the person's doing; what differs after the call is not.
            self.desk.notice(&board);
            let (items, view) = (board.doc.items.clone(), board.doc.view);
            let (selection, comments) = (board.selection.clone(), board.doc.comments.clone());
            let reply = run(&mut board, &self.host.company, agent, tool, &args, files);
            self.desk.absorb(&board);
            self.report(agent, tool, &board, (&items, &comments), view, selection);
            if waits && reply.is_ok() {
                let (tx, rx) = mpsc::channel();
                board.hurry_saves();
                board.after_save(move |error| {
                    let _ = tx.send(error);
                });
                written = Some(rx);
            }
            self.wake.after_save(&board);
            match reply {
                Ok(reply) if tool == "board_read" => Ok(self.desk.read(&board, caller, reply)),
                reply => reply.map_err(say),
            }
        };
        // A failed call may still have left a message, so compare either way.
        if (self.host.shown(), self.desk.mail()) != before {
            self.wake.now();
        }
        // Waited for without the board, so the window and other calls go on.
        match written.map(|rx| rx.recv()) {
            Some(Ok(Some(error))) => reply.map(|r| not_saved(r, &error)),
            Some(Err(_)) => reply.map(|r| not_saved(r, "the save thread stopped")),
            _ => reply,
        }
    }
}

/// The files a call names.
fn paths(tool: &str, args: &Value) -> Vec<PathBuf> {
    let named = |v: &Value| v["path"].as_str().map(PathBuf::from);
    match tool {
        "board_add_image" => named(args).into_iter().collect(),
        "board_edit" => {
            let ops = args["ops"].as_array().into_iter().flatten();
            ops.filter_map(named).collect()
        }
        _ => Vec::new(),
    }
}

/// What a call read from files, not yet on the board.
struct Files {
    /// The board they were read for.
    storage: Storage,
    items: Vec<Item>,
    /// The batch that puts them there, or `None` for `board_add_image`.
    ops: Option<Vec<Op>>,
    /// Which pages of a PDF are missing.
    failed: Option<String>,
}

impl Files {
    fn discard(&self) {
        assets::discard(&self.storage, &self.items);
    }

    /// Put them on the board, if it is still the one they were read for and at
    /// the revision the call asked for.
    fn apply(
        self,
        board: &mut Board,
        company: &Company,
        agent: &Agent,
        args: &Value,
    ) -> Result<Reply> {
        let done = if same_storage(&board.storage, &self.storage) {
            check_revision(board, args).and_then(|()| match self.ops {
                Some(ops) => edit(board, company, agent, args, ops),
                None => add(board, args, self.items.clone()),
            })
        } else {
            Err(anyhow::anyhow!(
                "Another board was opened while the files were read, so nothing was added. \
                 Read the board again."
            ))
        };
        if done.is_err() {
            assets::discard(&self.storage, &self.items);
        }
        done.map(|reply| match self.failed {
            Some(failed) => reply.and(failed),
            None => reply,
        })
    }
}

/// Whether both are the same opened board, not only the same place on disk.
pub fn same_storage(a: &Storage, b: &Storage) -> bool {
    match (a, b) {
        (Storage::Packed(a), Storage::Packed(b)) => Arc::ptr_eq(a, b),
        (Storage::Folder(_, a, _), Storage::Folder(_, b, _)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

/// The change happened, so this is not an error, which would invite a repeat.
fn not_saved(mut reply: Reply, error: &str) -> Reply {
    if let Some(text) = reply.text.first_mut()
        && let Ok(Value::Object(mut all)) = serde_json::from_str(text)
    {
        all.insert("saved".into(), json!(false));
        *text = Value::Object(all).to_string();
    }
    reply.and(format!(
        "The change is on the board in the window but NOT saved to disk: {error}. \
         The person can see this. Do not repeat the change."
    ))
}

impl Waking {
    /// Have the window say what a call did, for a person who looked elsewhere.
    fn report(
        &self,
        agent: &Agent,
        tool: &str,
        board: &Board,
        (items, comments): (&Arc<Vec<Item>>, &Arc<Vec<Comment>>),
        from: View,
        selection: Vec<u64>,
    ) {
        let by = || self.host.company.called(agent);
        if !Arc::ptr_eq(items, &board.doc.items)
            && let Some(what) = company::difference(items, &board.doc.items)
        {
            // Undone or done again, it is the same change, and its line tells.
            if tool != "board_history" {
                let step = board.last_step(&agent.id);
                self.host.company.did(agent, &what, step);
            }
            self.host.company.tell(News::Changed { by: by(), what });
        }
        if !Arc::ptr_eq(comments, &board.doc.comments) {
            let before: HashMap<u64, usize> =
                comments.iter().map(|c| (c.id, c.thread.len())).collect();
            for c in board.doc.comments.iter() {
                for n in before.get(&c.id).copied().unwrap_or(0)..c.thread.len() {
                    self.host.company.commented(agent, c.id, n);
                }
            }
            let said = |all: &[Comment]| all.iter().map(|c| c.thread.len()).sum::<usize>();
            let what = match board.doc.comments.len() > comments.len() {
                true => "left a comment",
                false if said(&board.doc.comments) > said(comments) => "answered a comment",
                false => "marked a comment as done",
            };
            self.host.company.did(agent, what, None);
            let what = what.into();
            self.host.company.tell(News::Changed { by: by(), what });
        }
        let to = board.doc.view;
        if to.center != from.center || to.zoom != from.zoom {
            self.host.company.tell(News::Moved {
                from,
                selection,
                to,
                by: by(),
            });
        }
    }

    fn meanwhile(&self) {
        #[cfg(test)]
        {
            let held = lock(&self.meanwhile).take();
            if let Some(held) = held {
                held();
            }
        }
    }

    /// The board as it is now, to draw while others use the real one. Items are
    /// shared until someone changes them.
    fn snapshot(&self, args: &Value) -> Result<Board> {
        let board = lock(&self.host.board);
        check_revision(&board, args)?;
        let mut snapshot = Board::from_document(board.storage.clone(), board.doc.clone());
        snapshot.screen = board.screen;
        Ok(snapshot)
    }
}

impl BoardHost {
    /// Read the files a call names before the board is taken for it. `None`
    /// when it names none. The one place where that happens for an AI: `allowed`
    /// says which it may have.
    fn read_files(
        &self,
        tool: &str,
        args: &Value,
        allowed: impl FnOnce(&Storage) -> Allowed,
        meanwhile: impl FnOnce(),
    ) -> Result<Option<Files>> {
        let ops = match tool {
            "board_add_image" => None,
            "board_edit" => {
                let ops = parse_ops(args)?;
                let reads =
                    |op: &Op| matches!(op, Op::Image { .. } | Op::Video { .. } | Op::Model { .. });
                if !ops.iter().any(reads) {
                    return Ok(None);
                }
                Some(ops)
            }
            _ => return Ok(None),
        };
        let storage = {
            let board = lock(&self.board);
            check_revision(&board, args)?;
            board.storage.clone()
        };
        meanwhile();
        let allowed = allowed(&storage);
        let open = |path: &Path| allowed.open(path);
        let Some(ops) = ops else {
            let Pages { items, failed } = read_image(&storage, args, &open)?;
            return Ok(Some(Files {
                storage,
                items,
                ops: None,
                failed,
            }));
        };
        let mut files = Files {
            storage,
            items: Vec::new(),
            ops: None,
            failed: None,
        };
        let mut ready = Vec::with_capacity(ops.len());
        for (n, op) in ops.into_iter().enumerate() {
            let name = op.name();
            match op.prepare(&files.storage, &open) {
                Ok(op) => {
                    if let Op::Put { item } = &op {
                        files.items.push((**item).clone());
                    }
                    ready.push(op);
                }
                Err(e) => {
                    files.discard();
                    bail!("Operation {} ({name}): {e:#}", n + 1);
                }
            }
        }
        files.ops = Some(ready);
        Ok(Some(files))
    }

    /// Revision (items and background), selection, camera and message.
    fn shown(&self) -> (u64, Vec<u64>, [f64; 3], usize) {
        let board = lock(&self.board);
        let view = board.doc.view;
        let camera = [view.center[0], view.center[1], view.zoom];
        let (revision, selection) = (board.doc.revision, board.selection.clone());
        drop(board);
        (revision, selection, camera, self.company.messages())
    }
}

/// The most changed items, new comments and selected ids one answer lists.
const CHANGES: usize = 20;
const COMMENTS: usize = 10;
const SELECTED: usize = 50;
/// The most names of unknown fields told for one item.
const NEWER: usize = 20;
/// How many messages may wait for an AI before the person can write no more.
pub const MESSAGES: usize = 10;
/// AIs whose last look is remembered.
const AGENTS: usize = 32;

/// Something the person said to the AIs.
#[derive(Clone)]
struct Message {
    /// Stays the same when it is handed out again. Never used twice, also not by
    /// another window or after a restart, as an AI takes the same id for a repeat.
    id: u64,
    said: Said,
    /// The AI it is for, or whichever comes first.
    to: Option<String>,
    /// What that AI was called, once its app is closed while others are open. The
    /// person then says who gets it: it was said to that one alone.
    closed: Option<String>,
}

#[derive(Clone)]
enum Said {
    Text {
        text: String,
        /// The spot on the board they wrote it at, which is what "here" means.
        at: Option<Pt>,
    },
    /// A new comment or reply: comment id and place in its thread.
    Comment(u64, usize),
    /// They allowed these files after the AI had stopped waiting for that.
    Allowed { text: String, files: Vec<PathBuf> },
}

/// Where the messages and comments of the person are, as far as Refdesk knows.
#[derive(Debug, PartialEq)]
pub struct Mail {
    /// What no AI has had yet, by the AI that it is for.
    pub waiting: Vec<Waiting>,
    /// The AIs that were handed some and have not shown that they arrived.
    pub sent: Vec<String>,
}

/// Where each message of the person is. One that is in none of these was dropped, or
/// nobody knows.
#[derive(Debug, Default, PartialEq)]
pub struct Fates {
    /// No AI has had it yet.
    pub waiting: Vec<u64>,
    /// Handed to an AI that has not shown that it arrived.
    pub sent: Vec<u64>,
    pub read: Vec<u64>,
}

#[derive(Debug, PartialEq)]
pub struct Waiting {
    pub to: Option<String>,
    /// What that AI was called, if it was closed: see [`Message::closed`].
    pub closed: Option<String>,
    pub count: usize,
    /// How many of them the person can give to another AI.
    pub free: usize,
}

impl Message {
    fn is_text(&self) -> bool {
        matches!(self.said, Said::Text { .. })
    }
    /// What was allowed for the files of one AI is nothing for another.
    fn is_allowed(&self) -> bool {
        matches!(self.said, Said::Allowed { .. })
    }
    fn is_for(&self, agent: &str) -> bool {
        self.to.as_deref().is_none_or(|to| to == agent)
    }
}

/// Take out what this AI may have: all but the messages for another one.
fn take_for(pending: &mut Vec<Message>, agent: &str) -> Vec<Message> {
    pending.extract_if(.., |m| m.is_for(agent)).collect()
}

/// One call of an AI.
struct Caller<'a> {
    id: &'a str,
    stop: &'a Stop,
    /// The desk's clock when it began.
    began: u64,
}

/// What an answer brought to an AI, until it is taken to have arrived.
///
/// After an answer given at once, the next call of that AI shows that. It shows
/// nothing after a `board_watch` that waited: the app may have given up on that one
/// without a word and gone on. So the first answer to a call that began later says
/// the same once more, at once, and the call after that ends it. Calls that began
/// before the message was handed over count for nothing.
struct Held {
    agent: String,
    messages: Vec<Message>,
    /// What the AI had seen of the changes before that answer.
    since: Option<u64>,
    /// The desk's clock when it was handed over.
    at: u64,
    /// The call had waited for it.
    waited: bool,
    /// It was said again.
    again: bool,
    /// Of the call that said it last.
    stop: Stop,
}

impl Held {
    /// Whether the answer to this call says it again.
    fn is_due(&self, caller: &Caller) -> bool {
        self.agent == caller.id && self.waited && !self.again && self.at < caller.began
    }
}

/// The latest the person did to one item.
struct Touch {
    /// When they added it, or 0 for an item that was there before.
    added: u64,
    at: u64,
    deleted: bool,
    /// What it was, for an item that is gone.
    kind: &'static str,
    bounds: Rect,
}

struct Waiter {
    ticket: u64,
    agent: String,
    stop: Stop,
    messages: Vec<Message>,
}

struct State {
    root: PathBuf,
    /// The board as last accounted for.
    items: Arc<Vec<Item>>,
    comments: Arc<Vec<Comment>>,
    noticed: HashSet<(u64, usize)>,
    /// Counts the times the person changed something.
    seq: u64,
    touched: HashMap<u64, Touch>,
    /// When the person last opened another board.
    opened: u64,
    /// Each AI and the `seq` it has seen, least recently used first.
    looked: VecDeque<(String, u64)>,
    /// What no AI has had yet, oldest first.
    pending: Vec<Message>,
    /// What one was handed that may not have arrived.
    held: Vec<Held>,
    /// Counts the calls and what is handed over, to tell what came first.
    clock: u64,
    /// The id of the latest message.
    last_id: u64,
    /// Watches in progress, oldest first.
    waiting: Vec<Waiter>,
    tickets: u64,
    /// The AI that has just shown that a message of the person arrived.
    took: Option<String>,
    /// The latest messages that arrived.
    read: VecDeque<u64>,
    /// Those that were handed something, until each has been asked about, and
    /// whether it had waited for that.
    given: HashMap<String, bool>,
}

/// What passes between the person at the window and the AIs: their messages
/// and comments, and what they changed since each AI last looked.
///
/// Every message or comment goes to exactly one AI: the one that started
/// waiting last, else the first to call `board_watch` or `board_read`.
/// Waking them all would spend every one's usage on one question. What may not
/// have reached that AI is handed out again: see [`Held`]. What was said to one
/// AI never goes to another by itself, or two of them would do its work.
///
/// Changes are found by comparing the board with the one last accounted for,
/// around every AI call, so that an AI's edits are never counted as the
/// person's. The board is always locked before the desk.
pub struct Desk(Mutex<State>);

impl Desk {
    pub fn new(board: &Board) -> Self {
        Self(Mutex::new(State {
            root: board.root.clone(),
            items: board.doc.items.clone(),
            comments: board.doc.comments.clone(),
            noticed: persons(&board.doc.comments).collect(),
            seq: 0,
            touched: HashMap::new(),
            opened: 0,
            looked: VecDeque::new(),
            pending: Vec::new(),
            held: Vec::new(),
            clock: 0,
            last_id: 0,
            waiting: Vec::new(),
            tickets: 0,
            took: None,
            read: VecDeque::new(),
            given: HashMap::new(),
        }))
    }

    /// Account for what the person did in the window. A new comment of theirs
    /// wakes a waiting AI. Cheap when nothing changed.
    pub fn notice(&self, board: &Board) {
        lock(&self.0).notice(board, None);
    }

    /// The same right after a comment of theirs, which is for the AI `to`.
    pub fn commented(&self, board: &Board, to: Option<String>) {
        lock(&self.0).notice(board, to);
    }

    /// The person asks for an AI. An empty text means: look at what I did.
    /// `to` is the AI it is for, if the window knows that its app is open: see
    /// [`Waking::closed`].
    /// The number of the message, for its [`Fates`].
    pub fn ask(&self, board: &Board, text: &str, at: Option<Pt>, to: Option<String>) -> u64 {
        let mut state = lock(&self.0);
        state.notice(board, None);
        let text = text.trim().to_owned();
        state.say(Said::Text { text, at }, to)
    }

    /// What became of the messages of the person, by their numbers.
    pub fn fates(&self) -> Fates {
        let state = lock(&self.0);
        let texts = |messages: &[Message]| -> Vec<u64> {
            let texts = messages.iter().filter(|m| m.is_text());
            texts.map(|m| m.id).collect()
        };
        let mut waiting = texts(&state.pending);
        for waiter in &state.waiting {
            waiting.extend(texts(&waiter.messages));
        }
        Fates {
            waiting,
            sent: state.held.iter().flat_map(|h| texts(&h.messages)).collect(),
            read: state.read.iter().copied().collect(),
        }
    }

    /// Whether so many messages wait that the person cannot write another.
    pub fn is_full(&self) -> bool {
        let state = lock(&self.0);
        state.pending.iter().filter(|m| m.is_text()).count() >= MESSAGES
    }

    /// Tell the AI `to` that it may read `files` now, which it no longer waits for.
    pub fn allow(&self, board: &Board, text: String, files: Vec<PathBuf>, to: String) {
        let mut state = lock(&self.0);
        state.notice(board, None);
        state.say(Said::Allowed { text, files }, Some(to));
    }

    /// The person took back what they allowed for this folder or file.
    pub fn revoked(&self, path: &Path) {
        let holds = |m: &Message| match &m.said {
            Said::Allowed { files, .. } => !files.iter().any(|f| f.starts_with(path)),
            _ => true,
        };
        lock(&self.0).everywhere(|messages| messages.retain(holds));
    }

    /// A call begins, which shows that what needs no repeat has arrived.
    fn begin<'a>(&self, id: &'a str, stop: &'a Stop) -> Caller<'a> {
        let mut state = lock(&self.0);
        let arrived = |h: &mut Held| h.agent == id && (h.again || !h.waited);
        let arrived: Vec<Held> = state.held.extract_if(.., arrived).collect();
        if arrived.iter().any(|h| state.is_open(&h.messages)) {
            state.took = Some(id.to_owned());
        }
        let texts = arrived.iter().flat_map(|h| &h.messages);
        let texts: Vec<u64> = texts.filter(|m| m.is_text()).map(|m| m.id).collect();
        state.read.extend(texts);
        while state.read.len() > READ {
            state.read.pop_front();
        }
        state.clock += 1;
        let began = state.clock;
        Caller { id, stop, began }
    }

    /// The app of this AI was closed. What waits for it, and what it was handed and
    /// never came back after, is for the person to decide on if others are open: it
    /// was `called` so. Else it is for the next that comes. True if that is anything.
    fn release(&self, agent: &str, called: Option<&str>) -> bool {
        let mut state = lock(&self.0);
        let held: Vec<Held> = state.held.extract_if(.., |h| h.agent == agent).collect();
        let any = !held.is_empty();
        let unheard = held.into_iter().filter(|h| !h.again);
        let mut back: Vec<Message> = unheard.flat_map(|h| h.messages).collect();
        let for_it = |m: &mut Message| m.to.as_deref() == Some(agent) && m.closed.is_none();
        back.extend(state.pending.extract_if(.., for_it));
        // Also what a wait of it was just about to bring.
        for waiter in &mut state.waiting {
            back.extend(waiter.messages.extract_if(.., for_it));
        }
        back.retain(|m| !m.is_allowed());
        for message in &mut back {
            message.to = called.map(|_| agent.to_owned());
            message.closed = called.map(str::to_owned);
        }
        state.put_back(back) || any
    }

    /// The person gives what waits for the AI `from`, or for whichever comes first,
    /// to the AI `to`, or drops it.
    pub fn give(&self, from: Option<&str>, to: Option<&str>) {
        let mut state = lock(&self.0);
        let theirs = |m: &mut Message| m.to.as_deref() == from && !m.is_allowed();
        let mut given: Vec<Message> = state.pending.extract_if(.., theirs).collect();
        let Some(to) = to else { return };
        for message in &mut given {
            (message.to, message.closed) = (Some(to.to_owned()), None);
        }
        state.put_back(given);
    }

    /// The answer to this call did not reach the AI, so what it brought waits again:
    /// for the same AI if its app is still there. True if that is anything.
    fn lost(&self, agent: &str, stop: &Stop, here: bool) -> bool {
        let mut state = lock(&self.0);
        let mut back = Vec::new();
        for mut held in state
            .held
            .extract_if(.., |h| h.stop.is(stop))
            .collect::<Vec<_>>()
        {
            if held.again {
                // It is still open whether the answer before came through.
                held.again = false;
                state.held.push(held);
            } else {
                state.set_seen(agent, held.since);
                back.extend(held.messages);
            }
        }
        // Only the one that asked for files can try again.
        back.retain(|m| here || !m.is_allowed());
        if here {
            back.iter_mut().for_each(|m| m.to = Some(agent.to_owned()));
        }
        state.put_back(back)
    }

    /// Whether this AI had waited for what it was handed since this was asked last.
    fn given(&self, agent: &str) -> Option<bool> {
        lock(&self.0).given.remove(agent)
    }

    /// Say in the answer of any other call what the person wrote meanwhile, so
    /// that the AI can still change course. It has to come for it: many apps let a
    /// program make several calls at once and never show the AI all the answers.
    /// From then on it is for this AI, if its app is known to be open (`here`), or
    /// another would start on it too.
    fn hint(&self, caller: &Caller, here: bool, reply: Reply) -> Reply {
        let mut state = lock(&self.0);
        let mut news = state.hand(caller, Vec::new(), None, false);
        let own = state.pending.iter().filter(|m| m.is_for(caller.id));
        let said: Vec<String> = own
            .filter_map(|m| match &m.said {
                Said::Text { text, .. } if text.is_empty() => Some("Look at what I did".into()),
                Said::Text { text, .. } | Said::Allowed { text, .. } => Some(text.clone()),
                Said::Comment(id, n) => {
                    let (_, text) = state.comment(*id, *n)?;
                    Some(format!("Comment {id}: {text}"))
                }
            })
            .collect();
        if !said.is_empty() {
            news.insert("person_wrote".into(), json!(said.join("\n")));
        }
        if here {
            let free = state.pending.iter_mut().filter(|m| m.to.is_none());
            free.for_each(|m| m.to = Some(caller.id.to_owned()));
        }
        if news.is_empty() {
            return reply;
        }
        with(reply, news)
    }

    /// What waits, and what was handed over and may not have arrived.
    pub fn mail(&self) -> Mail {
        let state = lock(&self.0);
        let mut waiting: Vec<Waiting> = Vec::new();
        for message in state.pending.iter().filter(|m| state.is_asked(m)) {
            let same = |w: &Waiting| (&w.to, &w.closed) == (&message.to, &message.closed);
            let of = waiting.iter().position(same).unwrap_or_else(|| {
                waiting.push(Waiting {
                    to: message.to.clone(),
                    closed: message.closed.clone(),
                    count: 0,
                    free: 0,
                });
                waiting.len() - 1
            });
            waiting[of].count += 1;
            waiting[of].free += usize::from(!message.is_allowed());
        }
        let mut sent: Vec<String> = Vec::new();
        for held in state.held.iter().filter(|h| state.is_open(&h.messages)) {
            if !sent.contains(&held.agent) {
                sent.push(held.agent.clone());
            }
        }
        Mail { waiting, sent }
    }

    /// The AI that a message is known to have reached since this was asked last.
    pub fn took(&self) -> Option<String> {
        lock(&self.0).took.take()
    }

    /// End every wait, because the person keeps the AIs out. What they had yet to
    /// hear is for nobody now.
    pub fn dismiss(&self) {
        let mut state = lock(&self.0);
        state.pending.clear();
        state.held.clear();
        state.took = None;
        for waiter in &mut state.waiting {
            waiter.messages.clear();
            waiter.stop.set();
        }
    }

    /// Take the board as it is after an AI's call: none of that was the person.
    fn absorb(&self, board: &Board) {
        let mut state = lock(&self.0);
        // Items in the middle of a drag cannot have been changed by the call.
        if !board.is_live() {
            state.items = board.doc.items.clone();
        }
        state.comments = board.doc.comments.clone();
        state.noticed.extend(persons(&board.doc.comments));
    }

    /// Add to the answer of `board_read` what the person asked, and what they
    /// changed since this AI's last look.
    fn read(&self, board: &Board, caller: &Caller, reply: Reply) -> Reply {
        let mut state = lock(&self.0);
        let fresh = take_for(&mut state.pending, caller.id);
        let since = state.seen(caller);
        let mut news = state.hand(caller, fresh, since, false);
        state.look(caller.id);
        // At its first look an AI gets the whole board, so there are no changes to tell.
        if let Some(since) = since {
            state.changes(board, since, &mut news);
        }
        with(reply, news)
    }

    /// Sleep until the person asks, the time is up or the call is stopped.
    /// `paused` is looked at with the desk locked, so that a wait that begins just
    /// as the person keeps the AIs out does not get past [`dismiss`](Self::dismiss).
    fn watch(
        &self,
        board: &Mutex<Board>,
        caller: &Caller,
        time: Duration,
        paused: &dyn Fn() -> bool,
    ) -> Reply {
        let stop = caller.stop;
        let deadline = Instant::now() + time;
        let stopped = || Reply::json(&json!({"asked": false, "stopped": true}));
        let ticket = {
            let board = lock(board);
            let mut state = lock(&self.0);
            state.notice(&board, None);
            if stop.is_set() || paused() {
                return stopped();
            }
            let fresh = take_for(&mut state.pending, caller.id);
            if let Some(reply) = state.answer(&board, caller, fresh, false) {
                return reply;
            }
            state.tickets += 1;
            let ticket = state.tickets;
            state.waiting.push(Waiter {
                ticket,
                agent: caller.id.to_owned(),
                stop: stop.clone(),
                messages: Vec::new(),
            });
            ticket
        };
        loop {
            stop.wait(deadline.saturating_duration_since(Instant::now()));
            let board = lock(board);
            let mut state = lock(&self.0);
            let Some(n) = state.waiting.iter().position(|w| w.ticket == ticket) else {
                return stopped();
            };
            if stop.is_set() {
                // Nobody will read an answer, so what it was given goes to another.
                let back = state.waiting.remove(n).messages;
                state.pending.splice(..0, back);
                state.dispatch();
                return stopped();
            }
            let fresh = std::mem::take(&mut state.waiting[n].messages);
            if let Some(reply) = state.answer(&board, caller, fresh, true) {
                state.waiting.remove(n);
                return reply;
            }
            if Instant::now() >= deadline {
                state.waiting.remove(n);
                return Reply::json(&json!({"asked": false}));
            }
        }
    }
}

impl State {
    fn notice(&mut self, board: &Board, to: Option<String>) {
        if board.root != self.root {
            self.root = board.root.clone();
            self.items = board.doc.items.clone();
            self.comments = board.doc.comments.clone();
            self.noticed = persons(&board.doc.comments).collect();
            self.touched.clear();
            self.seq += 1;
            self.opened = self.seq;
            // Comment ids of the other board mean nothing here, and what was allowed
            // ended with it.
            self.everywhere(|messages| messages.retain(Message::is_text));
            return;
        }
        if !board.is_live() && !Arc::ptr_eq(&self.items, &board.doc.items) {
            self.log(&board.doc.items);
        }
        if !Arc::ptr_eq(&self.comments, &board.doc.comments) {
            self.comments = board.doc.comments.clone();
            for (comment, n) in persons(&board.doc.comments) {
                if self.noticed.insert((comment, n)) {
                    let id = self.next_id();
                    self.pending.push(Message {
                        id,
                        said: Said::Comment(comment, n),
                        to: to.clone(),
                        closed: None,
                    });
                }
            }
            self.dispatch();
        }
    }

    /// Have an AI hear this.
    fn say(&mut self, said: Said, to: Option<String>) -> u64 {
        let id = self.next_id();
        self.pending.push(Message {
            id,
            said,
            to,
            closed: None,
        });
        self.dispatch();
        id
    }

    /// Do this to the messages wherever they are.
    fn everywhere(&mut self, mut change: impl FnMut(&mut Vec<Message>)) {
        change(&mut self.pending);
        self.waiting
            .iter_mut()
            .for_each(|w| change(&mut w.messages));
        self.held.iter_mut().for_each(|h| change(&mut h.messages));
    }

    /// A comment since solved or removed is no longer asked.
    fn is_asked(&self, message: &Message) -> bool {
        match message.said {
            Said::Comment(id, n) => self.comment(id, n).is_some(),
            Said::Text { .. } | Said::Allowed { .. } => true,
        }
    }

    fn is_open(&self, messages: &[Message]) -> bool {
        messages.iter().any(|m| self.is_asked(m))
    }

    /// Note how the person's items differ from the ones last accounted for.
    fn log(&mut self, items: &Arc<Vec<Item>>) {
        let before = std::mem::replace(&mut self.items, items.clone());
        let mut old: HashMap<u64, &Item> = before.iter().map(|i| (i.id, i)).collect();
        let at = self.seq + 1;
        let mut touch = |item: &Item, new: bool, deleted: bool| {
            let entry = self.touched.entry(item.id).or_insert(Touch {
                added: if new { at } else { 0 },
                at,
                deleted,
                kind: "",
                bounds: [0.; 4],
            });
            (entry.at, entry.deleted) = (at, deleted);
            (entry.kind, entry.bounds) = (kind(item), item.outline());
            self.seq = at;
        };
        for item in items.iter() {
            match old.remove(&item.id) {
                None => touch(item, true, false),
                Some(was) if was != item => touch(item, false, false),
                Some(_) => {}
            }
        }
        old.into_values().for_each(|item| touch(item, false, true));
    }

    /// Give what is pending to the AI it is for, or else to the one that started
    /// waiting last.
    fn dispatch(&mut self) {
        for waiter in self.waiting.iter_mut().rev().filter(|w| !w.stop.is_set()) {
            let mut messages = take_for(&mut self.pending, &waiter.agent);
            if !messages.is_empty() {
                waiter.messages.append(&mut messages);
                waiter.stop.wake();
            }
        }
    }

    /// Seconds since 1970, or one more than the latest.
    fn next_id(&mut self) -> u64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        self.last_id = now.map_or(0, |t| t.as_secs()).max(self.last_id + 1);
        self.last_id
    }

    /// These wait again. True if there are any.
    fn put_back(&mut self, mut messages: Vec<Message>) -> bool {
        let any = !messages.is_empty();
        self.pending.append(&mut messages);
        self.pending.sort_by_key(|m| m.id);
        self.dispatch();
        any
    }

    /// What to tell an AI: `fresh`, which it has not had, and once more what an
    /// earlier answer brought. `since` is what it had seen of the changes, and
    /// `waited` whether the call had to wait for `fresh`.
    fn hand(
        &mut self,
        caller: &Caller,
        mut fresh: Vec<Message>,
        since: Option<u64>,
        waited: bool,
    ) -> Map<String, Value> {
        fresh.retain(|m| self.is_asked(m));
        let mut told = Vec::new();
        for held in self.held.iter_mut().filter(|h| h.is_due(caller)) {
            told.extend(held.messages.iter().cloned());
            held.again = true;
            held.stop = caller.stop.clone();
        }
        told.extend(fresh.iter().cloned());
        let news = self.asked(&told);
        if !news.is_empty() {
            self.given.insert(caller.id.to_owned(), waited);
        }
        if !fresh.is_empty() {
            // Those of an AI that never comes back.
            if self.held.len() >= AGENTS {
                self.held.remove(0);
            }
            self.clock += 1;
            self.held.push(Held {
                agent: caller.id.to_owned(),
                messages: fresh,
                since,
                at: self.clock,
                waited,
                again: false,
                stop: caller.stop.clone(),
            });
        }
        news
    }

    /// What this AI has seen of the changes, not counting an answer that is about to
    /// be repeated. `None` if it never looked.
    fn seen(&self, caller: &Caller) -> Option<u64> {
        let known = self.looked.iter().find(|l| l.0 == caller.id).map(|l| l.1);
        let due = self.held.iter().filter(|h| h.is_due(caller));
        due.map(|h| h.since).fold(known, Option::min)
    }

    /// Mark that `agent` has now seen everything.
    fn look(&mut self, agent: &str) {
        self.set_seen(agent, Some(self.seq));
    }

    /// Mark that `agent` has seen everything up to `seen`.
    fn set_seen(&mut self, agent: &str, seen: Option<u64>) {
        self.looked.retain(|l| l.0 != agent);
        let Some(seen) = seen else { return };
        if self.looked.len() >= AGENTS {
            self.looked.pop_front();
        }
        self.looked.push_back((agent.to_owned(), seen));
    }

    /// The answer of a watch that was asked for, or None when nothing is asked.
    fn answer(
        &mut self,
        board: &Board,
        caller: &Caller,
        fresh: Vec<Message>,
        waited: bool,
    ) -> Option<Reply> {
        let since = self.seen(caller);
        let mut news = self.hand(caller, fresh, since, waited);
        if news.is_empty() {
            return None;
        }
        self.look(caller.id);
        let since = since.unwrap_or(0);
        self.changes(board, since, &mut news);
        news.insert("asked".into(), json!(true));
        news.insert("revision".into(), json!(board.doc.revision));
        let chosen = &board.selection;
        let listed = &chosen[..chosen.len().min(SELECTED)];
        news.insert("selection".into(), json!(listed));
        if chosen.len() > listed.len() {
            let more = chosen.len() - listed.len();
            news.insert("selection_more".into(), json!(more));
        }
        Some(Reply::json(&Value::Object(news)))
    }

    /// What the person said in a comment, unless it is solved or gone.
    fn comment(&self, id: u64, n: usize) -> Option<(&Comment, String)> {
        let comment = self.comments.iter().find(|c| c.id == id && !c.done)?;
        let said = comment.thread.get(n)?;
        Some((comment, said.text.chars().take(500).collect()))
    }

    /// The words of these messages.
    fn asked(&self, messages: &[Message]) -> Map<String, Value> {
        let mut news = Map::new();
        let (mut ids, mut words, mut comments) = (Vec::new(), Vec::new(), Vec::new());
        for message in messages {
            match &message.said {
                Said::Text { text, at } => {
                    ids.push(message.id);
                    if !text.is_empty() {
                        words.push(text.as_str());
                    }
                    if let Some([x, y]) = at {
                        news.insert("here".into(), json!([x.round(), y.round()]));
                    }
                }
                Said::Allowed { text, .. } => {
                    ids.push(message.id);
                    words.push(text);
                }
                Said::Comment(id, n) => {
                    if let Some((comment, text)) = self.comment(*id, *n) {
                        comments.push(json!({"id": message.id, "comment": id,
                            "on_item": comment.on, "text": text}));
                    }
                }
            }
        }
        if !ids.is_empty() {
            news.insert("message".into(), json!(words.join("\n")));
            news.insert("message_ids".into(), json!(ids));
        }
        if comments.len() > COMMENTS {
            news.insert("more_comments".into(), json!(comments.len() - COMMENTS));
            comments.truncate(COMMENTS);
        }
        if !comments.is_empty() {
            news.insert("new_comments".into(), comments.into());
        }
        news
    }

    /// Add what the person changed after `since`, newest first.
    fn changes(&self, board: &Board, since: u64, news: &mut Map<String, Value>) {
        if self.opened > since {
            news.insert("another_board_opened".into(), json!(true));
        }
        let mut touched: Vec<(&u64, &Touch)> =
            self.touched.iter().filter(|t| t.1.at > since).collect();
        if touched.is_empty() {
            return;
        }
        touched.sort_unstable_by_key(|t| (std::cmp::Reverse(t.1.at), *t.0));
        let here: HashMap<u64, &Item> = board.doc.items.iter().map(|i| (i.id, i)).collect();
        let mut lists: [Vec<Value>; 3] = Default::default();
        let (mut listed, mut more) = (0, 0);
        for (&id, touch) in touched {
            let new = touch.added > since;
            // Left out: what came and went unseen, and what an AI has since
            // removed or brought back, which is not the person's doing.
            let now = here.get(&id);
            if touch.deleted == now.is_some() || (touch.deleted && new) {
                continue;
            }
            if listed == CHANGES {
                more += 1;
                continue;
            }
            listed += 1;
            let list = if touch.deleted { 2 } else { usize::from(!new) };
            let (kind, bounds) = now.map_or((touch.kind, touch.bounds), |i| (kind(i), i.outline()));
            let bounds = bounds.map(|v| v.round() as i64);
            lists[list].push(json!({"id": id, "kind": kind, "bounds": bounds}));
        }
        let mut changed = Map::new();
        for (name, list) in ["added", "changed", "deleted"].into_iter().zip(lists) {
            if !list.is_empty() {
                changed.insert(name.into(), list.into());
            }
        }
        if more > 0 {
            changed.insert("more".into(), json!(more));
        }
        if !changed.is_empty() {
            news.insert("person_changed".into(), changed.into());
        }
    }
}

/// Every comment and reply written by the person, not an AI.
fn persons(comments: &[Comment]) -> impl Iterator<Item = (u64, usize)> {
    comments.iter().flat_map(|c| {
        let own = c.thread.iter().enumerate().filter(|m| m.1.by.is_empty());
        own.map(|m| (c.id, m.0))
    })
}

fn kind(item: &Item) -> &'static str {
    match item.shape {
        Shape::Image(_) => "image",
        Shape::Video(_) => "video",
        Shape::Model(_) => "model",
        Shape::Note { .. } => "note",
        Shape::Stroke { .. } => "stroke",
        Shape::Arrow { .. } => "arrow",
        Shape::Rect => "rect",
        Shape::Unknown => "unknown",
    }
}

fn check_revision(board: &Board, args: &Value) -> Result<()> {
    if let Some(v) = args.get("revision") {
        ensure!(
            v.as_u64() == Some(board.doc.revision),
            "Board changed: it is at revision {} now. Read it again with board_read before editing.",
            board.doc.revision
        );
    }
    Ok(())
}

/// Leave the points out of a drawn line, and all but the names of what a newer
/// version wrote (`extra`): a page of them can be a megabyte, all of it paid for
/// by the AI that reads the list. Asked for by id, an item has them.
fn brief(item: &mut Value, extra: &Extra) {
    if !extra.is_empty()
        && let Some(item) = item.as_object_mut()
    {
        for name in extra.names() {
            item.remove(name);
        }
        let names = extra.names().take(NEWER);
        let names: Vec<String> = names.map(|n| n.chars().take(60).collect()).collect();
        item.insert("newer_fields".into(), json!(names));
    }
    if item["kind"] == "stroke"
        && let Some(item) = item.as_object_mut()
        && let Some(Value::Array(points)) = item.remove("points")
    {
        item.remove("pressure");
        item.insert("point_count".into(), json!(points.len()));
    }
}

/// One call for the command line's own jobs, outside any client.
pub fn handle(
    board: &mut Board,
    company: &Company,
    agent_name: &str,
    tool: &str,
    args: &Value,
) -> Result<Reply> {
    let agent = Agent {
        id: agent_name.into(),
        name: agent_name.into(),
        folder: None,
    };
    run(board, company, &agent, tool, args, None)
}

/// One call by an AI: what it changes is its own to undo. `agent.id` tells
/// the AIs apart, so none takes back another's work. `files` are those the call
/// names, already read.
fn run(
    board: &mut Board,
    company: &Company,
    agent: &Agent,
    tool: &str,
    args: &Value,
    files: Option<Files>,
) -> Result<Reply> {
    let done = board.as_ai(&agent.id, |board| match files {
        Some(files) => files.apply(board, company, agent, args),
        None => dispatch(board, company, agent, tool, args),
    });
    done.map_err(|e| match e.chain().any(|e| e.is::<Unknown>()) {
        true => anyhow::anyhow!("{e:#}. It may have been deleted: look with board_read."),
        false => e,
    })
}

fn dispatch(
    board: &mut Board,
    company: &Company,
    agent: &Agent,
    tool: &str,
    args: &Value,
) -> Result<Reply> {
    check_revision(board, args)?;
    match tool {
        "board_read" => {
            let ids = args["ids"].as_array();
            // Asked for by id, an item is found wherever it is in the stack.
            let limit = if ids.is_some() {
                usize::MAX
            } else {
                args["limit"].as_u64().unwrap_or(200).min(500) as usize
            };
            let mut state = board.state(
                args["offset"].as_u64().unwrap_or(0) as usize,
                limit,
                args["search"].as_str(),
            );
            if let Some(ids) = ids {
                let wanted: HashSet<u64> = ids.iter().filter_map(Value::as_u64).collect();
                if let Some(items) = state["items"].as_array_mut() {
                    items.retain(|it| it["id"].as_u64().is_some_and(|id| wanted.contains(&id)));
                }
            } else {
                let with = board.doc.items.iter().filter(|i| !i.extra.is_empty());
                let extras: HashMap<u64, &Extra> = with.map(|i| (i.id, &i.extra)).collect();
                for item in state["items"].as_array_mut().into_iter().flatten() {
                    let extra = item["id"].as_u64().and_then(|id| extras.get(&id));
                    brief(item, extra.copied().unwrap_or(&Extra::default()));
                }
            }
            Ok(Reply::json(&state))
        }
        "board_view" => view(board, args),
        "board_edit" => edit(board, company, agent, args, parse_ops(args)?),
        "board_focus" => {
            let targets = ["id", "view", "group", "region"]
                .into_iter()
                .filter(|k| args.get(k).is_some())
                .count();
            ensure!(targets <= 1, "Choose only one of id, view, group or region");
            let seen = board.doc.view;
            if let Some(id) = args.get("id") {
                // Shown, not selected: what is selected is the person's say.
                let selection = board.selection.clone();
                board.focus(Some(id.as_u64().context("expected an item id")?))?;
                board.selection = selection;
            } else if let Some(view) = args.get("view") {
                board.recall_view(view.as_str().context("expected a view name")?)?;
            } else if let Some(group) = args.get("group") {
                board.focus_group(group.as_str().context("expected a group path")?)?;
            } else if let Some(region) = args.get("region") {
                let region = parse_region(region)?;
                board.doc.view = View::fit(region, board.screen, 32.);
            } else {
                board.focus(None)?;
            }
            let view = board.doc.view;
            if view.center != seen.center || view.zoom != seen.zoom {
                board.save()?;
            }
            Ok(Reply::json(&json!({
                "revision": board.doc.revision,
                "viewport": board.doc.view.region(board.screen),
            })))
        }
        "board_history" => {
            let direction = args["direction"].as_str().context("Specify undo or redo")?;
            ensure!(matches!(direction, "undo" | "redo"), "Specify undo or redo");
            let redo = direction == "redo";
            ensure!(
                board.can_history(Some(&agent.id), redo),
                "You have no change of your own to {direction}. The person's are theirs."
            );
            let left = board.history_of(Some(&agent.id), redo)?;
            let mut said = json!({"revision": board.doc.revision});
            if !left.items.is_empty() {
                let listed = &left.items[..left.items.len().min(CHANGES)];
                let listed: Vec<Value> = listed
                    .iter()
                    .map(|(id, why)| json!({"id": id, "why": why.word()}))
                    .collect();
                said["left"] = listed.into();
                if left.items.len() > CHANGES {
                    said["left_more"] = json!(left.items.len() - CHANGES);
                }
            }
            if !left.names.is_empty() {
                said["left_names"] = json!(left.names);
            }
            Ok(Reply::json(&said))
        }
        "board_say" => {
            let text = args["text"].as_str().context("expected text")?;
            ensure!(!text.is_empty(), TOO_LONG);
            check_said(text)?;
            company.say(agent, text);
            Ok(Reply::json(&json!({"said": text})))
        }
        _ => bail!("Unknown tool: {tool}"),
    }
}

/// The longest message to the person, in bytes.
const SAID: usize = 1000;
/// Of so many messages it is kept that they arrived: as many as a conversation has.
const READ: usize = 100;
const TOO_LONG: &str = "what you say must be 1-1000 characters";

fn check_said(text: &str) -> Result<()> {
    ensure!(text.len() <= SAID, TOO_LONG);
    Ok(())
}

/// A place on a board, where every item could be too.
fn parse_region(region: &Value) -> Result<Rect> {
    let region = serde_json::from_value(region.clone())?;
    check_rect(region)?;
    Ok(region)
}

/// The operations of a `board_edit`, before anything of the call is done.
fn parse_ops(args: &Value) -> Result<Vec<Op>> {
    check_said(args["say"].as_str().unwrap_or_default())?;
    let ops: Vec<Op> = serde_json::from_value(args["ops"].clone()).context("expected ops")?;
    ensure!((1..=512).contains(&ops.len()), "expected 1-512 operations");
    Ok(ops)
}

fn edit(
    board: &mut Board,
    company: &Company,
    agent: &Agent,
    args: &Value,
    ops: Vec<Op>,
) -> Result<Reply> {
    if let Some(text) = args["say"].as_str().filter(|t| !t.trim().is_empty()) {
        company.say(agent, text);
    }
    let ids = board.edit(ops, By::agent(&agent.name))?;
    if args["fit"] == true {
        board.focus(None)?;
    }
    Ok(Reply::json(
        &json!({"ids": ids, "revision": board.doc.revision, "bounds": board.area()}),
    ))
}

fn view(board: &Board, args: &Value) -> Result<Reply> {
    let width = args["width"].as_u64().unwrap_or(1100).clamp(128, 2560) as f64;
    let viewport = board.doc.view.region(board.screen);
    let (items, region, margin): (Vec<&refdesk_core::Item>, _, f64) =
        if let Some(id) = args["id"].as_u64() {
            let item = &board.doc.items[board.index(id)?];
            ensure!(
                matches!(item.shape, Shape::Image(refdesk_core::Picture { .. })),
                "id must be a reference image"
            );
            (vec![item], item.bounds, 0.)
        } else if let Some(ids) = args["ids"].as_array() {
            let wanted: HashSet<u64> = ids.iter().filter_map(Value::as_u64).collect();
            let items: Vec<_> = board
                .doc
                .items
                .iter()
                .filter(|i| wanted.contains(&i.id) && !i.is_unknown())
                .collect();
            let region = bounds(items.iter().map(|i| i.ink_bounds())).unwrap_or(viewport);
            (items, region, 32.)
        } else if args["all"] == true {
            (
                board.doc.items.iter().collect(),
                board.area().unwrap_or(viewport),
                32.,
            )
        } else if let Some(region) = args.get("region") {
            let region = parse_region(region)?;
            (board.doc.items.iter().collect(), region, 0.)
        } else {
            (board.doc.items.iter().collect(), viewport, 0.)
        };
    let [_, _, rw, rh] = region;
    let size = [
        width,
        ((width - 2. * margin) * rh.max(1.) / rw.max(1.) + 2. * margin)
            .round()
            .clamp(100., 2048.),
    ];
    let pixels = size.map(|v| v.max(1.) as u32);
    let view = View::fit(region, size, margin);
    let owned: Vec<refdesk_core::Item> = items.iter().map(|i| (*i).clone()).collect();
    let scene = refdesk_render::Scene {
        items: &owned,
        view,
        size: pixels,
        background: Some(board.doc.background.as_deref().unwrap_or(BG)),
        max_side: 2048,
    };
    let picture = refdesk_render::render(&scene, &board.storage)
        .with_context(|| "drawing the board view".to_string())?;
    let png = refdesk_render::png(&picture)?;
    Ok(Reply::json(
        &json!({"region": view.region(size), "pixels": pixels, "revision": board.doc.revision}),
    )
    .picture("image/png", png))
}

/// The picture or PDF `board_add_image` names, read into `storage`.
fn read_image(storage: &Storage, args: &Value, open: &assets::Open) -> Result<Pages> {
    let width = args["width"].as_f64();
    if let Some(path) = args["path"].as_str() {
        return pdf::import_any(storage, Path::new(path), width, open, pdf::UNASKED);
    }
    let items = if let Some(svg) = args["svg"].as_str() {
        assets::import_bytes(storage, "drawing.svg", svg.as_bytes(), width)?
    } else if let Some(data) = args["data"].as_str() {
        let bytes = B64.decode(data).context("expected base64 data")?;
        assets::import_bytes(storage, sniff_name(&bytes), &bytes, width)?
    } else if args.get("url").is_some() {
        bail!("web addresses are not fetched in this build; download the picture first");
    } else {
        bail!("expected one of path, svg or data");
    };
    Ok(Pages {
        items,
        failed: None,
    })
}

fn add(board: &mut Board, args: &Value, items: Vec<Item>) -> Result<Reply> {
    let at = match (args["x"].as_f64(), args["y"].as_f64()) {
        (Some(x), Some(y)) => Some([x, y]),
        _ => None,
    };
    // What is selected is the person's say, also when an AI adds something.
    let selection = board.selection.clone();
    let ids = board.add_new(items, at)?;
    board.selection = selection;
    Ok(Reply::json(
        &json!({"ids": ids, "revision": board.doc.revision}),
    ))
}

fn sniff_name(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "image.png"
    } else if bytes.starts_with(b"GIF8") {
        "image.gif"
    } else if bytes.starts_with(b"RIFF") {
        "image.webp"
    } else {
        "image.jpg"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refdesk_engine::board::By;
    use std::{
        sync::{atomic::AtomicUsize, mpsc},
        thread,
    };

    impl Desk {
        /// The AI that what waits is for.
        fn kept_for(&self) -> Option<String> {
            self.mail().waiting.into_iter().find_map(|w| w.to)
        }
        pub fn kept(&self) -> bool {
            !self.mail().waiting.is_empty()
        }
        /// The AIs that were handed something that may not have arrived.
        fn sent(&self) -> Vec<String> {
            self.mail().sent
        }
    }

    struct Window {
        host: Arc<Waking>,
        woken: Arc<AtomicUsize>,
        _dir: tempfile::TempDir,
    }

    impl Window {
        fn open() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let board = Board::open(dir.path().to_owned()).unwrap();
            let desk = Arc::new(Desk::new(&board));
            let woken = Arc::new(AtomicUsize::new(0));
            let count = woken.clone();
            let wake = Wake::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
            });
            let host = Arc::new(Waking {
                host: BoardHost {
                    board: Arc::new(Mutex::new(board)),
                    company: Arc::default(),
                    allow: Vec::new(),
                },
                desk,
                gate: Arc::new(Gate::new(wake.clone())),
                wake,
                leaving: Arc::default(),
                meanwhile: Mutex::default(),
            });
            Self {
                host,
                woken,
                _dir: dir,
            }
        }
        fn call_with(&self, ai: &str, tool: &str, args: Value, stop: &Stop) -> Value {
            let agent = Agent {
                id: ai.into(),
                name: ai.into(),
                folder: None,
            };
            let reply = self.host.call(&agent, tool, args, stop).unwrap();
            serde_json::from_str(&reply.text[0]).unwrap()
        }
        fn call(&self, ai: &str, tool: &str, args: Value) -> Value {
            self.call_with(ai, tool, args, &Stop::default())
        }
        /// A watch that nothing is expected to end.
        fn quiet(&self, ai: &str) -> Value {
            self.call(ai, "board_watch", json!({"seconds": 1}))
        }
        /// Something the person does in the window, which then looks.
        fn person<T>(&self, change: impl FnOnce(&mut Board) -> T) -> T {
            let mut board = lock(&self.host.host.board);
            let done = change(&mut board);
            self.host.desk.notice(&board);
            done
        }
        fn ask(&self, text: &str) {
            self.host
                .desk
                .ask(&lock(&self.host.host.board), text, None, None);
        }
        /// The person's note, returning its id.
        fn draw(&self, x: f64) -> u64 {
            self.person(|board| {
                let id = board.alloc();
                let shape = Shape::Note {
                    text: "a".into(),
                    min_height: None,
                };
                let note = Item::new(id, shape, [x, 0., 100., 50.], "#ffe4a1", 16.);
                board
                    .change(|items| {
                        items.push(note);
                        Ok(())
                    })
                    .unwrap();
                id
            })
        }
        fn until_waiting(&self, count: usize) {
            let limit = Instant::now() + Duration::from_secs(10);
            while lock(&self.host.desk.0).waiting.len() != count {
                assert!(Instant::now() < limit, "nobody is waiting");
                thread::sleep(Duration::from_millis(2));
            }
        }
    }

    fn ids(list: &Value) -> Vec<u64> {
        let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
        list.iter().map(|i| i["id"].as_u64().unwrap()).collect()
    }

    fn note_op(x: f64) -> Value {
        json!({"ops": [{"op": "note", "x": x, "y": 0, "text": "from an AI"}]})
    }

    #[test]
    fn selecting_and_editing_do_not_wake_a_watch() {
        let w = Window::open();
        let first = w.draw(0.);
        thread::scope(|scope| {
            let watch = scope.spawn(|| w.call("a", "board_watch", json!({"seconds": 2})));
            w.until_waiting(1);
            w.person(|b| b.selection = vec![first]);
            w.draw(200.);
            w.person(|b| b.history(false).unwrap());
            w.call("a", "board_edit", note_op(400.));
            w.call("b", "board_edit", note_op(600.));
            w.call("b", "board_say", json!({"text": "Done."}));
            w.call("b", "board_history", json!({"direction": "undo"}));
            let pin = json!({"ops": [{"op": "comment", "id": first, "text": "Like this?"}]});
            w.call("b", "board_edit", pin);
            assert_eq!(watch.join().unwrap(), json!({"asked": false}));
        });
        let mut said = w.host.host.company.said();
        said.retain(|s| !s.is_change());
        assert_eq!(said[0].text, "Done.", "still shown");
    }

    /// The person can switch AIs off between a call's first look and the moment it
    /// begins to wait. That must not leave a wait or a question behind.
    #[test]
    fn switching_off_leaves_no_wait_that_was_just_beginning() {
        let w = Window::open();
        let (board, desk) = (&w.host.host.board, &w.host.desk);
        let company = &w.host.host.company;
        // As late as it gets: the call has been let in, and now it is off.
        company.switch(false);
        desk.dismiss();
        let long = Duration::from_secs(60);
        let paused = || company.is_off();
        let stop = Stop::default();
        let reply = desk.watch(board, &desk.begin("a", &stop), long, &paused);
        assert!(reply.text[0].contains("stopped"), "{reply:?}");

        let elsewhere = tempfile::tempdir().unwrap();
        let agent = Agent {
            id: "a".into(),
            name: "a".into(),
            folder: None,
        };
        let args = json!({"path": elsewhere.path().join("x.png")});
        let why = w
            .host
            .ask(&agent, "board_add_image", &args, &Stop::default());
        assert_eq!(why.unwrap_err(), AI_OFF);
        assert!(w.host.gate.question().is_none());
    }

    fn agent(id: &str) -> Agent {
        Agent {
            id: id.into(),
            name: id.into(),
            folder: None,
        }
    }

    #[test]
    fn a_message_written_while_an_ai_works_is_in_its_next_answers_until_it_takes_it() {
        let w = Window::open();
        let draw = json!({"ops": [{"op": "note", "x": 0, "y": 0, "text": "a"}]});
        let quiet = w.call("a", "board_edit", draw.clone());
        assert!(quiet.get("person_wrote").is_none());
        w.ask("make it blue");
        w.ask("");
        // An app may drop an answer, so that one is not the only one.
        for _ in 0..2 {
            let told = w.call("a", "board_edit", draw.clone());
            assert_eq!(told["person_wrote"], "make it blue\nLook at what I did");
            assert!(told["ids"].is_array(), "{told}");
        }
        let told = w.call("a", "board_say", json!({"text": "I will."}));
        assert!(told.get("person_wrote").is_some());
        assert!(w.host.desk.kept());
        let taken = w.call("a", "board_read", json!({"limit": 0}));
        assert_eq!(taken["message"], "make it blue");
        assert!(taken.get("person_wrote").is_none());
        let after = w.call("a", "board_edit", draw);
        assert!(after.get("person_wrote").is_none() && !w.host.desk.kept());
    }

    #[test]
    fn a_message_for_one_ai_is_not_given_to_another_while_its_app_is_open() {
        let w = Window::open();
        let company = &w.host.host.company;
        w.call("b", "board_read", json!({}));
        w.call("a", "board_read", json!({}));
        w.host.here(&agent("a"), true);
        w.host.here(&agent("b"), true);
        let to = company.addressee();
        assert_eq!(to.as_deref(), Some("a"), "the last to work");
        let ask = |text| {
            let board = lock(&w.host.host.board);
            w.host.desk.ask(&board, text, None, to.clone());
        };
        ask("for a");
        assert!(w.quiet("b").get("message").is_none());
        let draw = json!({"ops": [{"op": "note", "x": 0, "y": 0, "text": "a"}]});
        let told = w.call("b", "board_edit", draw);
        assert!(told.get("person_wrote").is_none());
        assert_eq!(w.quiet("a")["message"], "for a");
        w.call("a", "board_say", json!({"text": "Done."}));
        w.host.here(&agent("a"), false);
        assert_eq!(company.addressee().as_deref(), Some("b"));
    }

    #[test]
    fn what_was_said_to_an_ai_that_closed_goes_to_no_other_by_itself() {
        let w = Window::open();
        for ai in ["a", "b"] {
            w.call(ai, "board_read", json!({}));
            w.host.here(&agent(ai), true);
        }
        let ask = |text| {
            let board = lock(&w.host.host.board);
            w.host.desk.ask(&board, text, None, Some("a".into()));
        };
        ask("bluer");
        w.host.here(&agent("a"), false);
        assert_eq!(w.quiet("b"), json!({"asked": false}));
        let told = w.call("b", "board_edit", note_op(0.));
        assert!(told.get("person_wrote").is_none());
        // Written just as it was closed, it is no different.
        ask("warmer");
        w.host.closed("a");
        let mail = w.host.desk.mail();
        assert_eq!(mail.waiting.len(), 1);
        assert_eq!(mail.waiting[0].closed.as_deref(), Some("a"));
        assert_eq!(mail.waiting[0].count, 2);
        // It stays that way, also with another board or with nobody there.
        let other = tempfile::tempdir().unwrap();
        w.person(|b| *b = Board::open(other.path().to_owned()).unwrap());
        w.host.here(&agent("b"), false);
        w.host.closed("a");
        w.call("c", "board_read", json!({}));
        w.host.here(&agent("c"), true);
        assert_eq!(w.quiet("c"), json!({"asked": false}));
        // The person gives it to one that waits already.
        let heard = waited(&w, "c", &Stop::default(), || {
            w.host.desk.give(Some("a"), Some("c"));
        });
        assert_eq!(heard["message"], "bluer\nwarmer");
        assert!(!w.host.desk.kept());
    }

    #[test]
    fn what_a_closed_ai_was_handed_is_for_the_person_to_give_or_drop() {
        let w = Window::open();
        for ai in ["a", "b"] {
            w.call(ai, "board_read", json!({}));
            w.host.here(&agent(ai), true);
        }
        // For whoever came first, and that was this one.
        waited(&w, "a", &Stop::default(), || w.ask("bluer"));
        let board = lock(&w.host.host.board);
        let file = vec!["/pics/a.png".into()];
        w.host
            .desk
            .allow(&board, "You may.".into(), file, "a".into());
        drop(board);
        w.host.here(&agent("a"), false);
        let mail = w.host.desk.mail();
        assert_eq!((mail.waiting.len(), mail.sent.len()), (1, 0));
        let one = &mail.waiting[0];
        assert_eq!((one.count, one.free), (1, 1), "leave for a file is gone");
        assert_eq!(w.quiet("b"), json!({"asked": false}));
        w.host.desk.give(Some("a"), None);
        assert!(!w.host.desk.kept());

        // A wait that was about to bring it when the app went.
        let stop = Stop::default();
        thread::scope(|scope| {
            let long = json!({"seconds": 30});
            let gone = scope.spawn(|| w.call_with("b", "board_watch", long, &stop));
            w.until_waiting(1);
            let other = agent("c");
            drop(w.host.host.company.enter(&other, false));
            w.host.host.company.here(&other, true);
            let board = lock(&w.host.host.board);
            w.host.desk.ask(&board, "redder", None, Some("b".into()));
            stop.set();
            drop(board);
            w.host.here(&agent("b"), false);
            gone.join().unwrap();
        });
        let mail = w.host.desk.mail();
        assert_eq!(mail.waiting[0].closed.as_deref(), Some("b"));
        assert_eq!(w.quiet("c"), json!({"asked": false}));
    }

    /// A watch of this AI that waits until the person has done this.
    fn waited(w: &Window, ai: &str, stop: &Stop, person: impl FnOnce()) -> Value {
        thread::scope(|scope| {
            let long = json!({"seconds": 30});
            let watch = scope.spawn(|| w.call_with(ai, "board_watch", long, stop));
            w.until_waiting(1);
            person();
            watch.join().unwrap()
        })
    }

    /// From end to end: an app stops waiting for `board_watch` and tells nobody.
    #[cfg(unix)]
    #[test]
    fn a_message_reaches_an_ai_whose_app_silently_gave_up_on_the_wait() {
        use std::io::{BufRead, BufReader, Write, pipe};
        let w = Window::open();
        let socket = w._dir.path().join("ipc/live.sock");
        let mut server = refdesk_mcp::Server::new(w.host.clone());
        server.listen_socket(&socket).unwrap();
        let (input, mut to) = pipe().unwrap();
        let (from, output) = pipe().unwrap();
        let app = thread::spawn(move || {
            refdesk_mcp::forward(&socket, &|| None, None, BufReader::new(input), output)
        });
        let mut say = |id: u64, tool: &str, args: Value| {
            let params = json!({"name": tool, "arguments": args});
            let call =
                json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params});
            writeln!(to, "{call}").unwrap();
        };
        let mut from = BufReader::new(from).lines();
        let mut hear = |id: u64| -> Value {
            let reply: Value = serde_json::from_str(&from.next().unwrap().unwrap()).unwrap();
            assert_eq!(reply["id"], id);
            serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        };
        say(1, "board_watch", json!({"seconds": 30}));
        w.until_waiting(1);
        w.ask("make it blue");
        // The AI never sees this one.
        let dropped = hear(1);
        say(2, "board_edit", note_op(0.));
        let heard = hear(2);
        assert_eq!(heard["message"], "make it blue");
        assert_eq!(heard["message_ids"], dropped["message_ids"]);
        assert!(heard["ids"].is_array(), "{heard}");
        say(3, "board_edit", note_op(200.));
        assert!(hear(3).get("message").is_none(), "not endlessly");
        drop(say);
        drop(to);
        app.join().unwrap().unwrap();
    }

    #[test]
    fn a_message_is_said_to_have_arrived_only_once_the_ai_has_shown_it() {
        let w = Window::open();
        let desk = &w.host.desk;
        let woken = || w.woken.load(Ordering::SeqCst);
        w.ask("bluer");
        w.ask("and warmer");
        let waiting = Waiting {
            to: None,
            closed: None,
            count: 2,
            free: 2,
        };
        assert_eq!(desk.mail().waiting, [waiting]);
        // Read at once, it has arrived when the AI goes on.
        w.call("a", "board_read", json!({}));
        assert!(!desk.kept());
        assert_eq!((desk.sent(), desk.took()), (vec!["a".to_owned()], None));
        w.call("b", "board_read", json!({}));
        assert_eq!(desk.took(), None, "that was another");
        let before = woken();
        w.call("a", "board_view", json!({}));
        assert!(desk.sent().is_empty() && woken() > before);
        assert_eq!((desk.took().as_deref(), desk.took()), (Some("a"), None));

        // After a wait the next call says it again, and the one after that shows it.
        waited(&w, "a", &Stop::default(), || w.ask("greener"));
        assert_eq!((desk.sent(), desk.took()), (vec!["a".to_owned()], None));
        assert_eq!(w.call("a", "board_view", json!({}))["message"], "greener");
        assert_eq!((desk.sent(), desk.took()), (vec!["a".to_owned()], None));
        // Meanwhile another has one too.
        w.ask("redder");
        w.call("b", "board_read", json!({}));
        assert_eq!(desk.sent(), ["a", "b"]);
        w.call("a", "board_view", json!({}));
        assert_eq!(
            (desk.sent(), desk.took()),
            (vec!["b".into()], Some("a".into()))
        );
        w.host.desk.dismiss();
        assert_eq!((desk.sent(), desk.took()), (Vec::new(), None));
        w.call("b", "board_view", json!({}));
        assert_eq!(desk.took(), None);
    }

    #[test]
    fn a_comment_is_on_its_way_until_the_ai_goes_on_or_it_is_solved() {
        let w = Window::open();
        let desk = &w.host.desk;
        let comment = || {
            let by = By::PERSON;
            w.person(|b| b.add_comment(None, [0., 0.], "Deeper", by).unwrap())
        };
        let solve = |id| w.person(|b| b.set_done(id, true).unwrap());
        // Nobody needs to come for one that is solved.
        let first = comment();
        assert!(desk.kept());
        solve(first);
        assert!(!desk.kept());

        let second = comment();
        w.call("a", "board_read", json!({}));
        assert_eq!(desk.sent(), ["a"]);
        solve(second);
        assert!(desk.sent().is_empty());
        w.call("a", "board_read", json!({}));
        assert_eq!(desk.took(), None);

        comment();
        w.call("a", "board_read", json!({}));
        w.call("a", "board_view", json!({}));
        assert_eq!(desk.took().as_deref(), Some("a"));

        // Another board has no such comment, but a message is still on its way.
        comment();
        w.call("a", "board_read", json!({}));
        let open = || {
            let other = tempfile::tempdir().unwrap();
            w.person(|b| *b = Board::open(other.path().to_owned()).unwrap());
        };
        open();
        assert!(desk.sent().is_empty());
        w.ask("bluer");
        w.call("a", "board_read", json!({}));
        open();
        assert_eq!(desk.sent(), ["a"]);
        w.call("a", "board_view", json!({}));
        assert_eq!(desk.took().as_deref(), Some("a"));
    }

    #[test]
    fn no_message_is_dropped_for_a_newer_one() {
        let w = Window::open();
        for n in 0..MESSAGES {
            assert!(!w.host.desk.is_full());
            w.ask(&n.to_string());
        }
        assert!(w.host.desk.is_full());
        // One that comes back or was sent all the same is still kept.
        w.ask("last");
        let read = w.call("a", "board_read", json!({}));
        assert!(read["message"].as_str().unwrap().starts_with("0\n1\n"));
        assert_eq!(read["message_ids"].as_array().unwrap().len(), MESSAGES + 1);
        assert!(!w.host.desk.is_full());
    }

    /// An app that gave up on a wait leaves an AI that does nothing.
    #[test]
    fn an_ai_counts_as_working_for_long_only_once_it_came_for_its_message() {
        let w = Window::open();
        let company = &w.host.host.company;
        let long = || company.settles().unwrap() > STARTING;
        waited(&w, "a", &Stop::default(), || w.ask("bluer"));
        assert!(!long() && company.settles().unwrap() > WORKING);
        w.call("a", "board_view", json!({}));
        assert!(long());
        w.quiet("a");
        assert!(!long());
        w.ask("warmer");
        w.call("a", "board_read", json!({}));
        assert!(long());
    }

    #[test]
    fn what_was_allowed_late_is_for_the_ai_that_asked() {
        let w = Window::open();
        let desk = &w.host.desk;
        for ai in ["a", "b"] {
            w.call(ai, "board_read", json!({}));
            w.host.here(&agent(ai), true);
        }
        let allow = |file: &str| {
            let board = lock(&w.host.host.board);
            desk.allow(&board, "You may.".into(), vec![file.into()], "a".into());
        };
        allow("/pics/a.png");
        assert_eq!(w.quiet("b"), json!({"asked": false}));
        let told = w.call("a", "board_edit", note_op(0.));
        assert_eq!(told["person_wrote"], "You may.");
        let heard = w.quiet("a");
        assert_eq!(heard["message"], "You may.");
        assert_eq!(heard["message_ids"].as_array().unwrap().len(), 1);
        // It is awake at once if it waits.
        w.quiet("a");
        let heard = waited(&w, "a", &Stop::default(), || allow("/pics/a.png"));
        assert_eq!(heard["message"], "You may.");

        // Taken back, it is not said or repeated any more.
        desk.revoked(Path::new("/other"));
        assert_eq!(desk.sent(), ["a"]);
        allow("/pics/b.png");
        desk.revoked(Path::new("/pics"));
        assert!(!desk.kept() && desk.sent().is_empty());
        assert_eq!(w.quiet("a"), json!({"asked": false}));

        // It ends with the board, and with the app, unlike what the person wrote.
        allow("/pics/a.png");
        let other = tempfile::tempdir().unwrap();
        w.person(|b| *b = Board::open(other.path().to_owned()).unwrap());
        assert!(!desk.kept());
        allow("/pics/a.png");
        w.host.here(&agent("a"), false);
        assert!(!desk.kept());
    }

    #[test]
    fn a_new_wait_brings_what_the_last_one_may_have_lost() {
        let w = Window::open();
        w.call("a", "board_read", json!({}));
        let drawn = std::cell::Cell::new(0);
        let first = waited(&w, "a", &Stop::default(), || {
            drawn.set(w.draw(0.));
            w.ask("");
        });
        // One that fails brings nothing, so it does not count.
        let undo = json!({"direction": "undo"});
        let fails = w
            .host
            .call(&agent("a"), "board_history", undo, &Stop::default());
        fails.unwrap_err();
        w.ask("and warmer");
        let again = w.quiet("a");
        assert_eq!(again["message"], "and warmer");
        assert_eq!(again["message_ids"][0], first["message_ids"][0]);
        assert_eq!(again["message_ids"].as_array().unwrap().len(), 2);
        assert_eq!(ids(&again["person_changed"]["added"]), [drawn.get()]);
        assert_eq!(w.quiet("a"), json!({"asked": false}));
    }

    #[test]
    fn a_call_beside_the_wait_shows_nothing() {
        let w = Window::open();
        let beside = during(&w, "board_view", json!({"all": true}), || {
            let got = waited(&w, "slow", &Stop::default(), || w.ask("bluer"));
            assert_eq!(got["message"], "bluer");
        });
        assert!(!beside.unwrap().text[0].contains("bluer"));
        // Another AI hears nothing of it.
        let other = w.call("b", "board_edit", note_op(0.));
        assert!(other.get("message").is_none() && other.get("person_wrote").is_none());
        let next = w.call("slow", "board_edit", note_op(0.));
        assert_eq!(next["message"], "bluer");
        let next = w.call("slow", "board_read", json!({"limit": 0}));
        assert!(next.get("message").is_none());
    }

    #[test]
    fn an_answer_known_to_be_lost_is_kept_for_the_same_ai() {
        let w = Window::open();
        let company = &w.host.host.company;
        for ai in ["a", "b"] {
            w.call(ai, "board_read", json!({}));
            w.host.here(&agent(ai), true);
        }
        let drawn = w.draw(0.);
        w.ask("bluer");
        w.person(|b| b.add_comment(None, [0., 0.], "This?", By::PERSON).unwrap());
        let stop = Stop::default();
        let lost = w.call_with("a", "board_read", json!({"limit": 0}), &stop);
        assert_eq!(lost["message"], "bluer");
        assert!(!w.host.desk.kept());
        // Another call of its own was not.
        w.host.lost(&agent("a"), &Stop::default());
        assert!(!w.host.desk.kept());
        let woken = w.woken.load(Ordering::SeqCst);
        w.host.lost(&agent("a"), &stop);
        assert!(w.host.desk.kept() && w.woken.load(Ordering::SeqCst) > woken);
        assert_eq!(w.host.desk.kept_for().as_deref(), Some("a"));
        assert_eq!(
            w.host.desk.took(),
            None,
            "the window does not say it has it"
        );
        assert_eq!(w.quiet("b"), json!({"asked": false}));
        let heard = w.quiet("a");
        for part in ["message", "message_ids", "new_comments", "person_changed"] {
            assert_eq!(heard[part], lost[part], "{part}");
        }
        assert_eq!(ids(&heard["person_changed"]["added"]), [drawn]);

        // The repeat can be lost as well.
        let first = waited(&w, "a", &Stop::default(), || w.ask("greener"));
        let stop = Stop::default();
        let edit = w.call_with("a", "board_edit", note_op(0.), &stop);
        assert_eq!(edit["message"], "greener");
        w.host.lost(&agent("a"), &stop);
        assert!(!w.host.desk.kept(), "it may have come with the first");
        assert_eq!(w.quiet("a")["message_ids"], first["message_ids"]);
        assert_eq!(w.quiet("a"), json!({"asked": false}));

        // Its app went first.
        w.ask("redder");
        let stop = Stop::default();
        w.call_with("a", "board_read", json!({"limit": 0}), &stop);
        w.host.here(&agent("a"), false);
        w.host.lost(&agent("a"), &stop);
        assert_eq!(company.addressee().as_deref(), Some("b"));
        assert_eq!(w.quiet("b"), json!({"asked": false}));
        w.host.desk.give(Some("a"), Some("b"));
        assert_eq!(w.quiet("b")["message"], "redder");
        assert_eq!(w.quiet("c"), json!({"asked": false}));
    }

    #[test]
    fn what_a_closed_app_never_came_back_after_is_for_another() {
        let w = Window::open();
        let open = |ai: &str| {
            let read = w.call(ai, "board_read", json!({}));
            w.host.here(&agent(ai), true);
            read
        };
        open("a");
        let first = waited(&w, "a", &Stop::default(), || w.ask("bluer"));
        assert!(!w.host.desk.kept());
        let woken = w.woken.load(Ordering::SeqCst);
        w.host.here(&agent("a"), false);
        assert!(w.host.desk.kept() && w.woken.load(Ordering::SeqCst) > woken);
        assert_eq!(w.host.desk.kept_for(), None);
        let second = open("b");
        assert_eq!(second["message_ids"], first["message_ids"]);

        // One that came back has it: nobody else is to do it too.
        w.call("b", "board_edit", note_op(0.));
        w.host.here(&agent("b"), false);
        assert!(!w.host.desk.kept());
        open("c");
        waited(&w, "c", &Stop::default(), || w.ask("greener"));
        assert_eq!(w.call("c", "board_edit", note_op(0.))["message"], "greener");
        w.host.here(&agent("c"), false);
        assert!(!w.host.desk.kept());
        assert_eq!(w.quiet("d"), json!({"asked": false}));
    }

    #[test]
    fn a_comment_written_while_ais_work_is_told_to_one_of_them() {
        let w = Window::open();
        for ai in ["a", "b"] {
            w.call(ai, "board_read", json!({}));
            w.host.here(&agent(ai), true);
        }
        let comment = |text: &str| {
            let by = By::PERSON;
            w.person(|b| b.add_comment(None, [0., 0.], text, by).unwrap())
        };
        let (pin, solved) = (comment("Warmer"), comment("Never mind"));
        w.person(|b| b.set_done(solved, true).unwrap());
        for _ in 0..2 {
            let told = w.call("a", "board_edit", note_op(0.));
            assert_eq!(told["person_wrote"], format!("Comment {pin}: Warmer"));
        }
        assert_eq!(w.host.desk.kept_for().as_deref(), Some("a"));
        let other = w.call("b", "board_edit", note_op(0.));
        assert!(other.get("person_wrote").is_none());
        assert_eq!(w.quiet("b"), json!({"asked": false}));
        let taken = w.call("a", "board_read", json!({"limit": 0}));
        assert_eq!(taken["new_comments"][0]["comment"], pin);
        assert_eq!(taken["new_comments"].as_array().unwrap().len(), 1);
        assert!(taken.get("person_wrote").is_none() && !w.host.desk.kept());

        // Solved meanwhile, it is not said again.
        let pin = std::cell::Cell::new(0);
        waited(&w, "a", &Stop::default(), || pin.set(comment("Colder")));
        w.person(|b| b.set_done(pin.get(), true).unwrap());
        let next = w.call("a", "board_edit", note_op(0.));
        assert!(next.get("new_comments").is_none());
        assert_eq!(w.quiet("a"), json!({"asked": false}));
    }

    #[test]
    fn keeping_the_ais_out_forgets_what_was_handed_out_too() {
        let w = Window::open();
        let stop = Stop::default();
        waited(&w, "a", &stop, || w.ask("bluer"));
        w.host.desk.dismiss();
        w.host.lost(&agent("a"), &stop);
        w.host.desk.release("a", None);
        assert!(!w.host.desk.kept());
        assert!(
            w.call("a", "board_edit", note_op(0.))
                .get("message")
                .is_none()
        );
        assert_eq!(w.quiet("a"), json!({"asked": false}));
    }

    #[test]
    fn another_board_keeps_the_message_and_not_the_comments() {
        let w = Window::open();
        // Messages of an earlier wait and of this one.
        let stop = Stop::default();
        let first = waited(&w, "a", &stop, || {
            let board = &mut lock(&w.host.host.board);
            w.host.desk.ask(board, "bluer", None, None);
            board
                .add_comment(None, [0., 0.], "Here", By::PERSON)
                .unwrap();
            w.host.desk.notice(board);
        });
        assert!(first["new_comments"].is_array(), "{first}");
        let other = tempfile::tempdir().unwrap();
        w.person(|b| *b = Board::open(other.path().to_owned()).unwrap());
        let again = w.quiet("a");
        assert_eq!(again["message_ids"], first["message_ids"]);
        assert_eq!(again["another_board_opened"], true);
        assert!(again.get("new_comments").is_none());
        assert_eq!(w.quiet("a"), json!({"asked": false}));
    }

    #[test]
    fn a_message_says_where_here_is() {
        let w = Window::open();
        w.person(|b| {
            w.host.desk.ask(b, "a note here", Some([10.4, -7.6]), None);
            w.host.desk.ask(b, "and a frame", None, None);
        });
        let heard = w.call("a", "board_read", json!({"limit": 0}));
        assert_eq!(heard["message"], "a note here\nand a frame");
        assert_eq!(heard["here"], json!([10.0, -8.0]));
        w.ask("thanks");
        let heard = w.call("a", "board_read", json!({"limit": 0}));
        assert!(heard.get("here").is_none());
    }

    #[test]
    fn an_error_says_what_to_do_next() {
        let w = Window::open();
        let agent = Agent {
            id: "a".into(),
            name: "a".into(),
            folder: None,
        };
        let edit = |args: Value| {
            let stop = Stop::default();
            w.host.call(&agent, "board_edit", args, &stop).unwrap_err()
        };
        let why = edit(json!({"ops": [{"op": "delete", "id": 99}]}));
        assert!(why.contains("99") && why.contains("board_read"), "{why}");
        let revision = lock(&w.host.host.board).doc.revision;
        let why = edit(json!({"ops": [{"op": "delete", "id": 99}], "revision": revision + 7}));
        assert!(why.contains(&format!("revision {revision} now")), "{why}");
    }

    #[test]
    fn a_message_ends_the_wait_with_what_the_person_did() {
        let w = Window::open();
        let (kept, moved, gone) = (w.draw(0.), w.draw(200.), w.draw(400.));
        w.call("a", "board_read", json!({}));
        thread::scope(|scope| {
            let watch = scope.spawn(|| w.call("a", "board_watch", json!({"seconds": 30})));
            w.until_waiting(1);
            let added = w.draw(600.);
            w.person(|b| {
                b.change(|items| {
                    items[1].move_by(10., 20.4);
                    items.remove(2);
                    Ok(())
                })
                .unwrap();
                b.selection = vec![kept, added];
            });
            let started = Instant::now();
            w.ask("  make it bluer ");
            let got = watch.join().unwrap();
            assert!(started.elapsed() < Duration::from_secs(5));
            assert_eq!(got["asked"], true);
            assert_eq!(got["message"], "make it bluer");
            assert_eq!(got["selection"], json!([kept, added]));
            let changed = &got["person_changed"];
            assert_eq!(ids(&changed["added"]), [added]);
            assert_eq!(ids(&changed["changed"]), [moved]);
            assert_eq!(ids(&changed["deleted"]), [gone]);
            assert_eq!(
                changed["changed"][0],
                json!({"id": moved, "kind": "note", "bounds": [210, 20, 100, 50]})
            );
            assert!(got.to_string().len() < 600, "{got}");
        });
        assert!(w.woken.load(Ordering::SeqCst) > 0);
    }

    #[test]
    fn a_message_sent_earlier_is_delivered_once() {
        let w = Window::open();
        w.ask("");
        assert!(w.host.desk.kept());
        let got = w.quiet("a");
        assert_eq!((&got["asked"], &got["message"]), (&json!(true), &json!("")));
        assert!(!w.host.desk.kept());
        assert_eq!(w.quiet("a"), json!({"asked": false}));
        assert_eq!(w.quiet("b"), json!({"asked": false}));

        w.ask("one");
        w.ask("two");
        let read = w.call("b", "board_read", json!({"limit": 0}));
        assert_eq!(read["message"], "one\ntwo");
        assert!(
            w.call("b", "board_read", json!({}))
                .get("message")
                .is_none()
        );
        assert_eq!(w.quiet("a"), json!({"asked": false}));
    }

    #[test]
    fn one_message_wakes_only_the_latest_waiter_and_survives_it_leaving() {
        let w = Window::open();
        thread::scope(|scope| {
            let first = scope.spawn(|| w.call("a", "board_watch", json!({"seconds": 2})));
            w.until_waiting(1);
            let second = scope.spawn(|| w.call("b", "board_watch", json!({"seconds": 30})));
            w.until_waiting(2);
            w.ask("you");
            assert_eq!(second.join().unwrap()["message"], "you");
            assert_eq!(first.join().unwrap(), json!({"asked": false}));
        });
        // Stopped with a message already given to it.
        let stop = Stop::default();
        thread::scope(|scope| {
            let gone =
                scope.spawn(|| w.call_with("c", "board_watch", json!({"seconds": 30}), &stop));
            w.until_waiting(1);
            let board = lock(&w.host.host.board);
            w.host.desk.ask(&board, "again", None, None);
            stop.set();
            drop(board);
            assert_eq!(gone.join().unwrap()["stopped"], true);
        });
        assert_eq!(w.quiet("a")["message"], "again");
    }

    #[test]
    fn a_list_counts_a_line_s_points_and_an_id_gets_them() {
        let w = Window::open();
        let points: Vec<[f64; 2]> = (0..500).map(|n| [f64::from(n), 1.5]).collect();
        let line =
            json!({"ops": [{"op": "stroke", "points": points, "color": "#ffffff", "size": 4}]});
        w.call("a", "board_edit", line);
        let list = w.call("a", "board_read", json!({}));
        let item = &list["items"][0];
        assert_eq!(item["point_count"], 500);
        assert!(item.get("points").is_none());
        assert!(item.to_string().len() < 300, "{item}");
        let one = w.call("a", "board_read", json!({"ids": [item["id"]]}));
        assert_eq!(one["items"][0]["points"].as_array().unwrap().len(), 500);
    }

    #[test]
    fn stop_ends_a_long_wait_at_once() {
        let w = Window::open();
        let stop = Stop::default();
        thread::scope(|scope| {
            let watch =
                scope.spawn(|| w.call_with("a", "board_watch", json!({"seconds": 300}), &stop));
            w.until_waiting(1);
            let started = Instant::now();
            stop.set();
            assert_eq!(watch.join().unwrap()["stopped"], true);
            assert!(started.elapsed() < Duration::from_secs(5));
        });
    }

    #[test]
    fn changes_between_calls_are_reported_and_an_ais_own_are_not() {
        let w = Window::open();
        w.call("a", "board_read", json!({}));
        let drawn = w.draw(0.);
        // An AI edit of the person's item, and one of its own.
        let tint = json!({"ops": [{"op": "update", "id": drawn, "color": "#ff0000"}]});
        w.call("a", "board_edit", tint);
        w.call("a", "board_edit", note_op(200.));
        w.call("b", "board_edit", note_op(400.));
        w.ask("look");
        let got = w.quiet("a");
        assert_eq!(ids(&got["person_changed"]["added"]), [drawn]);
        assert_eq!(got["person_changed"].as_object().unwrap().len(), 1);

        // Nothing new for the one that has looked; another AI has not yet.
        w.ask("and now?");
        assert!(w.quiet("a").get("person_changed").is_none());
        w.call("b", "board_edit", note_op(600.));
        w.call("a", "board_history", json!({"direction": "undo"}));
        w.ask("b?");
        let got = w.quiet("b");
        assert_eq!(ids(&got["person_changed"]["added"]), [drawn]);
        assert_eq!(got["person_changed"].as_object().unwrap().len(), 1);
        // The next read of an AI that looked before carries the changes too.
        let second = w.draw(800.);
        let read = w.call("a", "board_read", json!({"limit": 0}));
        assert_eq!(ids(&read["person_changed"]["added"]), [second]);
    }

    #[test]
    fn a_long_list_of_changes_is_capped() {
        let w = Window::open();
        for n in 0..CHANGES + 5 {
            w.draw(n as f64);
        }
        w.ask("");
        let got = w.quiet("a");
        assert_eq!(ids(&got["person_changed"]["added"]).len(), CHANGES);
        assert_eq!(got["person_changed"]["more"], 5);
    }

    #[test]
    fn a_comment_by_the_person_wakes_a_watch() {
        let w = Window::open();
        let by_ai = w.person(|b| {
            b.add_comment(None, [0., 0.], "Mine.", By::agent("AI"))
                .unwrap()
        });
        assert_eq!(w.quiet("a"), json!({"asked": false}));
        thread::scope(|scope| {
            let watch = scope.spawn(|| w.call("a", "board_watch", json!({"seconds": 30})));
            w.until_waiting(1);
            w.person(|b| b.reply(by_ai, "No, warmer", By::PERSON).unwrap());
            let got = watch.join().unwrap();
            let said = &got["new_comments"][0];
            assert_eq!(
                *said,
                json!({"id": said["id"], "comment": by_ai, "on_item": null, "text": "No, warmer"})
            );
            assert!(said["id"].is_u64());
            assert!(got.get("message").is_none());
        });
        // Once more in case that was lost, and not again.
        let again = w.quiet("a");
        assert_eq!(again["new_comments"][0]["text"], "No, warmer");
        assert_eq!(w.quiet("a"), json!({"asked": false}));
        // Solved before any AI came for it: nothing is asked any more.
        w.person(|b| {
            let id = b
                .add_comment(None, [9., 9.], "Never mind", By::PERSON)
                .unwrap();
            b.set_done(id, true).unwrap();
        });
        assert_eq!(w.quiet("a"), json!({"asked": false}));
    }

    #[test]
    fn another_board_is_said_so_and_leaves_the_old_changes_behind() {
        let w = Window::open();
        w.draw(0.);
        let other = tempfile::tempdir().unwrap();
        w.person(|b| *b = Board::open(other.path().to_owned()).unwrap());
        let drawn = w.draw(100.);
        w.ask("");
        let got = w.quiet("a");
        assert_eq!(got["another_board_opened"], true);
        assert_eq!(ids(&got["person_changed"]["added"]), [drawn]);
        assert_eq!(got["person_changed"].as_object().unwrap().len(), 1);
    }

    #[test]
    fn without_a_window_there_is_nothing_to_wait_for() {
        let dir = tempfile::tempdir().unwrap();
        let host = BoardHost {
            board: Arc::new(Mutex::new(Board::open(dir.path().to_owned()).unwrap())),
            company: Arc::default(),
            allow: Vec::new(),
        };
        let agent = Agent {
            id: "test".into(),
            name: "Test".into(),
            folder: None,
        };
        let started = Instant::now();
        let args = json!({"seconds": 300});
        let reply = host.call(&agent, "board_watch", args, &Stop::default());
        assert!(reply.unwrap().text[0].contains(r#""asked":false"#));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn items_asked_by_id_are_found_past_the_first_page() {
        let w = Window::open();
        let ids_drawn: Vec<u64> = (0..3).map(|n| w.draw(f64::from(n))).collect();
        let args = json!({"ids": [ids_drawn[2]], "limit": 1});
        let got = w.call("a", "board_read", args);
        assert_eq!(ids(&got["items"]), [ids_drawn[2]]);
    }

    /// A small picture outside the board, and the number stored inside it.
    fn picture(w: &Window) -> std::path::PathBuf {
        let path = w._dir.path().join("in.png");
        image::RgbaImage::new(8, 6).save(&path).unwrap();
        path
    }
    fn stored(w: &Window) -> usize {
        std::fs::read_dir(w._dir.path().join("images"))
            .unwrap()
            .count()
    }

    /// Make a call and, while it works without the board, run `meanwhile`.
    fn during(
        w: &Window,
        tool: &str,
        args: Value,
        meanwhile: impl FnOnce(),
    ) -> Result<Reply, String> {
        let (arrived, there) = mpsc::channel();
        let (go, wait) = mpsc::channel::<()>();
        *lock(&w.host.meanwhile) = Some(Box::new(move || {
            arrived.send(()).unwrap();
            // Ends by itself, so that a board held here fails the test.
            let _ = wait.recv_timeout(Duration::from_secs(20));
        }));
        let agent = Agent {
            id: "slow".into(),
            name: "Slow".into(),
            folder: None,
        };
        thread::scope(|scope| {
            let call = scope.spawn(|| w.host.call(&agent, tool, args, &Stop::default()));
            there.recv_timeout(Duration::from_secs(20)).unwrap();
            meanwhile();
            assert!(!call.is_finished(), "the call was still held");
            go.send(()).unwrap();
            call.join().unwrap()
        })
    }

    #[test]
    fn a_picture_is_drawn_without_holding_the_board() {
        let w = Window::open();
        w.draw(0.);
        let revision = lock(&w.host.host.board).doc.revision;
        let reply = during(&w, "board_view", json!({"all": true}), || {
            assert_eq!(w.call("b", "board_read", json!({}))["total"], 1);
            w.draw(200.);
            w.call("b", "board_edit", note_op(400.));
        })
        .unwrap();
        assert_eq!(reply.pictures.len(), 1);
        let said: Value = serde_json::from_str(&reply.text[0]).unwrap();
        assert_eq!(said["revision"], revision, "the board that was drawn");
    }

    #[test]
    fn files_are_read_without_holding_the_board() {
        let w = Window::open();
        let path = picture(&w);
        let reply = during(&w, "board_add_image", json!({"path": path}), || {
            assert_eq!(w.call("b", "board_read", json!({}))["total"], 0);
            w.draw(0.);
        })
        .unwrap();
        let said: Value = serde_json::from_str(&reply.text[0]).unwrap();
        assert!(said.get("saved").is_none());
        assert_eq!(w.call("b", "board_read", json!({}))["total"], 2);
        assert_eq!(stored(&w), 1);
        // The person's note is theirs, the picture is not.
        w.ask("");
        let got = w.quiet("c");
        assert_eq!(ids(&got["person_changed"]["added"]).len(), 1);

        // A batch with a file is still one step.
        let ops = json!({"ops": [
            {"op": "image", "path": path, "x": 5, "y": 6, "width": 40},
            {"op": "note", "x": 0, "y": 0, "text": "beside it"},
        ]});
        during(&w, "board_edit", ops, || {
            assert_eq!(w.call("b", "board_read", json!({}))["total"], 2);
        })
        .unwrap();
        w.person(|b| {
            assert_eq!(b.doc.items.len(), 4);
            assert_eq!(b.doc.items[2].bounds, [5., 6., 40., 30.]);
            assert!(b.can_undo_ai());
            b.undo_ai().unwrap();
            assert_eq!(b.doc.items.len(), 2);
        });
    }

    #[test]
    fn what_changed_while_files_were_read_is_respected() {
        let w = Window::open();
        let path = picture(&w);
        let revision = lock(&w.host.host.board).doc.revision;
        let add = json!({"path": path, "revision": revision});
        let refused = during(&w, "board_add_image", add, || {
            w.draw(0.);
        });
        assert!(refused.unwrap_err().contains("Board changed"));
        let ops = json!({"ops": [{"op": "image", "path": path, "x": 0, "y": 0}],
            "revision": revision + 1});
        let refused = during(&w, "board_edit", ops, || {
            w.draw(100.);
        });
        assert!(refused.unwrap_err().contains("Board changed"));
        assert_eq!(stored(&w), 0, "nothing is left behind");

        let refused = during(&w, "board_add_image", json!({"path": path}), || {
            w.host.leaving.store(true, Ordering::SeqCst);
        });
        assert_eq!(refused.unwrap_err(), LEAVING);
        w.host.leaving.store(false, Ordering::SeqCst);
        assert_eq!(stored(&w), 0);

        let other = tempfile::tempdir().unwrap();
        let refused = during(&w, "board_add_image", json!({"path": path}), || {
            w.person(|b| *b = Board::open(other.path().to_owned()).unwrap());
        });
        assert!(refused.unwrap_err().contains("Another board was opened"));
        assert_eq!(lock(&w.host.host.board).doc.items.len(), 0);
        assert_eq!(stored(&w), 0);
    }

    #[test]
    fn each_ai_undoes_only_its_own_and_hears_what_was_left() {
        let w = Window::open();
        let mine = w.draw(0.);
        let add = |ai: &str, x: f64| w.call(ai, "board_edit", note_op(x))["ids"][0].clone();
        let (a, b) = (add("a", 200.), add("b", 400.));
        let undo = json!({"direction": "undo"});
        let listed = || {
            let got = w.call("c", "board_read", json!({}));
            ids(&got["items"])
        };
        let a = a.as_u64().unwrap();
        let b = b.as_u64().unwrap();
        // Not the latest change, but a's own.
        let said = w.call("a", "board_history", undo.clone());
        assert!(said.get("left").is_none());
        assert_eq!(listed(), [mine, b]);
        w.call("a", "board_history", json!({"direction": "redo"}));
        assert_eq!(listed(), [mine, a, b]);
        let fails = |ai: &str| {
            let agent = Agent {
                id: ai.into(),
                name: ai.into(),
                folder: None,
            };
            let done = w
                .host
                .call(&agent, "board_history", undo.clone(), &Stop::default());
            done.unwrap_err()
        };
        assert!(fails("c").contains("no change of your own"));

        // The person moves what b added, so b's undo must leave it.
        w.person(|board| {
            let n = board.index(b).unwrap();
            board
                .change(|items| {
                    items[n].move_by(0., 9.);
                    Ok(())
                })
                .unwrap();
        });
        assert!(fails("b").contains(&format!("item {b} (changed since)")));
        assert!(fails("b").contains("no change of your own"));

        // One of two is left, and the reply says which.
        let two = json!({"ops": [
            {"op": "note", "x": 0, "y": 300, "text": "one"},
            {"op": "note", "x": 200, "y": 300, "text": "two"},
        ]});
        let made = w.call("b", "board_edit", two)["ids"].clone();
        let tint = json!({"ops": [{"op": "update", "id": made[1], "color": "#ff0000"}]});
        w.call("a", "board_edit", tint);
        let said = w.call("b", "board_history", undo.clone());
        assert_eq!(
            said["left"],
            json!([{"id": made[1], "why": "changed since"}])
        );
        assert_eq!(listed(), [mine, a, b, made[1].as_u64().unwrap()]);
    }

    #[test]
    fn the_persons_undo_ai_counts_as_theirs() {
        let w = Window::open();
        w.call("a", "board_read", json!({}));
        let made = w.call("a", "board_edit", note_op(0.))["ids"][0]
            .as_u64()
            .unwrap();
        w.person(|b| {
            assert!(!b.can_undo(), "the AI's change is not the person's");
            b.undo_ai().unwrap();
        });
        w.ask("");
        let got = w.quiet("a");
        assert_eq!(ids(&got["person_changed"]["deleted"]), [made]);
    }

    #[test]
    fn a_batch_that_fails_leaves_no_files() {
        let w = Window::open();
        let path = picture(&w);
        let text = w._dir.path().join("not.png");
        std::fs::write(&text, "no picture").unwrap();
        let image = |path: &Path| json!({"op": "image", "path": path, "x": 0, "y": 0});
        let fails = |ops: Value| {
            let agent = Agent {
                id: "a".into(),
                name: "a".into(),
                folder: None,
            };
            let args = json!({"ops": ops});
            let done = w.host.call(&agent, "board_edit", args, &Stop::default());
            assert_eq!(stored(&w), 0);
            done.unwrap_err()
        };
        // While reading, and while applying.
        let why = fails(json!([image(&path), image(&text)]));
        assert!(why.starts_with("Operation 2 (image): "), "{why}");
        let why = fails(json!([image(&path), {"op": "delete", "id": 99}]));
        assert!(why.starts_with("Operation 2 (delete): "), "{why}");
        assert_eq!(lock(&w.host.host.board).doc.items.len(), 0);
    }

    /// A model names the files it is made of, so they pass the gate too.
    #[cfg(unix)]
    #[test]
    fn what_a_model_takes_along_has_to_be_allowed_as_well() {
        let w = Window::open();
        w.host.gate.set_asks(true);
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::write(elsewhere.path().join("secret"), [0; 12]).unwrap();
        let at = |name: &str| w._dir.path().join(name);
        std::os::unix::fs::symlink(elsewhere.path().join("secret"), at("out.bin")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path().join("none"), at("dead.bin")).unwrap();
        std::fs::write(at("in.bin"), [0; 12]).unwrap();
        let add = |uri: &str| {
            let model = json!({"asset": {"version": "2.0"},
                "buffers": [{"byteLength": 12, "uri": uri}]});
            std::fs::write(at("model.gltf"), model.to_string()).unwrap();
            let agent = Agent {
                id: "a".into(),
                name: "a".into(),
                folder: None,
            };
            let args = json!({"path": at("model.gltf")});
            w.host
                .call(&agent, "board_add_image", args, &Stop::default())
        };
        assert!(add("in.bin").is_ok());
        let [there, not] = ["out", "dead"].map(|name| {
            let why = add(&format!("{name}.bin")).unwrap_err();
            why.replace(name, "NAME")
        });
        assert!(there.contains("has not allowed"), "{there}");
        assert_eq!(there, not);
    }

    #[test]
    fn nobody_is_asked_for_what_cannot_work() {
        let w = Window::open();
        w.host.gate.set_asks(true);
        let elsewhere = tempfile::tempdir().unwrap();
        let agent = Agent {
            id: "a".into(),
            name: "a".into(),
            folder: None,
        };
        // Would be asked about, and then say "Stopped".
        let gone = Stop::default();
        gone.set();
        let op = json!({"op": "image", "path": elsewhere.path().join("x.png"), "x": 0, "y": 0});
        let ask = |args: Value| w.host.ask(&agent, "board_edit", &args, &gone).unwrap_err();
        assert_eq!(ask(json!({"ops": [op]})), "Stopped");
        assert!(ask(json!({"ops": [op], "revision": 99})).contains("Board changed"));
        assert!(ask(json!({"ops": [op, {"op": "fly"}]})).contains("expected ops"));
        w.host.leaving.store(true, Ordering::SeqCst);
        assert_eq!(ask(json!({"ops": [op]})), LEAVING);
    }

    /// A call holds the board, which the window needs for every frame.
    #[test]
    fn a_long_list_of_ids_does_not_hold_the_board_up() {
        let w = Window::open();
        let last = w.person(|board| {
            let shape = Shape::Note {
                text: "a".into(),
                min_height: None,
            };
            let note = |id| Item::new(id, shape.clone(), [0., 0., 100., 50.], "#ffe4a1", 16.);
            let notes = (1..=10_000).map(note).collect();
            board.apply_edit(refdesk_core::Edit::Add(notes)).unwrap()[9_999]
        });
        let ids = vec![last; 200_000];
        let since = Instant::now();
        let ops = json!([{"op": "group", "ids": ids}]);
        w.call("Pi", "board_edit", json!({"ops": ops}));
        let read = w.call("Pi", "board_read", json!({"ids": ids}));
        assert_eq!(read["items"].as_array().unwrap().len(), 1);
        w.call("Pi", "board_view", json!({"ids": ids, "width": 128}));
        assert!(
            since.elapsed() < Duration::from_secs(5),
            "{:?}",
            since.elapsed()
        );
        let board = lock(&w.host.host.board);
        assert!(board.get(last).unwrap().group.is_some());
    }

    /// The error of a call, which has changed nothing.
    fn refused(w: &Window, tool: &str, args: Value) -> String {
        let agent = Agent {
            id: "Pi".into(),
            name: "Pi".into(),
            folder: None,
        };
        let (view, items, revision) = {
            let board = lock(&w.host.host.board);
            let view = board.doc.view;
            (
                (view.center, view.zoom),
                board.doc.items.len(),
                board.doc.revision,
            )
        };
        let reply = w.host.call(&agent, tool, args, &Stop::default());
        let board = lock(&w.host.host.board);
        assert_eq!(board.doc.items.len(), items);
        assert_eq!(board.doc.revision, revision);
        assert_eq!((board.doc.view.center, board.doc.view.zoom), view);
        match reply {
            Ok(_) => panic!("it was done"),
            Err(why) => why,
        }
    }

    #[test]
    fn what_an_ai_says_with_an_edit_is_as_short_as_any_message() {
        let w = Window::open();
        let ops = json!([{"op": "note", "x": 0, "y": 0, "text": "a"}]);
        let long = "x ".repeat(5000);
        let error = refused(&w, "board_edit", json!({"ops": ops, "say": long}));
        assert!(error.contains("1000"), "{error}");
        assert!(w.host.host.company.said().is_empty());
        w.call("Pi", "board_edit", json!({"ops": ops, "say": "Done"}));
        let said = w.host.host.company.said();
        let said: Vec<&str> = said.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(said, ["Done", "added 1 item"]);
    }

    #[test]
    fn a_region_that_is_no_place_on_a_board_is_refused() {
        let w = Window::open();
        for region in [json!([1.7e308, 0, 1.7e308, 1]), json!([0, 0, -5, 5])] {
            for tool in ["board_focus", "board_view"] {
                let error = refused(&w, tool, json!({"region": region}));
                assert!(error.contains("bounds"), "{error}");
            }
        }
    }
}
