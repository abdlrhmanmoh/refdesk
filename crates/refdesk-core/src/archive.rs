//! Stored ZIP64 layout and bounded reads, also used by the editor's writer.
use crate::{AssetKind, Item, MAX_IMAGE, View, document::Document, valid_asset};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashSet,
    fs::{File, Metadata},
    io::{BufReader, Read},
    path::Path,
    sync::{Arc, Mutex},
};
use zip::{CompressionMethod, ZipArchive};

pub const TAIL: [&str; 4] = [
    "manifest.json",
    "board.json",
    "sketches/paths.json",
    "preview.png",
];
pub const MIME: &[u8] = b"application/x-refdesk";
pub const FORMAT: &str = "refdesk-zip/1";
const MAX_THUMB: u64 = 2 << 20;
pub const MAX_DOC: u64 = 128 << 20;
type Reader = ZipArchive<BufReader<File>>;

/// A read-only snapshot. Image bytes are read on demand from the same open file,
/// even if the editor replaces the project while a background load is running.
pub struct PackedBoard {
    pub items: Vec<Item>,
    pub view: View,
    pub revision: u64,
    index: Index,
}

impl PackedBoard {
    pub fn open(path: &Path) -> Result<Self> {
        let (mut index, doc) = Index::open(path)?;
        // Only the editor needs the original JSON for change detection.
        index.document = Vec::new();
        Ok(Self {
            items: Arc::unwrap_or_clone(doc.items),
            view: doc.view,
            revision: doc.revision,
            index,
        })
    }

    pub fn image(&self, key: &str) -> Result<Vec<u8>> {
        self.index.image(key)
    }

    pub fn thumb(&self, key: &str) -> Option<Vec<u8>> {
        self.index.thumb(key)
    }
}

fn image_keys(doc: &Document) -> impl Iterator<Item = &str> {
    doc.items
        .iter()
        .flat_map(|i| i.assets())
        .filter(|(kind, _)| *kind == AssetKind::Image)
        .map(|(_, key)| key)
}

pub fn keys(doc: &Document) -> HashSet<String> {
    image_keys(doc).map(str::to_owned).collect()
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
    pub reader: Mutex<Reader>,
    pub metadata: Metadata,
    pub images: HashSet<String>,
    pub tail: u64,
    pub document: Vec<u8>,
    pub preview_revision: u64,
}
impl Index {
    pub fn open(path: &Path) -> Result<(Self, Document)> {
        let index = Self::parse(File::open(path)?)?;
        let doc: Document = serde_json::from_slice(&index.document)?;
        doc.validate()?;
        ensure!(
            image_keys(&doc).all(|key| index.images.contains(key)),
            "archive missing one or more image members"
        );
        Ok((index, doc))
    }

    /// Check the container without deserializing a document just written by the editor.
    pub fn parse(f: File) -> Result<Self> {
        let metadata = f.metadata()?;
        let mut zip = ZipArchive::new(BufReader::new(f)).context("Not a readable Refdesk ZIP")?;
        ensure!(
            zip.len() >= 5
                && zip.len() <= 1_000_005
                && !zip.has_duplicate_names()
                && zip.offset() == 0,
            "invalid or duplicate ZIP members"
        );
        let first = zip.len() - TAIL.len();
        let mut images = HashSet::new();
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
        ensure!(
            info["format"] == FORMAT,
            "unsupported Refdesk container version"
        );
        let document = member(&mut zip, TAIL[1], MAX_DOC)?;
        Ok(Self {
            reader: Mutex::new(zip),
            metadata,
            images,
            tail,
            document,
            preview_revision: info["preview_revision"].as_u64().unwrap_or(u64::MAX),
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

    pub fn read(&self, name: &str, limit: u64) -> Result<Vec<u8>> {
        member(&mut self.reader.lock().unwrap(), name, limit)
    }
}
