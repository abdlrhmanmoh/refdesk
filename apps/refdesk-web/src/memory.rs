//! The board and its files, all in memory: a page has no disk. It is written and
//! read as a `.refdesk` file by the same code as the desktop's.

use anyhow::{Context, Result, ensure};
use refdesk_core::{
    AssetKind, Assets, Edit, FileKind, Item, MAX_IMAGE, Pt, View,
    archive::{self, Index},
    arrange, bounds, decode,
    document::Document,
    picture_item, selection, sniff, thumbnail,
};
use refdesk_ui::BoardSource;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Cursor,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use web_time::{SystemTime, UNIX_EPOCH};

/// Undo steps kept, as many as on the desktop.
const HISTORY: usize = 100;
/// The most that the files of a board may take, and a board file. A page has 4 GB
/// for everything, and saving takes the files twice.
pub const ROOM: usize = 1 << 30;
const NAME: &str = "Board";

/// The files of a board, by the names they have in a `.refdesk` file: pictures,
/// their small previews, and stills of videos and models.
#[derive(Default)]
pub struct Files(Mutex<BTreeMap<String, Arc<[u8]>>>);

fn picture_name(key: &str) -> String {
    format!("{}{key}", AssetKind::Image.folder())
}
fn preview_name(key: &str) -> String {
    format!("thumbnails/{key}.png")
}
fn still_name(id: u64) -> String {
    format!("posters/{id}.png")
}

impl Files {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Arc<[u8]>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn get(&self, name: &str) -> Option<Arc<[u8]>> {
        self.lock().get(name).cloned()
    }
    pub fn put(&self, name: String, bytes: Vec<u8>) {
        self.lock().insert(name, bytes.into());
    }
    pub fn names(&self) -> Vec<String> {
        self.lock().keys().cloned().collect()
    }
    fn size(&self) -> usize {
        self.lock().values().map(|b| b.len()).sum()
    }
}

impl Assets for Files {
    fn bytes(&self, kind: AssetKind, key: &str) -> Result<Vec<u8>> {
        let file = self.get(&format!("{}{key}", kind.folder()));
        Ok(file.context("This picture is missing")?.to_vec())
    }
    fn thumb(&self, key: &str) -> Option<Vec<u8>> {
        Some(self.get(&preview_name(key))?.to_vec())
    }
    fn poster(&self, item: &Item, _side: u32) -> Option<Vec<u8>> {
        Some(self.get(&still_name(item.id))?.to_vec())
    }
}

/// A picture file that has been read, to be put on a board.
pub struct Picture {
    item: Item,
    key: String,
    bytes: Vec<u8>,
    preview: Option<Vec<u8>>,
}

impl Picture {
    pub fn read(name: &str, bytes: Vec<u8>) -> Result<Self> {
        let Some(FileKind::Image(ext)) = sniff(&bytes, name) else {
            anyhow::bail!("Only PNG, JPG, GIF, WebP and BMP pictures can be added here");
        };
        ensure!(
            bytes.len() as u64 <= MAX_IMAGE,
            "This picture is over 64 MB"
        );
        let image = decode(&bytes).context("This picture is damaged")?;
        let pixels = [image.width(), image.height()];
        let preview = (pixels[0].max(pixels[1]) > 128)
            .then(|| thumbnail(&image).ok())
            .flatten();
        let key = fresh_key(ext);
        let item = picture_item(key.clone(), name.to_owned(), &bytes, pixels, None);
        item.valid()?;
        Ok(Self {
            item,
            key,
            bytes,
            preview,
        })
    }
}

/// A name that no other picture has, also not on another board.
fn fresh_key(ext: &str) -> String {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    format!("{}-{n}.{ext}", time.unwrap_or_default().as_nanos())
}

/// How to get back from some items to those before: the order of all, and the
/// ones that were different.
struct Step {
    order: Vec<u64>,
    items: Vec<Item>,
}

