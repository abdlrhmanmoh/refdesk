//! The live board: the document, its files, the selection and undo. It holds no
//! pixels and knows nothing of a window.
use crate::{
    archive::{Package, Storage},
    lock::{self, Lock},
    platform,
    versions::{self, Version, Versions},
};
use anyhow::{Context, Result, ensure};
use patch::{Marks, Step};
use refdesk_core::{
    AssetKind, Item, Pt, View, arrange, bounds,
    document::{Document, Lost, Message},
    valid_color,
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};

mod apply;
mod comments;
mod navigation;
mod ops;
mod pace;
mod patch;
mod saves;
mod select;
mod undo;

pub use ops::{By, Op, Reflow};
pub use patch::{Left, Why};
pub use select::{Clip, ClipFile, Layer};

/// Undo steps kept for each author while a board is open.
pub const HISTORY: usize = 100;

/// An id that is not on the board, for a caller that has more to say about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    Item(u64),
    Comment(u64),
}
impl std::fmt::Display for Unknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Item(id) => write!(f, "unknown item id {id}"),
            Self::Comment(id) => write!(f, "unknown comment id {id}"),
        }
    }
}
impl std::error::Error for Unknown {}

pub struct Board {
    /// Read freely. Change `view` directly; change items through the methods,
    /// or between `begin` and `commit`.
    pub doc: Document,
    pub storage: Storage,
    pub root: PathBuf,
    /// Selected item ids.
    pub selection: Vec<u64>,
    /// Size of the board area on screen, used for framing.
    pub screen: Pt,
    /// Damaged items and values that were left out when the board was opened.
    pub lost: usize,
    /// The same for what a newer version wrote and this one cannot keep.
    pub newer: usize,
    histories: undo::Histories,
    /// Items as they were when a change in progress began.
    live: Option<Arc<Vec<Item>>>,
    writer: Option<saves::Writer>,
    defer_saves: bool,
    versions: Option<Versions>,
    kept: Option<Instant>,
    /// Where the original was copied, if anything was left out, before the first save over it.
    rescued: Arc<OnceLock<PathBuf>>,
    /// Held by editors of a board on disk, and by their save thread.
    lock: Option<Lock>,
    read_only: bool,
}

impl Board {
    /// Opens a `.refdesk` file or a project folder to edit it, creating the
    /// folder if there is nothing there. No other process can edit it as long as
    /// the board lives. Damaged items are left out and counted in `lost`, and
    /// what a newer version wrote and cannot be kept in `newer`; the file is
    /// then copied aside before it is replaced.
    pub fn open(root: PathBuf) -> Result<Self> {
        if !root.is_file() {
            fs::create_dir_all(&root)?;
        }
        Self::open_locked(lock::project(&root)?)
    }

    /// `open` for a caller that took the lock first, to create the project.
    pub fn open_locked(lock: Lock) -> Result<Self> {
        let root = lock.path();
        if !root.is_file() {
            fs::create_dir_all(root.join("images"))?;
        }
        let mut board = Self::load(root.to_owned(), false)?;
        board.lock = Some(lock);
        Ok(board)
    }

    /// The last save of an existing project, also while someone else edits it.
    /// Nothing is written to it, and saving this board fails.
    pub fn open_read_only(root: &Path) -> Result<Self> {
        ensure!(root.try_exists()?, "No board at {}", root.display());
        Self::load(lock::target(root)?, true)
    }

