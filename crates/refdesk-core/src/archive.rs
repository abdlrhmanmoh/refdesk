//! Stored ZIP64 layout and bounded reads, also used by the editor's writer.
use crate::{
    AssetKind, Assets, Item, MAX_IMAGE, View,
    document::{Comment, Document, Lost, TOO_MUCH, V2},
    json::board_fits,
    valid_asset,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashSet,
    fs::{File, Metadata},
    io::{BufReader, Cursor, Read, Seek},
    path::Path,
    sync::{Arc, Mutex},
};
use zip::{CompressionMethod, ZipArchive};

mod listing;
mod write;
pub use listing::Listing;
pub use write::*;

pub const TAIL: [&str; 4] = [
    "manifest.json",
    "board.json",
    "sketches/paths.json",
    "preview.png",
];
pub const MIME: &[u8] = b"application/x-refdesk";
pub const FORMAT: &str = "refdesk-zip/1";
/// Adds `videos/`, `models/` and `posters/<id>.png`. Holds `refdesk/2` boards.
pub const FORMAT_2: &str = "refdesk-zip/2";
pub const CLOSED: &str = "the board's file cannot be read any more";
pub const MAX_THUMB: u64 = 2 << 20;
/// Largest video or model file.
pub const MAX_MEDIA: u64 = 256 << 20;
pub const MAX_POSTER: u64 = 16 << 20;
pub const MAX_DOC: u64 = 128 << 20;
/// The most that is read to learn what is in an archive. A list of a million
/// files is less, and the names in it take several times as much memory.
const MAX_LIST: u64 = 128 << 20;
/// Where an archive is read from: a file, or memory on the web, which has none.
pub trait Source: Read + Seek + Send {}
impl<T: Read + Seek + Send> Source for T {}
pub type Reader = ZipArchive<Box<dyn Source>>;

/// A read-only snapshot. Image bytes are read on demand from the same open file,
/// even if the editor replaces the project while a background load is running.
pub struct PackedBoard {
    pub items: Vec<Item>,
    pub view: View,
    pub revision: u64,
    pub comments: Arc<Vec<Comment>>,
    pub background: Option<String>,
    /// What `open_loose` left out or replaced: damage, and what a newer version
    /// wrote and this one cannot keep.
    pub lost: usize,
    pub newer: usize,
    index: Index,
}

impl PackedBoard {
    pub fn open(path: &Path) -> Result<Self> {
        let (index, doc) = Index::open(path)?;
        Ok(Self::new(index, doc, Lost::default()))
    }

    /// Opens a damaged board, leaving out what cannot be read.
    pub fn open_loose(path: &Path) -> Result<Self> {
        let (index, doc, lost) = Index::open_loose(path)?;
        Ok(Self::new(index, doc, lost))
    }

    fn new(mut index: Index, doc: Document, lost: Lost) -> Self {
        // Only the editor needs the original JSON for change detection.
        index.document = Vec::new();
        Self {
            items: Arc::unwrap_or_clone(doc.items),
            view: doc.view,
            revision: doc.revision,
            comments: doc.comments,
            background: doc.background,
            lost: lost.damaged,
            newer: lost.newer,
            index,
        }
    }

    pub fn image(&self, key: &str) -> Result<Vec<u8>> {
        self.index.image(key)
    }

    pub fn thumb(&self, key: &str) -> Option<Vec<u8>> {
        self.index.thumb(key)
    }
}

impl Assets for PackedBoard {
    fn bytes(&self, kind: AssetKind, key: &str) -> Result<Vec<u8>> {
        self.index.bytes(kind, key)
    }
    fn thumb(&self, key: &str) -> Option<Vec<u8>> {
        self.index.thumb(key)
    }
    fn poster(&self, item: &Item, _side: u32) -> Option<Vec<u8>> {
        self.index.poster(item.id)
    }
}

/// Every image the board needs, including originals behind cut-outs.
pub fn keys(doc: &Document) -> HashSet<String> {
    doc.items
        .iter()
        .flat_map(|i| i.assets())
        .filter(|(kind, _)| *kind == AssetKind::Image)
        .map(|(_, key)| key.to_owned())
        .collect()
}