impl Step {
    fn back(from: &[Item], to: &[Item]) -> Self {
        let now: HashMap<u64, &Item> = from.iter().map(|i| (i.id, i)).collect();
        Self {
            order: to.iter().map(|i| i.id).collect(),
            items: to
                .iter()
                .filter(|i| now.get(&i.id) != Some(i))
                .cloned()
                .collect(),
        }
    }
    fn take(&self, from: &[Item]) -> Vec<Item> {
        let mut all: HashMap<u64, &Item> = from.iter().map(|i| (i.id, i)).collect();
        all.extend(self.items.iter().map(|i| (i.id, i)));
        let items = self.order.iter().filter_map(|id| all.get(id));
        items.map(|i| (*i).clone()).collect()
    }
}

pub struct MemoryBoard {
    pub doc: Document,
    pub files: Arc<Files>,
    pub selection: Vec<u64>,
    /// Without an ending.
    pub name: String,
    /// The revision that a file was last written or read of.
    pub saved: u64,
    /// Why the last change could not be made, until the page takes it.
    pub error: Option<String>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    screen: Pt,
}

impl MemoryBoard {
    pub fn new() -> Self {
        Self::of(Document::empty(), NAME.into())
    }

    pub fn of(doc: Document, name: String) -> Self {
        Self {
            saved: doc.revision,
            doc,
            files: Arc::default(),
            selection: vec![],
            name,
            error: None,
            undo: vec![],
            redo: vec![],
            screen: [1100., 740.],
        }
    }

    /// Read a `.refdesk` file. Also returns what the person has to know of what is
    /// not shown or not kept.
    pub fn open(file: &str, bytes: Vec<u8>) -> Result<(Self, Vec<String>)> {
        let (index, doc, mut lost) = Index::read_loose(bytes)
            .with_context(|| format!("{file} is damaged or not a Refdesk board"))?;
        let name = file.strip_suffix(".refdesk").unwrap_or(file);
        let board = Self::of(doc, name.to_owned());
        for (kind, key) in archive::files_of_board(&board.doc) {
            if !index.members(kind).contains(&key) {
                continue;
            }
            match index.bytes(kind, &key) {
                Ok(bytes) => board.files.put(format!("{}{key}", kind.folder()), bytes),
                Err(_) => lost.damaged += 1,
            }
            if let Some(preview) = index.thumb(&key) {
                board.files.put(preview_name(&key), preview);
            }
        }
        for id in archive::poster_ids(&board.doc) {
            if let Some(still) = index.poster(id) {
                board.files.put(still_name(id), still);
            }
        }
        let count = |n: usize, what: &str| match n {
            1 => format!("1 {what}"),
            n => format!("{n} {what}s"),
        };
        let unseen = board.doc.unknown_items();
        let told = [
            (lost.damaged, "damaged item", "could not be read"),
            (
                unseen,
                "item",
                "made by a newer Refdesk, not shown but kept",
            ),
            (
                lost.newer,
                "detail",
                "of a newer Refdesk, which cannot be kept",
            ),
        ];
        let told = told.into_iter().filter(|t| t.0 > 0);
        let told = told.map(|(n, what, why)| format!("{file}: {} {why}.", count(n, what)));
        let told = told.collect();
        Ok((board, told))
    }

    /// The board as a `.refdesk` file, and how many pictures are not in it because
    /// they are missing.
    pub fn file(&self) -> Result<(Vec<u8>, usize)> {
        // Grown bit by bit it would need twice the memory.
        let room = self.files.size() + (16 << 20);
        let out = Cursor::new(Vec::with_capacity(room));
        // A board is saved even when it cannot be drawn.
        let draw = |doc: &Document| refdesk_render::preview(doc, &*self.files).unwrap_or_default();
        let (out, lost) = archive::create(out, &*self.files, self.doc.clone(), draw)?;
        Ok((out.into_inner(), lost))
    }

    /// Whether there is something here that no file has.
    pub fn unsaved(&self) -> bool {
        self.doc.revision != self.saved && !self.doc.items.is_empty()
    }

    /// The names of the files that the board needs, of those there are.
    pub fn needed(&self, there: &[String]) -> Vec<String> {
        let mut needed: HashSet<String> = HashSet::new();
        for (kind, key) in archive::files_of_board(&self.doc) {
            needed.insert(format!("{}{key}", kind.folder()));
            needed.insert(preview_name(&key));
        }
        needed.extend(archive::poster_ids(&self.doc).into_iter().map(still_name));
        let there = there.iter().filter(|name| needed.contains(*name));
        there.cloned().collect()
    }

