//! Keeping the board in the browser, in IndexedDB: the document as in a
//! `.refdesk` file, and each picture file once. Only one tab has the board at a
//! time, see `alone` in `page.js`.

use crate::memory::{Files, MemoryBoard};
use crate::page;
use refdesk_core::document::Document;
use std::{cell::RefCell, collections::BTreeSet, rc::Rc, sync::Arc};
use wasm_bindgen::{JsCast, JsValue};
use web_time::Duration;

/// How long the view has to be still before it is kept, in seconds.
const STILL: f64 = 0.5;

/// What of a board was kept, to see whether it has changed since.
#[derive(Clone)]
struct Mark {
    files: Arc<Files>,
    revision: u64,
    saved: u64,
    view: [f64; 3],
}

impl Mark {
    fn of(board: &MemoryBoard) -> Self {
        let view = board.doc.view;
        Self {
            files: board.files.clone(),
            revision: board.doc.revision,
            saved: board.saved,
            view: [view.center[0], view.center[1], view.zoom],
        }
    }
    /// The same but for the view.
    fn same_board(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.files, &other.files)
            && (self.revision, self.saved) == (other.revision, other.saved)
    }
    fn same(&self, other: &Self) -> bool {
        self.same_board(other) && self.view == other.view
    }
}

/// What is in the browser, by name, and whether the last attempt worked.
struct Written {
    names: BTreeSet<String>,
    worked: bool,
}

pub struct Keeper {
    /// None while a write is under way.
    names: Option<BTreeSet<String>>,
    kept: Mark,
    writing: Mark,
    done: Rc<RefCell<Option<Written>>>,
    /// The view that was last seen, and since when, in egui's time.
    seen: ([f64; 3], f64),
    /// When the last write began, and when the next may.
    began: f64,
    rest: f64,
    pub failed: bool,
    /// The board of last time could not be read, so it is not written over.
    pub off: bool,
}

/// The board of last time, and what keeps it from now on.
pub async fn start() -> (MemoryBoard, Keeper) {
    let opened = page::open().await.is_ok();
    let last = if opened { last().await.ok() } else { None };
    // Whatever went wrong, there may be a board that must not be written over.
    let off = last.is_none();
    let (board, names) = last.unwrap_or_else(|| (MemoryBoard::new(), BTreeSet::new()));
    let mark = Mark::of(&board);
    let keeper = Keeper {
        names: Some(names),
        seen: (mark.view, 0.),
        kept: mark.clone(),
        writing: mark,
        done: Rc::default(),
        began: 0.,
        rest: 0.,
        failed: !opened,
        off,
    };
    (board, keeper)
}

async fn last() -> Result<(MemoryBoard, BTreeSet<String>), JsValue> {
    let names = names().await?;
    let kept = page::board().await?;
    if kept.is_undefined() {
        return Ok((MemoryBoard::new(), names));
    }
    let get = |field: &str| js_sys::Reflect::get(&kept, &field.into()).ok();
    let text = |field| get(field)?.as_string();
    let json = text("json").ok_or("no board")?;
    let (doc, _) = Document::parse_loose(json.as_bytes()).map_err(|e| e.to_string())?;
    let mut board = MemoryBoard::of(doc, text("name").unwrap_or_default());
    board.saved = get("saved").and_then(|v| v.as_f64()).unwrap_or(0.) as u64;
    let all: Vec<String> = names.iter().cloned().collect();
    for name in board.needed(&all) {
        let bytes = page::load(&name).await?;
        let bytes: js_sys::Uint8Array = bytes.dyn_into()?;
        board.files.put(name, bytes.to_vec());
    }
    Ok((board, names))
}

async fn names() -> Result<BTreeSet<String>, JsValue> {
    let names = js_sys::Array::from(&page::names().await?);
    Ok(names.iter().filter_map(|n| n.as_string()).collect())
}

/// What is written at once.
struct Snapshot {
    json: String,
    name: String,
    saved: u64,
    files: Arc<Files>,
}

impl Snapshot {
    /// The files first: the board only ever names those that are there.
    async fn write(&self, there: &mut BTreeSet<String>) -> Result<(), JsValue> {
        let wanted: BTreeSet<String> = self.files.names().into_iter().collect();
        for name in &wanted {
            if !there.contains(name)
                && let Some(bytes) = self.files.get(name)
            {
                page::put(name, &bytes).await?;
                there.insert(name.clone());
            }
        }
        let gone = there.difference(&wanted).cloned().collect();
        page::settle(&self.json, &self.name, self.saved as f64, gone).await?;
        *there = wanted;
        Ok(())
    }
}

impl Keeper {
    /// Keep what has changed, soon after it did and one write at a time.
    pub fn keep(&mut self, ctx: &egui::Context, board: &MemoryBoard) {
        let now = ctx.input(|i| i.time);
        if let Some(done) = self.done.borrow_mut().take() {
            self.names = Some(done.names);
            self.failed = !done.worked;
            // Also after a failure, or it would be tried again without end.
            self.kept = self.writing.clone();
            // A large board that takes long is not written all the time.
            self.rest = now + (10. * (now - self.began)).min(5.);
        }
        let mark = Mark::of(board);
        if self.seen.0 != mark.view {
            self.seen = (mark.view, now);
        }
        if self.off || mark.same(&self.kept) {
            page::warn((self.off || self.failed) && board.unsaved());
            return;
        }
        // Where someone looks is no work to lose.
        let changed = !mark.same_board(&self.kept);
        page::warn(changed);
        if self.names.is_none() {
            return;
        }
        let still = if changed { now } else { self.seen.1 + STILL };
        let due = still.max(self.rest);
        if due > now {
            ctx.request_repaint_after(Duration::from_secs_f64(due - now));
            return;
        }
        let Some(mut there) = self.names.take() else {
            return;
        };
        if changed && self.kept.revision == 0 {
            page::precious();
        }
        self.began = now;
        self.writing = mark;
        let (ctx, done) = (ctx.clone(), self.done.clone());
        let json = serde_json::to_string(&board.doc);
        let snapshot = json.map(|json| Snapshot {
            json,
            name: board.name.clone(),
            saved: board.saved,
            files: board.files.clone(),
        });
        wasm_bindgen_futures::spawn_local(async move {
            let mut worked = false;
            if let Ok(snapshot) = snapshot {
                worked = snapshot.write(&mut there).await.is_ok();
                // The browser may have closed or emptied the database.
                if !worked && page::open().await.is_ok() {
                    there = names().await.unwrap_or_default();
                    worked = snapshot.write(&mut there).await.is_ok();
                }
            }
            let names = there;
            *done.borrow_mut() = Some(Written { names, worked });
            ctx.request_repaint();
        });
    }
}