    fn load(root: PathBuf, read_only: bool) -> Result<Self> {
        let (storage, doc, lost) = if root.is_file() {
            Package::open(root)?
        } else {
            let file = root.join("board.json");
            let (doc, lost, stamp) = if file.try_exists()? {
                let mut input = fs::File::open(file)?;
                let stamp = platform::stamp(&input.metadata()?);
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut input, &mut bytes)?;
                let (doc, lost) = Document::parse_loose(&bytes)
                    .context("Cannot read board; original left intact")?;
                (doc, lost, Some(stamp))
            } else {
                (Document::empty(), Lost::default(), None)
            };
            let storage = Storage::Folder(root, Arc::new(Mutex::new(stamp)), read_only);
            (storage, doc, lost)
        };
        let mut board = Self::from_document(storage, doc);
        (board.lost, board.newer) = (lost.damaged, lost.newer);
        board.read_only = read_only;
        Ok(board)
    }

    pub fn from_document(storage: Storage, doc: Document) -> Self {
        Self {
            doc,
            root: storage.path().to_owned(),
            storage,
            selection: vec![],
            screen: [1100., 740.],
            lost: 0,
            newer: 0,
            histories: undo::Histories::default(),
            live: None,
            writer: None,
            defer_saves: false,
            versions: None,
            kept: None,
            rescued: Arc::default(),
            lock: None,
            read_only: false,
        }
    }

    pub fn alloc(&mut self) -> u64 {
        let id = self.doc.next;
        self.doc.next += 1;
        id
    }
    pub fn index(&self, id: u64) -> Result<usize> {
        let at = self.doc.items.iter().position(|i| i.id == id);
        let at = at.ok_or(Unknown::Item(id))?;
        self.check_known(at)?;
        Ok(at)
    }
    fn check_known(&self, at: usize) -> Result<()> {
        let item = &self.doc.items[at];
        ensure!(
            !item.is_unknown(),
            "item {} was made by a newer Refdesk. This one keeps it but cannot show or change it.",
            item.id
        );
        Ok(())
    }
    /// An item, unless it is of a kind this version does not know.
    pub fn get(&self, id: u64) -> Option<&Item> {
        let mut items = self.doc.items.iter();
        items.find(|i| i.id == id && !i.is_unknown())
    }
    /// Everything painted by items that are not hidden.
    pub fn area(&self) -> Option<refdesk_core::Rect> {
        bounds(
            self.doc
                .items
                .iter()
                .filter(|i| !i.hidden)
                .map(Item::ink_bounds),
        )
    }
    /// Frame one item and select it unless it is locked, or the whole board.
    pub fn focus(&mut self, id: Option<u64>) -> Result<()> {
        let region = match id {
            Some(id) => Some(self.doc.items[self.index(id)?].outline()),
            None => self.area(),
        };
        self.doc.view = region
            .map(|r| View::fit(r, self.screen, 48.))
            .unwrap_or_else(View::new);
        if let Some(id) = id {
            self.selection = vec![id];
            self.prune_selection();
        }
        Ok(())
    }
    /// Frame whatever is selected, or everything.
    pub fn focus_selection(&mut self) {
        let items = &self.doc.items;
        let chosen = bounds(self.chosen().into_iter().map(|n| items[n].outline()));
        if let Some(r) = chosen.or(self.area()) {
            self.doc.view = View::fit(r, self.screen, 48.);
        }
    }

    fn idle_only(&self) -> Result<()> {
        ensure!(self.live.is_none(), "A change is still in progress");
        Ok(())
    }

    /// Start a change that is made bit by bit, such as a drag. Change
    /// `doc.items_mut()` freely, then `commit` or `cancel`. Saves made in the
    /// meantime hold the board as it was.
    pub fn begin(&mut self) {
        if self.live.is_none() {
            self.live = Some(self.doc.items.clone());
        }
    }
    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }
    /// One undo step for everything since `begin`. False when nothing changed.
    pub fn commit(&mut self) -> Result<bool> {
        match self.live.take() {
            Some(before) => self.commit_from(before),
            None => Ok(false),
        }
    }
    pub fn cancel(&mut self) {
        if let Some(before) = self.live.take() {
            self.doc.items = before;
            self.prune_selection();
        }
    }
    /// Change items as one undo step, or not at all. Take new ids from `alloc`
    /// beforehand.
    pub fn change(&mut self, edit: impl FnOnce(&mut Vec<Item>) -> Result<()>) -> Result<bool> {
        self.idle_only()?;
        let before = self.doc.items.clone();
        if let Err(e) = edit(self.doc.items_mut()) {
            self.doc.items = before;
            return Err(e);
        }
        self.commit_from(before)
    }

    /// Record how the items differ from `before`, or go back to it.
    fn commit_from(&mut self, before: Arc<Vec<Item>>) -> Result<bool> {
        let older = self.version_due(&before).then(|| before.clone());
        let navigation = self.doc.navigation.clone();
        let (step, marks) = self.histories.between(&before, &mut self.doc);
        if step.is_empty() {
            self.doc.items = before;
            return Ok(false);
        }
        if let Err(e) = self.check(&step).and_then(|()| self.record(step, marks)) {
            self.doc.items = before;
            self.doc.navigation = navigation;
            return Err(e);
        }
        if let Some(items) = older {
            self.keep_version(items);
        }
        Ok(true)
    }

    fn check(&mut self, step: &Step) -> Result<()> {
        let mut top = 0;
        for item in step.touched() {
            item.valid()?;
            top = top.max(item.id);
        }
        if step.adds_or_removes() {
            let mut seen = HashSet::with_capacity(self.doc.items.len());
            ensure!(
                self.doc.items.iter().all(|i| i.id > 0 && seen.insert(i.id)),
                "Two items have the same number"
            );
        }
        self.doc.next = self.doc.next.max(top + 1);
        Ok(())
    }

    /// Save a change and give it to whoever is making it. The caller puts the
    /// board back when this fails.
    fn record(&mut self, step: Step, marks: Marks) -> Result<()> {
        let format = self.advance();
        if let Err(e) = self.save() {
            self.doc.revision -= 1;
            self.doc.format = format;
            return Err(e);
        }
        self.histories.record(step, marks);
        self.prune_selection();
        Ok(())
    }

    /// Count a change and pick the oldest format that holds the board. Returns
    /// the previous format for undoing this.
    fn advance(&mut self) -> String {
        self.doc.revision += 1;
        let needed = self.doc.needed_format();
        std::mem::replace(&mut self.doc.format, needed.into())
    }

    /// Files that only undo or redo still refer to.
    pub fn keep_history_assets(&self, keep: &mut HashSet<String>) {
        for item in self.histories.items() {
            keep.extend(item.assets().map(|(_, key)| key.to_owned()));
        }
    }

    /// The color behind the items. Like comments it is saved but not undone.
    pub fn set_background(&mut self, color: Option<&str>) -> Result<()> {
        ensure!(color.is_none_or(valid_color), "use #rrggbb colors");
        let previous = std::mem::replace(&mut self.doc.background, color.map(str::to_owned));
        let format = self.advance();
        if let Err(e) = self.save() {
            self.doc.background = previous;
            self.doc.revision -= 1;
            self.doc.format = format;
            return Err(e);
        }
        Ok(())
    }

    /// Put imported items on the board around `at`, several of them tidied, as
    /// one undo step, and select them. They get their ids here.
    pub fn add_new(&mut self, mut items: Vec<Item>, at: Option<Pt>) -> Result<Vec<u64>> {
        self.idle_only()?;
        ensure!(!items.is_empty(), "Nothing to add");
        let empty = self.doc.items.is_empty();
        let at = at.unwrap_or(if empty {
            [0., 0.]
        } else {
            self.doc.view.center
        });
        let ids: Vec<u64> = items
            .iter_mut()
            .map(|i| {
                i.id = self.alloc();
                i.id
            })
            .collect();
        if items.len() > 1 {
            let mut y = 0.;
            for item in &mut items {
                item.transform(0., y, 1.);
                y += item.bounds[3] + 40.;
            }
            let refs: Vec<&Item> = items.iter().collect();
            let plan = arrange::plan(&refs, arrange::How::Tidy, 0);
            for (item, ([x, y], k)) in items.iter_mut().zip(plan) {
                item.transform(x, y, k);
            }
        }
        let [x, y, w, h] = bounds(items.iter().map(Item::outline)).context("Nothing to add")?;
        for item in &mut items {
            item.move_by(at[0] - (x + w / 2.), at[1] - (y + h / 2.));
        }
        let added = items.clone();
        if let Err(e) = self.change(|list| {
            list.extend(items);
            Ok(())
        }) {
            self.discard_unused(&added);
            return Err(e);
        }
        self.selection = ids.clone();
        Ok(ids)
    }

    /// Delete the staged files of items that did not get onto the board, unless
    /// the board or its history uses them too.
    fn discard_unused(&self, items: &[Item]) {
        let mut used = HashSet::new();
        self.keep_history_assets(&mut used);
        used.extend(
            self.doc
                .items
                .iter()
                .flat_map(Item::assets)
                .map(|(_, key)| key.to_owned()),
        );
        let unused = items
            .iter()
            .filter(|i| i.assets().all(|(_, key)| !used.contains(key)));
        crate::assets::discard(&self.storage, unused);
    }

    /// Keep earlier versions of this board under `data_dir` while it is edited.
    pub fn keep_versions(&mut self, data_dir: &std::path::Path) {
        self.versions = Some(Versions::new(data_dir, &self.root));
    }
    /// Newest first.
    pub fn versions(&self) -> Vec<Version> {
        self.versions
            .as_ref()
            .map(Versions::list)
            .unwrap_or_default()
    }
    fn version_due(&self, before: &[Item]) -> bool {
        self.versions.is_some()
            && !before.is_empty()
            && self.kept.is_none_or(|t| t.elapsed() >= versions::EVERY)
    }
    fn keep_version(&mut self, items: Arc<Vec<Item>>) {
        let Some(versions) = &self.versions else {
            return;
        };
        let doc = Document {
            format: self.doc.format.clone(),
            items,
            ..self.doc.clone()
        };
        self.kept = Some(Instant::now());
        match &self.writer {
            Some(writer) => writer.keep_version(versions.clone(), doc),
            // Losing a version must never fail the edit that caused it.
            None => {
                if let Err(e) = versions.keep(&doc) {
                    eprintln!("Refdesk earlier versions: {e:#}");
                }
            }
        }
    }
    /// Bring back the items and background of an earlier version. The board as
    /// it is now is kept as a version too, and undo works. Returns how many
    /// items could not come back because their files are gone.
    pub fn restore_version(&mut self, id: u64) -> Result<usize> {
        self.idle_only()?;
        let versions = self
            .versions
            .clone()
            .context("Earlier versions are not kept for this board")?;
        let mut doc = versions.load(id)?;
        let count = doc.items.len();
        let recover = |kind: AssetKind, key: &str| versions.recover(&self.storage, kind, key);
        let items = doc.items_mut();
        items.retain(|i| i.asset().is_none_or(|(kind, key)| recover(kind, key)));
        for item in items.iter_mut() {
            if let Some(p) = item.picture_mut()
                && p.cut
                    .as_deref()
                    .is_some_and(|k| !recover(AssetKind::Image, k))
            {
                p.cut = None;
            }
        }
        for (kind, key) in doc.items.iter().flat_map(Item::assets) {
            recover(kind, key);
        }
        let lost = count - doc.items.len();
        self.kept = None;
        // Kept here, while the board still has its own color.
        if (doc.items != self.doc.items || doc.background != self.doc.background)
            && self.version_due(&self.doc.items)
        {
            self.keep_version(self.doc.items.clone());
        }
        self.doc.next = self.doc.next.max(doc.next);
        let background = self.doc.background.clone();
        self.doc.background = doc.background;
        let before = std::mem::replace(&mut self.doc.items, doc.items);
        match self.commit_from(before) {
            Ok(true) => Ok(lost),
            Ok(false) => {
                if background != self.doc.background {
                    let wanted = std::mem::replace(&mut self.doc.background, background);
                    self.set_background(wanted.as_deref())?;
                }
                Ok(lost)
            }
            Err(e) => {
                self.doc.background = background;
                Err(e)
            }
        }
    }

    /// A page of the board as JSON, for `board_read`. `search` matches source
    /// paths, names and note text without regard to case. Items of kinds this
    /// version does not know are only counted.
    pub fn state(&self, offset: usize, limit: usize, search: Option<&str>) -> Value {
        let q = search.unwrap_or_default().trim().to_lowercase();
        let matches = |item: &&Item| {
            use refdesk_core::Shape::*;
            !item.is_unknown()
                && (q.is_empty()
                    || match &item.shape {
                        Image(p) | Video(p) => p
                            .source
                            .as_ref()
                            .unwrap_or(&p.name)
                            .to_lowercase()
                            .contains(&q),
                        Model(m) => m.name.to_lowercase().contains(&q),
                        Note { text, .. } => text.to_lowercase().contains(&q),
                        _ => false,
                    })
        };
        let unknown = self.doc.unknown_items();
        let total = if q.is_empty() {
            self.doc.items.len() - unknown
        } else {
            self.doc.items.iter().filter(matches).count()
        };
        let first = offset.min(total);
        let last = first.saturating_add(limit).min(total);
        let packed = matches!(self.storage, Storage::Packed(_));
        let comments: Vec<Value> = self
            .doc
            .comments
            .iter()
            .filter(|c| !c.done)
            .map(|c| {
                let said = |m: &Message| json!({"by": m.by, "text": m.text, "time": m.time});
                let thread: Vec<Value> = c.thread.iter().map(said).collect();
                json!({"comment": c.id, "at": c.spot(&self.doc.items), "on_item": c.on,
                       "thread": thread})
            })
            .collect();
        let mut state = json!({
            "format": self.doc.format, "storage": if packed {"zip"} else {"directory"},
            "project_path": self.root.to_string_lossy(),
            "project_dir": (!packed).then(|| self.root.to_string_lossy()),
            "images_dir": (!packed).then(|| self.root.join("images").to_string_lossy().into_owned()),
            "image_prefix": "images/",
            "total": total, "offset": first,
            "items": self.doc.items.iter().filter(matches).skip(first).take(last-first).collect::<Vec<_>>(),
            "revision": self.doc.revision, "selected": self.selected(), "selection": self.selection,
            "viewport": self.doc.view.region(self.screen), "zoom": self.doc.view.zoom, "bounds": self.area(),
            "views": self.doc.navigation.views.keys().collect::<Vec<_>>(),
            "groups": self.doc.navigation.groups.keys().collect::<Vec<_>>(),
            "comments": comments, "background": self.doc.background, "lost": self.lost,
        });
        if unknown + self.newer > 0 {
            state["from_newer_refdesk"] =
                json!({"items_not_shown": unknown, "details_lost": self.newer});
        }
        state
    }
}