    /// Put pictures on the board around the middle of the view, as one undo step,
    /// and select them.
    pub fn add(&mut self, pictures: Vec<Picture>) {
        let more: usize = pictures.iter().map(|p| p.bytes.len()).sum();
        if self.files.size() + more > ROOM {
            self.error =
                Some("These pictures do not fit: a board in the browser can hold 1 GB".into());
            return;
        }
        let first = self.doc.items.is_empty();
        let mut items = vec![];
        for picture in pictures {
            self.files.put(picture_name(&picture.key), picture.bytes);
            if let Some(preview) = picture.preview {
                self.files.put(preview_name(&picture.key), preview);
            }
            items.push(picture.item);
        }
        arrange::place(&mut items, self.doc.view.center);
        let next = self.doc.next;
        let ids: Vec<u64> = (next..).take(items.len()).collect();
        self.apply(Edit::Add(items));
        self.select(&ids, false);
        if first {
            self.fit();
        }
    }

    pub fn delete_selected(&mut self) {
        self.apply(Edit::Remove(self.selection.clone()));
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo(&mut self) {
        if let Some(step) = self.undo.pop() {
            let step = self.take(&step);
            self.redo.push(step);
        }
    }
    pub fn redo(&mut self) {
        if let Some(step) = self.redo.pop() {
            let step = self.take(&step);
            self.undo.push(step);
        }
    }

    /// Returns the step that leads back.
    fn take(&mut self, step: &Step) -> Step {
        let items = step.take(&self.doc.items);
        let back = Step::back(&items, &self.doc.items);
        self.doc.items = Arc::new(items);
        self.changed();
        back
    }

    fn changed(&mut self) {
        self.doc.revision += 1;
        self.doc.format = self.doc.needed_format().into();
        let selected = std::mem::take(&mut self.selection);
        let there: HashSet<u64> = self.doc.items.iter().map(|i| i.id).collect();
        let selected = selected.into_iter().filter(|id| there.contains(id));
        self.selection = selected.collect();
    }

    /// Frame whatever is selected, or everything.
    pub fn focus_selection(&mut self) {
        let chosen = self.doc.items.iter();
        let chosen = chosen.filter(|i| self.selection.contains(&i.id));
        match bounds(chosen.map(Item::outline)) {
            Some(region) => self.doc.view = View::fit(region, self.screen, 48.),
            None => self.fit(),
        }
    }
}

impl BoardSource for MemoryBoard {
    fn items(&self) -> &Arc<Vec<Item>> {
        &self.doc.items
    }
    fn view(&self) -> View {
        self.doc.view
    }
    fn set_view(&mut self, view: View) {
        self.doc.view = view;
    }
    fn background(&self) -> Option<String> {
        self.doc.background.clone()
    }
    fn selection(&self) -> &[u64] {
        &self.selection
    }
    fn select(&mut self, ids: &[u64], add: bool) {
        selection::select(&self.doc.items, &mut self.selection, ids, add);
    }
    fn toggle(&mut self, id: u64) {
        selection::toggle(&self.doc.items, &mut self.selection, id);
    }
    fn apply(&mut self, edit: Edit) {
        let before = self.doc.items.clone();
        let next = self.doc.next;
        let done = edit.apply(self.doc.items_mut(), next).and_then(|ids| {
            let made = Step::back(&before, &self.doc.items);
            made.items.iter().try_for_each(Item::valid)?;
            Ok((ids, made))
        });
        let (ids, made) = match done {
            Ok(done) => done,
            Err(e) => {
                self.doc.items = before;
                self.error = Some(format!("{e:#}"));
                return;
            }
        };
        if made.items.is_empty() && made.order.len() == before.len() {
            self.doc.items = before;
            return;
        }
        self.doc.next += ids.len() as u64;
        self.undo.push(Step::back(&self.doc.items, &before));
        if self.undo.len() > HISTORY {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.changed();
    }
    fn fit(&mut self) {
        let shown = self.doc.items.iter().filter(|i| !i.hidden);
        let region = bounds(shown.map(Item::ink_bounds));
        self.doc.view = region.map_or_else(View::new, |r| View::fit(r, self.screen, 48.));
    }
    fn focus_item(&mut self, id: u64) {
        if let Some(item) = self.doc.items.iter().find(|i| i.id == id) {
            self.doc.view = View::fit(item.outline(), self.screen, 48.);
            self.select(&[id], false);
        }
    }
    fn set_screen_size(&mut self, size: Pt) {
        self.screen = size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refdesk_core::{Change, Shape};

    fn picture(name: &str, side: u32) -> Picture {
        let img = image::RgbaImage::from_pixel(side, side, image::Rgba([255, 0, 0, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        Picture::read(name, out.into_inner()).unwrap()
    }
    fn json(board: &MemoryBoard) -> serde_json::Value {
        serde_json::to_value(&*board.doc.items).unwrap()
    }

    #[test]
    fn each_change_is_one_step_to_undo_and_to_redo() {
        let mut board = MemoryBoard::new();
        board.add(vec![picture("a.png", 4), picture("b.png", 200)]);
        assert_eq!(board.selection, [1, 2]);
        let mut seen = vec![json(&board)];
        board.apply(Edit::Change(vec![(1, Change::Move([10., 20.]))]));
        seen.push(json(&board));
        board.apply(Edit::Remove(vec![1]));
        assert_eq!(board.selection, [2]);
        seen.push(json(&board));
        // Nothing to do is no step, and neither is what is not allowed.
        board.apply(Edit::Remove(vec![99]));
        board.apply(Edit::Change(vec![(2, Change::Move([1e9, 0.]))]));
        assert_eq!(json(&board), seen[2]);

        for want in [&seen[1], &seen[0]] {
            board.undo();
            assert_eq!(json(&board), *want);
        }
        board.undo();
        assert!(board.doc.items.is_empty() && !board.can_undo());
        for want in &seen {
            board.redo();
            assert_eq!(json(&board), *want);
        }
        assert!(!board.can_redo());
        board.undo();
        board.apply(Edit::Remove(vec![2]));
        assert!(!board.can_redo());
    }

    #[test]
    fn a_note_with_no_words_is_refused_and_told() {
        let mut board = MemoryBoard::new();
        let shape = Shape::Note {
            text: String::new(),
            min_height: None,
        };
        let note = Item::new(0, shape, [0., 0., 10., 10.], "#ffffff", 10.);
        board.apply(Edit::Add(vec![note]));
        assert!(board.doc.items.is_empty() && !board.can_undo());
        assert!(board.error.take().is_some());
    }

    #[test]
    fn a_file_brings_everything_back() {
        let mut board = MemoryBoard::new();
        board.add(vec![picture("a.png", 200)]);
        assert!(board.unsaved());
        let (bytes, lost) = board.file().unwrap();
        assert_eq!(lost, 0);
        let (again, told) = MemoryBoard::open("My board.refdesk", bytes).unwrap();
        assert_eq!((again.name.as_str(), told.len()), ("My board", 0));
        assert_eq!(json(&again), json(&board));
        assert_eq!(again.files.names(), board.files.names());
        assert_eq!(again.needed(&again.files.names()), again.files.names());
        assert!(!again.unsaved());
        assert!(MemoryBoard::open("x.refdesk", b"no board".to_vec()).is_err());
    }

    /// The file in `test` was written by the desktop program, from a board with
    /// fields and an item that it does not know.
    #[test]
    fn the_desktop_and_the_page_open_each_others_files_and_lose_nothing() {
        use refdesk_engine::board::Board;
        let bytes = include_bytes!("../test/desktop.refdesk").to_vec();
        let whole = |doc: &Document| serde_json::to_value(doc).unwrap();
        let (mut page, told) = MemoryBoard::open("desktop.refdesk", bytes).unwrap();
        assert_eq!(told.len(), 1, "one item is not shown: {told:?}");
        assert_eq!(whole(&page.doc)["mood"]["from"], "a newer Refdesk");
        page.apply(Edit::Change(vec![(1, Change::Move([0.1, 0.2]))]));
        page.add(vec![picture("red.png", 200)]);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("page.refdesk");
        std::fs::write(&path, page.file().unwrap().0).unwrap();
        let mut desktop = Board::open(path.clone()).unwrap();
        assert_eq!((desktop.lost, desktop.newer), (0, 0));
        assert_eq!(whole(&desktop.doc), whole(&page.doc));
        for (kind, key) in archive::files_of_board(&page.doc) {
            let theirs = desktop.storage.bytes(kind, &key).unwrap();
            assert_eq!(theirs, page.files.bytes(kind, &key).unwrap());
            assert_eq!(desktop.storage.thumb(&key), page.files.thumb(&key));
        }

        desktop.apply_edit(Edit::Remove(vec![2])).unwrap();
        desktop.checkpoint().unwrap();
        let after = whole(&desktop.doc);
        drop(desktop);
        let bytes = std::fs::read(&path).unwrap();
        let (again, _) = MemoryBoard::open("page.refdesk", bytes).unwrap();
        assert_eq!(whole(&again.doc), after);
        assert_eq!(again.files.names(), page.files.names());
    }

    /// Of four pictures one was deleted and is still in the desktop's file, the file
    /// of another is lost, and one is damaged.
    #[test]
    fn a_board_with_lost_pictures_goes_to_the_page_and_back() {
        use refdesk_engine::{archive::create, assets::import_bytes, board::Board};
        let dir = tempfile::tempdir().unwrap();
        let whole = dir.path().join("whole.refdesk");
        let new = Board::open(dir.path().join("new")).unwrap();
        create(&whole, &new).unwrap();
        let mut desktop = Board::open(whole.clone()).unwrap();
        let mut keys = vec![];
        for side in [150, 160, 170, 180] {
            let Picture { bytes, .. } = picture("a.png", side);
            let items = import_bytes(&desktop.storage, "a.png", &bytes, None).unwrap();
            keys.push(items[0].asset().unwrap().1.to_owned());
            desktop.add_new(items, None).unwrap();
        }
        let ids: Vec<u64> = desktop.doc.items.iter().map(|i| i.id).collect();
        desktop.apply_edit(Edit::Remove(vec![ids[1]])).unwrap();
        let (doc, kept) = (desktop.doc.clone(), &keys[0]);
        let original = desktop.storage.bytes(AssetKind::Image, kept).unwrap();

        let old = Index::parse(std::fs::File::open(&whole).unwrap()).unwrap();
        assert!(old.images.contains(&keys[1]), "only the last save drops it");
        let mut w = archive::start(Cursor::new(vec![])).unwrap();
        for key in [&keys[0], &keys[1], &keys[3]] {
            archive::copy_file(&mut w, &old, AssetKind::Image, key).unwrap();
        }
        let data = serde_json::to_vec(&doc).unwrap();
        archive::add_tail(&mut w, &doc, &data, b"", 0).unwrap();
        let mut bytes = w.finish().unwrap().into_inner();
        let magic = [b"images/", keys[3].as_bytes(), b"\x89PNG"].concat();
        let at = bytes.windows(magic.len()).position(|w| w == magic).unwrap();
        bytes[at + magic.len()] ^= 1;

        let (mut page, told) = MemoryBoard::open("a.refdesk", bytes).unwrap();
        assert_eq!(told, ["a.refdesk: 2 damaged items could not be read."]);
        // The damaged one keeps its place on the board, the lost one has none.
        let there: Vec<u64> = page.doc.items.iter().map(|i| i.id).collect();
        assert_eq!(there, [ids[0], ids[3]]);
        page.apply(Edit::Change(vec![(ids[0], Change::Move([5., 5.]))]));
        let (bytes, lost) = page.file().unwrap();
        assert_eq!(lost, 1);
        assert_eq!(page.doc.items.len(), 2, "still on the page");

        let back = dir.path().join("back.refdesk");
        std::fs::write(&back, bytes).unwrap();
        let back = Board::open(back).unwrap();
        assert_eq!((back.lost, back.newer), (0, 0));
        assert_eq!(back.doc.items[..], page.doc.items[..1]);
        assert_eq!(archive::files_of_board(&back.doc).len(), 1);
        let bytes = back.storage.bytes(AssetKind::Image, kept).unwrap();
        assert_eq!(bytes, original);
        for key in &keys[1..] {
            assert!(!back.storage.has(AssetKind::Image, key));
        }
    }

    #[test]
    fn what_is_no_picture_is_refused() {
        assert!(Picture::read("a.pdf", b"%PDF-1.4".to_vec()).is_err());
        assert!(Picture::read("a.png", b"\x89PNG broken".to_vec()).is_err());
    }
}