/// Drops references to files the archive does not have. A missing main file is
/// an error, or with `loose` costs the item. A missing original behind a cut-out
/// is only needed for touching it up again, so only the reference goes. Returns
/// how many of either were dropped.
fn check_members(index: &Index, doc: &mut Document, loose: bool) -> Result<usize> {
    let present = |item: &Item| {
        item.asset()
            .is_none_or(|(kind, key)| index.members(kind).contains(key))
    };
    let lost = doc.items.iter().filter(|&i| !present(i)).count();
    if lost > 0 {
        ensure!(
            loose,
            "archive missing one or more image, video or model members"
        );
        ensure!(
            lost < doc.items.len() - doc.unknown_items(),
            "This board is damaged and nothing on it could be read"
        );
        doc.retain_items(present);
    }
    let orphan = |item: &Item| {
        item.picture()
            .and_then(|p| p.cut.as_deref())
            .is_some_and(|cut| !index.images.contains(cut))
    };
    let mut orphans = 0;
    if doc.items.iter().any(orphan) {
        for item in doc.items_mut() {
            if orphan(item)
                && let Some(p) = item.picture_mut()
            {
                p.cut = None;
                orphans += 1;
            }
        }
    }
    Ok(lost + orphans)
}

fn member(zip: &mut Reader, name: &str, limit: u64) -> Result<Vec<u8>> {
    let mut z = zip
        .by_name(name)
        .with_context(|| format!("missing {name}"))?;
    ensure!(
        z.size() <= limit && z.is_file(),
        "invalid size or type for {name}"
    );
    let mut data = Vec::with_capacity(z.size() as usize);
    (&mut z).take(limit + 1).read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 == z.size() && crc32fast::hash(&data) == z.crc32(),
        "damaged {name}"
    );
    Ok(data)
}

/// Archive metadata retained by the editor for incremental saves.
pub struct Index {
    /// `None` when the file had to be let go of and did not come back.
    pub reader: Mutex<Option<Reader>>,
    /// Of the file as it was opened. None when it was read from memory.
    pub metadata: Option<Metadata>,
    pub images: HashSet<String>,
    pub tail: u64,
    pub document: Vec<u8>,
    pub preview_revision: u64,
    pub videos: HashSet<String>,
    pub models: HashSet<String>,
    /// Item ids with a stored still.
    pub posters: HashSet<u64>,
    /// The container is `refdesk-zip/2`.
    pub version_2: bool,
}
impl Index {
    pub fn open(path: &Path) -> Result<(Self, Document)> {
        let index = Self::parse(File::open(path)?)?;
        ensure!(board_fits(&index.document), TOO_MUCH);
        let mut doc: Document = serde_json::from_slice(&index.document)?;
        doc.validate()?;
        index.check_version(&doc)?;
        check_members(&index, &mut doc, false)?;
        Ok((index, doc))
    }

    /// The container has to be sound; what is in it may be damaged or missing
    /// its files. Also returns how much was left out, as `parse_loose` counts.
    pub fn open_loose(path: &Path) -> Result<(Self, Document, Lost)> {
        Self::parse(File::open(path)?)?.loose()
    }

    /// The same for a file that is in memory.
    pub fn read_loose(bytes: Vec<u8>) -> Result<(Self, Document, Lost)> {
        Self::scan(Self::reader_of(Cursor::new(bytes))?, None)?.loose()
    }

    fn loose(self) -> Result<(Self, Document, Lost)> {
        let (mut doc, mut lost) = Document::parse_loose(&self.document)?;
        self.check_version(&doc)?;
        lost.damaged += check_members(&self, &mut doc, true)?;
        Ok((self, doc, lost))
    }

    fn check_version(&self, doc: &Document) -> Result<()> {
        ensure!(
            !self.version_2 || doc.format == V2,
            "a refdesk-zip/2 project holds a refdesk/2 board"
        );
        Ok(())
    }

    /// Files of one kind stored in the archive.
    pub fn members(&self, kind: AssetKind) -> &HashSet<String> {
        match kind {
            AssetKind::Image => &self.images,
            AssetKind::Video => &self.videos,
            AssetKind::Model => &self.models,
        }
    }

    pub fn reader(f: File) -> Result<Reader> {
        Self::reader_of(BufReader::new(f))
    }
    fn reader_of(source: impl Source + 'static) -> Result<Reader> {
        let (source, list) = Listing::new(source, MAX_LIST);
        let zip = ZipArchive::new(Box::new(source) as Box<dyn Source>)
            .context("Not a readable Refdesk ZIP")?;
        list.done();
        Ok(zip)
    }

    /// Check the container without deserializing a document just written by the editor.
    pub fn parse(f: File) -> Result<Self> {
        let metadata = f.metadata()?;
        Self::scan(Self::reader(f)?, Some(metadata))
    }

