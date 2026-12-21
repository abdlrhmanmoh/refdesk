//! Stored ZIP64 container. Immutable asset entries come first. The four mutable
//! entries at the end can be replaced on an atomic copy-on-write clone.
use crate::{
    assets,
    board::{Board, Document, Shape},
    platform::{self, Stamp, stamp},
    render,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufReader, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use tempfile::{NamedTempFile, TempDir};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

#[cfg(test)]
mod tests;

const TAIL: [&str; 4] = [
    "manifest.json",
    "board.json",
    "sketches/paths.json",
    "preview.png",
];
const MIME: &[u8] = b"application/x-refdesk";
const MAX_IMAGE: u64 = 64 << 20;
const MAX_DOC: u64 = 128 << 20;
type Reader = ZipArchive<BufReader<File>>;
type Writer<'a> = ZipWriter<&'a mut File>;

#[derive(Clone)]
pub enum Storage {
    Folder(PathBuf),
    Packed(Arc<Package>),
}
impl Storage {
    pub fn path(&self) -> &Path {
        match self {
            Self::Folder(dir) => dir,
            Self::Packed(p) => &p.path,
        }
    }
    /// Only fresh imports are staged here. Existing members are never unpacked.
    pub fn staging(&self) -> &Path {
        match self {
            Self::Folder(dir) => dir,
            Self::Packed(p) => p.stage.path(),
        }
    }
    pub fn image(&self, key: &str) -> Result<Vec<u8>> {
        ensure!(assets::valid_asset(key), "invalid asset name");
        if let Self::Packed(p) = self {
            let s = p.index();
            if s.images.contains(key) {
                return s.read(&format!("images/{key}"), MAX_IMAGE);
            }
        }
        let path = self.staging().join("images").join(key);
        ensure!(path.symlink_metadata()?.is_file(), "not a regular image");
        assets::read(&path)
    }
    pub fn thumb(&self, key: &str) -> Option<Vec<u8>> {
        if !assets::valid_asset(key) {
            return None;
        }
        if let Self::Packed(p) = self {
            let s = p.index();
            if s.images.contains(key) {
                return s.read(&format!("thumbnails/{key}.png"), 2 << 20).ok();
            }
        }
        let path = self.staging().join(".previews").join(format!("{key}.png"));
        if path.symlink_metadata().ok()?.is_file() {
            assets::read(&path).ok()
        } else {
            None
        }
    }
}

fn keys(doc: &Document) -> HashSet<String> {
    doc.items
        .iter()
        .filter_map(|i| match &i.shape {
            Shape::Image { asset, .. } => Some(asset.clone()),
            _ => None,
        })
        .collect()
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
struct Index {
    reader: Mutex<Reader>,
    stamp: Stamp,
    images: HashSet<String>,
    tail: u64,
    document: Vec<u8>,
    preview_revision: u64,
}
impl Index {
    fn parse(f: File) -> Result<Self> {
        let stamp = stamp(&f.metadata()?);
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
                    assets::valid_asset(k) && f.size() <= MAX_IMAGE,
                    "unsafe image member"
                );
                images.insert(k.to_owned());
            } else if let Some(k) = name
                .strip_prefix("thumbnails/")
                .and_then(|s| s.strip_suffix(".png"))
            {
                ensure!(
                    assets::valid_asset(k) && f.size() <= (2 << 20),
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
            info["format"] == "refdesk-zip/1",
            "unsupported Refdesk container version"
        );
        let document = member(&mut zip, TAIL[1], MAX_DOC)?;
        Ok(Self {
            reader: Mutex::new(zip),
            stamp,
            images,
            tail,
            document,
            preview_revision: info["preview_revision"].as_u64().unwrap_or(u64::MAX),
        })
    }
    fn read(&self, name: &str, limit: u64) -> Result<Vec<u8>> {
        member(&mut self.reader.lock().unwrap(), name, limit)
    }
}
fn put(w: &mut Writer<'_>, name: &str, data: &[u8]) -> Result<()> {
    w.start_file(
        name,
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .unix_permissions(0o644),
    )?;
    w.write_all(data)?;
    Ok(())
}
fn add_image(w: &mut Writer<'_>, src: &Storage, key: &str) -> Result<()> {
    let original = src.image(key).with_context(|| format!("reading {key}"))?;
    put(w, &format!("images/{key}"), &original)?;
    let thumbnail = match src.thumb(key) {
        Some(t) => t,
        None => assets::thumbnail(&original)?,
    };
    put(w, &format!("thumbnails/{key}.png"), &thumbnail)
}
fn tail(
    w: &mut Writer<'_>,
    doc: &Document,
    data: &[u8],
    png: &[u8],
    preview_revision: u64,
) -> Result<()> {
    ensure!(data.len() as u64 <= MAX_DOC, "board.json exceeds 128 MiB");
    let info = json!({"format":"refdesk-zip/1","document":"board.json","revision":doc.revision,"preview":"preview.png","preview_revision":preview_revision,"images":"images/","thumbnails":"thumbnails/","sketch_index":"sketches/paths.json"});
    let paths = doc
        .items
        .iter()
        .filter(|i| {
            matches!(
                i.shape,
                Shape::Stroke { .. } | Shape::Rect | Shape::Arrow { .. }
            )
        })
        .collect::<Vec<_>>();
    put(w, TAIL[0], &serde_json::to_vec_pretty(&info)?)?;
    put(w, TAIL[1], data)?;
    put(w, TAIL[2], &serde_json::to_vec(&paths)?)?;
    put(w, TAIL[3], png)
}
fn preview(src: &Storage, doc: &Document) -> Result<Vec<u8>> {
    let mut b = Board::from_document(src.clone(), doc.clone());
    let size = [896., 600.];
    let v = b
        .area()
        .map(|r| crate::board::View::fit(r, size, 20.))
        .unwrap_or_else(crate::board::View::new);
    render::snapshot(&mut b, size, v)
}
fn complete(
    path: &Path,
    src: &Storage,
    doc: &Document,
    assets: &HashSet<String>,
    png: &[u8],
) -> Result<NamedTempFile> {
    let mut out = platform::temp_beside(path)?;
    let mut w = ZipWriter::new(out.as_file_mut());
    put(&mut w, "mimetype", MIME)?;
    let mut sorted = assets.iter().collect::<Vec<_>>();
    sorted.sort_unstable();
    for key in sorted {
        add_image(&mut w, src, key)?
    }
    tail(&mut w, doc, &serde_json::to_vec(doc)?, png, doc.revision)?;
    w.finish()?;
    out.as_file().sync_all()?;
    Ok(out)
}
pub fn create(path: &Path, src: &Board) -> Result<()> {
    ensure!(!path.try_exists()?, "destination already exists");
    let png = preview(&src.storage, &src.doc)?;
    let out = complete(path, &src.storage, &src.doc, &keys(&src.doc), &png)?;
    Index::parse(out.reopen()?)?;
    out.persist_noclobber(path)?;
    platform::sync_parent(path);
    Ok(())
}

pub struct Package {
    path: PathBuf,
    stage: TempDir,
    current: Mutex<Arc<Index>>,
    maintenance: AtomicBool,
    dirty: AtomicBool,
}
impl Package {
    pub fn open(path: PathBuf) -> Result<(Storage, Document)> {
        let index = Index::parse(File::open(&path)?)?;
        let doc: Document = serde_json::from_slice(&index.document)?;
        let live = keys(&doc);
        ensure!(
            live.is_subset(&index.images),
            "archive missing one or more image members"
        );
        let dirty = live.len() != index.images.len() || doc.revision != index.preview_revision;
        let stage = tempfile::Builder::new()
            .prefix("refdesk-import-")
            .tempdir()?;
        fs::create_dir(stage.path().join("images"))?;
        Ok((
            Storage::Packed(Arc::new(Self {
                path,
                stage,
                current: Mutex::new(Arc::new(index)),
                maintenance: AtomicBool::new(false),
                dirty: AtomicBool::new(dirty),
            })),
            doc,
        ))
    }
    fn index(&self) -> Arc<Index> {
        self.current.lock().unwrap().clone()
    }
    fn unchanged(&self, old: &Index) -> Result<()> {
        ensure!(
            stamp(&fs::metadata(&self.path)?) == old.stamp,
            "Project changed outside Refdesk; use Save As instead"
        );
        Ok(())
    }
    fn publish(&self, old: &Arc<Index>, out: NamedTempFile) -> Result<bool> {
        out.as_file()
            .set_permissions(fs::metadata(&self.path)?.permissions())?;
        let next = Index::parse(out.reopen()?)?;
        let mut current = self.current.lock().unwrap();
        if !Arc::ptr_eq(old, &current) {
            return Ok(false);
        }
        self.unchanged(old)?;
        platform::replace(out, &self.path)?;
        *current = Arc::new(next);
        Ok(true)
    }
    /// Cloning leaves the immutable image prefix shared where supported.
    fn update(
        &self,
        old: &Index,
        src: &Storage,
        doc: &Document,
        data: &[u8],
        png: Option<&[u8]>,
    ) -> Result<NamedTempFile> {
        self.unchanged(old)?;
        let mut out = platform::clone_beside(&self.path)?;
        let mut truncate = out.as_file().try_clone()?;
        let mut w = ZipWriter::new_append(out.as_file_mut())?;
        for _ in TAIL {
            w.abort_file()?;
        }
        ensure!(
            truncate.stream_position()? == old.tail,
            "unexpected archive layout"
        );
        truncate.set_len(old.tail)?;
        for k in keys(doc).difference(&old.images) {
            add_image(&mut w, src, k)?;
        }
        match png {
            Some(p) => tail(&mut w, doc, data, p, doc.revision)?,
            None => tail(
                &mut w,
                doc,
                data,
                &old.read(TAIL[3], 8 << 20)?,
                old.preview_revision,
            )?,
        }
        w.finish()?;
        out.as_file().sync_all()?;
        Ok(out)
    }
    pub fn save(&self, src: &Storage, doc: &Document, refresh: bool) -> Result<()> {
        let data = serde_json::to_vec(doc)?;
        loop {
            let old = self.index();
            let changed = old.document != data;
            let needs_preview = doc.revision != old.preview_revision;
            if !changed && !(refresh && needs_preview) {
                return Ok(());
            }
            let png = if refresh && needs_preview {
                Some(preview(src, doc)?)
            } else {
                None
            };
            let out = match self.update(&old, src, doc, &data, png.as_deref()) {
                Ok(out) => out,
                // Idle compaction can finish while a foreground edit is being prepared.
                Err(_) if !Arc::ptr_eq(&old, &self.index()) => continue,
                Err(e) => return Err(e),
            };
            if self.publish(&old, out)? {
                let live = keys(doc);
                for k in live.difference(&old.images) {
                    let _ = fs::remove_file(self.stage.path().join("images").join(k));
                    let _ = fs::remove_file(
                        self.stage.path().join(".previews").join(format!("{k}.png")),
                    );
                }
                self.dirty.store(true, Ordering::Release);
                return Ok(());
            }
        }
    }
    /// Work on a generation snapshot. A newer foreground save always wins.
    pub fn idle(self: &Arc<Self>, b: &Board) {
        if self.maintenance.load(Ordering::Acquire) || !self.dirty.swap(false, Ordering::AcqRel) {
            return;
        }
        let old = self.index();
        let mut keep = keys(&b.doc);
        b.keep_history_assets(&mut keep);
        let compact = keep.len() < old.images.len();
        if !compact && old.preview_revision == b.doc.revision {
            return;
        }
        if serde_json::to_vec(&b.doc).ok().as_deref() != Some(old.document.as_slice()) {
            self.dirty.store(true, Ordering::Release);
            return;
        }
        self.maintenance.store(true, Ordering::Release);
        let p = self.clone();
        let src = b.storage.clone();
        let doc = b.doc.clone();
        thread::spawn(move || {
            let run = || -> Result<()> {
                let png = preview(&src, &doc)?;
                if !Arc::ptr_eq(&old, &p.index()) {
                    return Ok(());
                }
                let out = if compact {
                    complete(&p.path, &src, &doc, &keep, &png)?
                } else {
                    p.update(&old, &src, &doc, &old.document, Some(&png))?
                };
                p.publish(&old, out)?;
                Ok(())
            };
            if let Err(e) = run() {
                eprintln!("Refdesk background preview/compaction: {e:#}")
            }
            p.maintenance.store(false, Ordering::Release);
        });
    }
}
