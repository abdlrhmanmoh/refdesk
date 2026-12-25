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
//! In the window there is also a person. They talk with an AI in its own app, and
//! an AI hears here only of what they do on the board: see [`Desk`].

use crate::company::{self, Company, News};
use crate::gate::{Allowed, Gate, LEAVING};
use crate::pdf::{self, Pages};
use crate::settings::AI_OFF;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use refdesk_core::{BG, Extra, Item, Rect, Shape, View, bounds, check_rect, document::Comment};
use refdesk_engine::{
    archive::Storage,
    assets,
    board::{Board, By, Op, Unknown},
};
use refdesk_mcp::{Agent, Host, Reply, Stop};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

pub struct BoardHost {
    pub board: Arc<Mutex<Board>>,
    /// Who calls, and what they did.
    pub company: Arc<Company>,
    /// Without a window: the folders the AI may read besides the board's.
    pub allow: Vec<PathBuf>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Host for BoardHost {
    fn call(&self, agent: &Agent, tool: &str, args: Value, _: &Stop) -> Result<Reply, String> {
        let allowed = |storage: &Storage| Allowed::headless(storage, &self.allow);
        let done = self
            .read_files(tool, &args, allowed, || ())
            .and_then(|files| {
                let mut board = lock(&self.board);
                run(&mut board, agent, tool, &args, files)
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
    fn call(&self, agent: &Agent, tool: &str, args: Value, _: &Stop) -> Result<Reply, String> {
        let company = &self.host.company;
        if company.is_off() {
            return Err(AI_OFF.into());
        }
        // The window shows who is there, so it hears when that changes.
        let visit = company.enter(agent);
        if visit.news {
            self.wake.now();
        }
        let reply = self.work(agent, tool, args);
        // This one brings the whole of it.
        let reply = match tool {
            "board_read" => reply,
            _ => reply.map(|r| self.desk.hint(&agent.id, r)),
        };
        if visit.leave() {
            self.wake.now();
        }
        reply
    }

    fn here(&self, agent: &Agent, there: bool) {
        let news = self.host.company.here(agent, there);
        self.closed(&agent.id);
        if news {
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
            let visit = self.host.company.enter(agent);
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
    /// If the app of this AI was closed, nothing waits for it any more. To be asked
    /// again after it was given something, as it may have been closed just before.
    pub fn closed(&self, id: &str) {
        if self.host.company.has_left(id) {
            lock(&self.host.board).ai_closed(id);
            self.desk.closed(id);
        }
    }

    fn work(&self, agent: &Agent, tool: &str, args: Value) -> Result<Reply, String> {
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
        let before = self.host.shown();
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
            let reply = run(&mut board, agent, tool, &args, files);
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
                Ok(reply) if tool == "board_read" => Ok(self.desk.read(&board, &agent.id, reply)),
                reply => reply.map_err(say),
            }
        };
        if self.host.shown() != before {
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
    fn apply(self, board: &mut Board, agent: &Agent, args: &Value) -> Result<Reply> {
        let done = if same_storage(&board.storage, &self.storage) {
            check_revision(board, args).and_then(|()| match self.ops {
                Some(ops) => edit(board, agent, args, ops),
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
            let what = match board.doc.comments.len() > comments.len() {
                true => "left a comment",
                false => "answered a comment",
            };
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

    /// Revision (items and background), selection and camera.
    fn shown(&self) -> (u64, Vec<u64>, [f64; 3]) {
        let board = lock(&self.board);
        let view = board.doc.view;
        let camera = [view.center[0], view.center[1], view.zoom];
        (board.doc.revision, board.selection.clone(), camera)
    }
}

/// The most changed items one answer lists.
const CHANGES: usize = 20;
/// The most names of unknown fields told for one item.
const NEWER: usize = 20;
/// AIs whose last look is remembered.
const AGENTS: usize = 32;

/// Something of the person that an AI should hear of while it works.
struct Message {
    /// The AI it is for.
    to: String,
    said: Said,
}

enum Said {
    /// A new comment or reply: comment id and place in its thread.
    Comment(u64, usize),
    /// They allowed these files after the AI had stopped waiting for that.
    Allowed { text: String, files: Vec<PathBuf> },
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
    /// What the AI it is for has not come for yet, oldest first.
    pending: Vec<Message>,
}

/// What an AI hears of the person at the window: what they changed since it last
/// looked, and what they wrote in a comment while it works. The comments
/// themselves are on the board, where every AI finds them when it is asked to do
/// them, so nothing is lost with what is kept here.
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
        }))
    }

    /// Account for what the person did in the window. Cheap when nothing changed.
    pub fn notice(&self, board: &Board) {
        lock(&self.0).notice(board, None);
    }

    /// The same right after a comment of theirs, which the AI `to` is to hear of
    /// while it works.
    pub fn commented(&self, board: &Board, to: Option<String>) {
        lock(&self.0).notice(board, to);
    }

    /// Tell the AI `to` that it may read `files` now, which it no longer waits for.
    pub fn allow(&self, board: &Board, text: String, files: Vec<PathBuf>, to: String) {
        let mut state = lock(&self.0);
        state.notice(board, None);
        let said = Said::Allowed { text, files };
        state.pending.push(Message { to, said });
    }

    /// The person took back what they allowed for this folder or file.
    pub fn revoked(&self, path: &Path) {
        lock(&self.0).pending.retain(|m| match &m.said {
            Said::Allowed { files, .. } => !files.iter().any(|f| f.starts_with(path)),
            Said::Comment(..) => true,
        });
    }

    /// The app of this AI was closed. No other gets what was for it by itself, or it
    /// would do the work of another.
    fn closed(&self, agent: &str) {
        lock(&self.0).pending.retain(|m| m.to != agent);
    }

    /// The person keeps the AIs out, so there is nobody to tell.
    pub fn dismiss(&self) {
        lock(&self.0).pending.clear();
    }

    /// Say in the answer of any other call what the person wrote meanwhile, so
    /// that the AI can still change course. It is said until the AI comes for it:
    /// many apps let a program make several calls at once and never show the AI all
    /// the answers.
    fn hint(&self, agent: &str, reply: Reply) -> Reply {
        match lock(&self.0).wrote(agent) {
            Some(text) => with(reply, Map::from_iter([("person_wrote".into(), text)])),
            None => reply,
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

    /// Add to the answer of `board_read` what the person wrote, and what they
    /// changed since this AI's last look.
    fn read(&self, board: &Board, agent: &str, reply: Reply) -> Reply {
        let mut state = lock(&self.0);
        let mut news = Map::new();
        if let Some(text) = state.wrote(agent) {
            news.insert("person_wrote".into(), text);
        }
        state.pending.retain(|m| m.to != agent);
        // At its first look an AI gets the whole board, so there are no changes to tell.
        if let Some(since) = state.look(agent) {
            state.changes(board, since, &mut news);
        }
        with(reply, news)
    }

    /// Whether anything waits for an AI.
    #[cfg(test)]
    pub fn waits(&self) -> bool {
        !lock(&self.0).pending.is_empty()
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
            self.pending.clear();
            return;
        }
        if !board.is_live() && !Arc::ptr_eq(&self.items, &board.doc.items) {
            self.log(&board.doc.items);
        }
        if !Arc::ptr_eq(&self.comments, &board.doc.comments) {
            self.comments = board.doc.comments.clone();
            for (comment, n) in persons(&board.doc.comments) {
                if self.noticed.insert((comment, n))
                    && let Some(to) = to.clone()
                {
                    let said = Said::Comment(comment, n);
                    self.pending.push(Message { to, said });
                }
            }
        }
    }

    /// What waits for this AI, in words. A comment that it has answered since, or that
    /// is done or gone, is left out.
    fn wrote(&self, agent: &str) -> Option<Value> {
        let own = self.pending.iter().filter(|m| m.to == agent);
        let words = own.filter_map(|m| match &m.said {
            Said::Allowed { text, .. } => Some(text.clone()),
            Said::Comment(id, n) => {
                let comment = self.comments.iter().find(|c| c.id == *id && !c.done)?;
                let text = &comment.thread.get(*n)?.text;
                let answered = comment.thread[*n..].iter().any(|m| !m.by.is_empty());
                let text: String = text.chars().take(500).collect();
                (!answered).then(|| format!("Comment {id}: {text}"))
            }
        });
        let words: Vec<String> = words.collect();
        (!words.is_empty()).then(|| words.join("\n").into())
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

    /// `agent` sees everything now. What it had seen before, unless it never looked.
    fn look(&mut self, agent: &str) -> Option<u64> {
        let at = self.looked.iter().position(|l| l.0 == agent);
        let before = at.and_then(|n| self.looked.remove(n)).map(|l| l.1);
        if self.looked.len() >= AGENTS {
            self.looked.pop_front();
        }
        self.looked.push_back((agent.to_owned(), self.seq));
        before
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
pub fn handle(board: &mut Board, agent_name: &str, tool: &str, args: &Value) -> Result<Reply> {
    let agent = Agent {
        id: agent_name.into(),
        name: agent_name.into(),
        folder: None,
    };
    run(board, &agent, tool, args, None)
}

/// One call by an AI: what it changes is its own to undo. `agent.id` tells
/// the AIs apart, so none takes back another's work. `files` are those the call
/// names, already read.
fn run(
    board: &mut Board,
    agent: &Agent,
    tool: &str,
    args: &Value,
    files: Option<Files>,
) -> Result<Reply> {
    let done = board.as_ai(&agent.id, |board| match files {
        Some(files) => files.apply(board, agent, args),
        None => dispatch(board, agent, tool, args),
    });
    done.map_err(|e| match e.chain().any(|e| e.is::<Unknown>()) {
        true => anyhow::anyhow!("{e:#}. It may have been deleted: look with board_read."),
        false => e,
    })
}

fn dispatch(board: &mut Board, agent: &Agent, tool: &str, args: &Value) -> Result<Reply> {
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
        "board_edit" => edit(board, agent, args, parse_ops(args)?),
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
        _ => bail!("Unknown tool: {tool}"),
    }
}

/// A place on a board, where every item could be too.
fn parse_region(region: &Value) -> Result<Rect> {
    let region = serde_json::from_value(region.clone())?;
    check_rect(region)?;
    Ok(region)
}

/// The operations of a `board_edit`, before anything of the call is done.
fn parse_ops(args: &Value) -> Result<Vec<Op>> {
    let ops: Vec<Op> = serde_json::from_value(args["ops"].clone()).context("expected ops")?;
    ensure!((1..=512).contains(&ops.len()), "expected 1-512 operations");
    Ok(ops)
}

fn edit(board: &mut Board, agent: &Agent, args: &Value, ops: Vec<Op>) -> Result<Reply> {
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
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    struct Window {
        host: Arc<Waking>,
        _dir: tempfile::TempDir,
    }

    impl Window {
        fn open() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let board = Board::open(dir.path().to_owned()).unwrap();
            let desk = Arc::new(Desk::new(&board));
            let wake = Wake::new(|| ());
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
            Self { host, _dir: dir }
        }
        fn call(&self, ai: &str, tool: &str, args: Value) -> Value {
            let reply = self.host.call(&agent(ai), tool, args, &Stop::default());
            serde_json::from_str(&reply.unwrap().text[0]).unwrap()
        }
        /// What an AI hears of the person when it looks.
        fn look(&self, ai: &str) -> Value {
            self.call(ai, "board_read", json!({"limit": 0}))
        }
        /// Something the person does in the window, which then looks.
        fn person<T>(&self, change: impl FnOnce(&mut Board) -> T) -> T {
            let mut board = lock(&self.host.host.board);
            let done = change(&mut board);
            self.host.desk.notice(&board);
            done
        }
        /// A comment of theirs, for this AI to hear of while it works.
        fn comment(&self, text: &str, to: &str) -> u64 {
            let mut board = lock(&self.host.host.board);
            let id = board.add_comment(None, [0., 0.], text, By::PERSON).unwrap();
            self.host.desk.commented(&board, Some(to.into()));
            id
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
    }

    fn ids(list: &Value) -> Vec<u64> {
        let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
        list.iter().map(|i| i["id"].as_u64().unwrap()).collect()
    }

    fn note_op(x: f64) -> Value {
        json!({"ops": [{"op": "note", "x": x, "y": 0, "text": "from an AI"}]})
    }

    /// The person can switch AIs off between a call's first look and the moment it
    /// asks. That must not leave a question behind.
    #[test]
    fn switching_off_leaves_no_question_that_was_just_beginning() {
        let w = Window::open();
        // As late as it gets: the call has been let in, and now it is off.
        w.host.host.company.switch(false);
        w.host.desk.dismiss();
        let elsewhere = tempfile::tempdir().unwrap();
        let args = json!({"path": elsewhere.path().join("x.png")});
        let stop = Stop::default();
        let why = w.host.ask(&agent("a"), "board_add_image", &args, &stop);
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
    fn a_comment_written_while_an_ai_works_is_in_its_next_answers_until_it_comes_for_it() {
        let w = Window::open();
        assert!(
            w.call("a", "board_edit", note_op(0.))
                .get("person_wrote")
                .is_none()
        );
        let one = w.comment("Warmer", "a");
        let two = w.comment("Rounder", "a");
        let words = format!("Comment {one}: Warmer\nComment {two}: Rounder");
        // An app may drop an answer, so that one is not the only one.
        for x in [100., 200.] {
            let told = w.call("a", "board_edit", note_op(x));
            assert_eq!(told["person_wrote"], *words);
            assert!(told["ids"].is_array(), "{told}");
        }
        // It is for that one alone, but any that is asked to do the comments finds it.
        let other = w.call("b", "board_edit", note_op(300.));
        assert!(other.get("person_wrote").is_none());
        let read = w.look("b");
        assert!(read.get("person_wrote").is_none());
        assert_eq!(read["comments"].as_array().unwrap().len(), 2);
        assert!(w.host.desk.waits());
        let read = w.look("a");
        assert_eq!(read["person_wrote"], *words);
        assert_eq!(read["comments"][0]["comment"], one);
        assert_eq!(read["comments"][0]["thread"][0]["text"], "Warmer");
        assert!(!w.host.desk.waits());
        let after = w.call("a", "board_edit", note_op(400.));
        assert!(after.get("person_wrote").is_none());
        assert!(w.look("a").get("person_wrote").is_none());
    }

    #[test]
    fn a_comment_that_is_answered_done_or_for_nobody_is_not_told() {
        let w = Window::open();
        let told = |w: &Window| w.call("a", "board_edit", note_op(0.))["person_wrote"].clone();
        let id = w.comment("Warmer", "a");
        assert!(told(&w).is_string());
        // It may answer without having come for it.
        let reply = json!({"ops": [{"op": "reply", "comment": id, "text": "Done"}]});
        w.call("a", "board_edit", reply);
        assert_eq!(told(&w), Value::Null);
        let id = w.comment("Rounder", "a");
        w.person(|b| b.set_done(id, true).unwrap());
        assert_eq!(told(&w), Value::Null);
        // Where nobody knows which AI it is about, it is only on the board.
        w.person(|b| b.add_comment(None, [0., 0.], "Here", By::PERSON).unwrap());
        assert_eq!(told(&w), Value::Null);
        assert_eq!(w.look("a")["comments"].as_array().unwrap().len(), 2);
        // Another board has other comments.
        w.comment("Bluer", "a");
        let other = tempfile::tempdir().unwrap();
        w.person(|b| *b = Board::open(other.path().to_owned()).unwrap());
        assert_eq!(told(&w), Value::Null);
        // Switched off and on again, the AI is a stranger.
        w.comment("Redder", "a");
        w.host.desk.dismiss();
        assert_eq!(told(&w), Value::Null);
    }

    #[test]
    fn what_was_for_an_ai_that_closed_goes_to_no_other_by_itself() {
        let w = Window::open();
        for ai in ["a", "b"] {
            w.look(ai);
            w.host.here(&agent(ai), true);
        }
        w.comment("Warmer", "a");
        w.host.here(&agent("a"), false);
        assert!(!w.host.desk.waits());
        // Written just as it was closed, it is no different.
        w.comment("Rounder", "a");
        w.host.closed("a");
        assert!(!w.host.desk.waits());
        w.host.closed("b");
        w.comment("Bluer", "b");
        w.host.closed("b");
        assert!(w.host.desk.waits(), "that one is still open");
        assert_eq!(w.look("b")["comments"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn what_was_allowed_late_is_for_the_ai_that_asked() {
        let w = Window::open();
        let desk = &w.host.desk;
        for ai in ["a", "b"] {
            w.look(ai);
            w.host.here(&agent(ai), true);
        }
        let allow = |file: &str| {
            let board = lock(&w.host.host.board);
            desk.allow(&board, "You may.".into(), vec![file.into()], "a".into());
        };
        allow("/pics/a.png");
        assert!(w.look("b").get("person_wrote").is_none());
        let told = w.call("a", "board_edit", note_op(0.));
        assert_eq!(told["person_wrote"], "You may.");
        assert_eq!(w.look("a")["person_wrote"], "You may.");
        assert!(w.look("a").get("person_wrote").is_none());

        // Taken back, it is not said any more.
        allow("/pics/b.png");
        desk.revoked(Path::new("/other"));
        assert!(desk.waits());
        desk.revoked(Path::new("/pics"));
        assert!(!desk.waits());

        // It ends with the board, and with the app.
        allow("/pics/a.png");
        let other = tempfile::tempdir().unwrap();
        w.person(|b| *b = Board::open(other.path().to_owned()).unwrap());
        assert!(!desk.waits());
        allow("/pics/a.png");
        w.host.here(&agent("a"), false);
        assert!(!desk.waits());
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
    fn a_look_tells_what_the_person_did_since_the_last() {
        let w = Window::open();
        let (kept, moved, gone) = (w.draw(0.), w.draw(200.), w.draw(400.));
        assert!(w.look("a").get("person_changed").is_none(), "all is new");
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
        let got = w.look("a");
        assert_eq!(got["selection"], json!([kept, added]));
        let changed = &got["person_changed"];
        assert_eq!(ids(&changed["added"]), [added]);
        assert_eq!(ids(&changed["changed"]), [moved]);
        assert_eq!(ids(&changed["deleted"]), [gone]);
        assert_eq!(
            changed["changed"][0],
            json!({"id": moved, "kind": "note", "bounds": [210, 20, 100, 50]})
        );
        assert!(w.look("a").get("person_changed").is_none());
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
    fn changes_between_calls_are_reported_and_an_ais_own_are_not() {
        let w = Window::open();
        w.look("a");
        w.look("b");
        let drawn = w.draw(0.);
        // An AI edit of the person's item, and one of its own.
        let tint = json!({"ops": [{"op": "update", "id": drawn, "color": "#ff0000"}]});
        w.call("a", "board_edit", tint);
        w.call("a", "board_edit", note_op(200.));
        w.call("b", "board_edit", note_op(400.));
        let got = w.look("a");
        assert_eq!(ids(&got["person_changed"]["added"]), [drawn]);
        assert_eq!(got["person_changed"].as_object().unwrap().len(), 1);

        // Nothing new for the one that has looked; another AI has not yet.
        assert!(w.look("a").get("person_changed").is_none());
        w.call("b", "board_edit", note_op(600.));
        w.call("a", "board_history", json!({"direction": "undo"}));
        let got = w.look("b");
        assert_eq!(ids(&got["person_changed"]["added"]), [drawn]);
        assert_eq!(got["person_changed"].as_object().unwrap().len(), 1);
    }

    #[test]
    fn a_long_list_of_changes_is_capped() {
        let w = Window::open();
        w.look("a");
        for n in 0..CHANGES + 5 {
            w.draw(n as f64);
        }
        let got = w.look("a");
        assert_eq!(ids(&got["person_changed"]["added"]).len(), CHANGES);
        assert_eq!(got["person_changed"]["more"], 5);
    }

    #[test]
    fn another_board_is_said_so_and_leaves_the_old_changes_behind() {
        let w = Window::open();
        w.look("a");
        w.draw(0.);
        let other = tempfile::tempdir().unwrap();
        w.person(|b| *b = Board::open(other.path().to_owned()).unwrap());
        let drawn = w.draw(100.);
        let got = w.look("a");
        assert_eq!(got["another_board_opened"], true);
        assert_eq!(ids(&got["person_changed"]["added"]), [drawn]);
        assert_eq!(got["person_changed"].as_object().unwrap().len(), 1);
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
        w.look("c");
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
        let got = w.look("c");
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
        let got = w.look("a");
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