    fn scan(mut zip: Reader, metadata: Option<Metadata>) -> Result<Self> {
        ensure!(
            zip.len() >= 5
                && zip.len() <= 1_000_005
                && !zip.has_duplicate_names()
                && zip.offset() == 0,
            "invalid or duplicate ZIP members"
        );
        let first = zip.len() - TAIL.len();
        let mut images = HashSet::new();
        let mut videos = HashSet::new();
        let mut models = HashSet::new();
        let mut posters = HashSet::new();
        let mut tail = 0;
        let mut end = 0;
        for i in 0..zip.len() {
            let f = zip.by_index_data(i)?;
            let name = f.name()?;
            ensure!(
                f.is_file()
                    && !f.encrypted()
                    && f.compression() == CompressionMethod::Stored
                    && f.compressed_size() == f.size(),
                "only regular, unencrypted Stored members supported"
            );
            ensure!(f.header_start() >= end, "invalid member order");
            end = f
                .header_start()
                .checked_add(30 + f.name_raw().len() as u64)
                .and_then(|n| n.checked_add(f.size()))
                .context("invalid ZIP offsets")?;
            ensure!(end <= zip.central_directory_start(), "invalid ZIP extent");
            if i == 0 {
                ensure!(name == "mimetype", "missing Refdesk type");
            } else if i >= first {
                ensure!(
                    name == TAIL[i - first] && f.size() <= MAX_DOC,
                    "unexpected metadata {name}"
                );
                if i == first {
                    tail = f.header_start();
                }
            } else if let Some(k) = name.strip_prefix("images/") {
                ensure!(
                    valid_asset(k) && f.size() <= MAX_IMAGE,
                    "unsafe image member"
                );
                images.insert(k.to_owned());
            } else if let Some(k) = name.strip_prefix("videos/") {
                ensure!(
                    AssetKind::Video.valid(k) && f.size() <= MAX_MEDIA,
                    "unsafe video member"
                );
                videos.insert(k.to_owned());
            } else if let Some(k) = name.strip_prefix("models/") {
                ensure!(
                    AssetKind::Model.valid(k) && f.size() <= MAX_MEDIA,
                    "unsafe model member"
                );
                models.insert(k.to_owned());
            } else if let Some(id) = name
                .strip_prefix("posters/")
                .and_then(|s| s.strip_suffix(".png"))
            {
                // Only the canonical spelling, so that the id finds it again.
                let id = id
                    .parse::<u64>()
                    .ok()
                    .filter(|n| n.to_string() == id && f.size() <= MAX_POSTER)
                    .context("unsafe poster member")?;
                posters.insert(id);
            } else if let Some(k) = name
                .strip_prefix("thumbnails/")
                .and_then(|s| s.strip_suffix(".png"))
            {
                ensure!(
                    valid_asset(k) && f.size() <= MAX_THUMB,
                    "unsafe thumbnail member"
                );
            } else {
                bail!("unexpected ZIP member {name}")
            }
        }
        ensure!(
            member(&mut zip, "mimetype", 128)? == MIME,
            "wrong document type"
        );
        let info: serde_json::Value = serde_json::from_slice(&member(&mut zip, TAIL[0], 65536)?)?;
        let version_2 = info["format"] == FORMAT_2;
        ensure!(
            version_2 || info["format"] == FORMAT,
            "unsupported Refdesk container version"
        );
        ensure!(
            version_2 || (videos.is_empty() && models.is_empty() && posters.is_empty()),
            "videos and models need a refdesk-zip/2 project"
        );
        let document = member(&mut zip, TAIL[1], MAX_DOC)?;
        Ok(Self {
            reader: Mutex::new(Some(zip)),
            metadata,
            images,
            tail,
            document,
            preview_revision: info["preview_revision"].as_u64().unwrap_or(u64::MAX),
            videos,
            models,
            posters,
            version_2,
        })
    }
    pub fn image(&self, key: &str) -> Result<Vec<u8>> {
        ensure!(self.images.contains(key), "unknown image");
        self.read(&format!("images/{key}"), MAX_IMAGE)
    }

    pub fn thumb(&self, key: &str) -> Option<Vec<u8>> {
        if !self.images.contains(key) {
            return None;
        }
        self.read(&format!("thumbnails/{key}.png"), MAX_THUMB).ok()
    }

    /// The original file behind an item.
    pub fn bytes(&self, kind: AssetKind, key: &str) -> Result<Vec<u8>> {
        ensure!(self.members(kind).contains(key), "unknown file");
        let limit = match kind {
            AssetKind::Image => MAX_IMAGE,
            _ => MAX_MEDIA,
        };
        self.read(&format!("{}{key}", kind.folder()), limit)
    }

    pub fn poster(&self, id: u64) -> Option<Vec<u8>> {
        if !self.posters.contains(&id) {
            return None;
        }
        self.read(&format!("posters/{id}.png"), MAX_POSTER).ok()
    }

    pub fn read(&self, name: &str, limit: u64) -> Result<Vec<u8>> {
        let mut reader = self.reader.lock().unwrap();
        member(reader.as_mut().context(CLOSED)?, name, limit)
    }
}
