//! Where a board's files live, and the writer of the stored ZIP64 container.
//! Immutable asset entries come first. The four mutable entries at the end can
//! be replaced on an atomic copy-on-write clone.
//!
//! A board is written as `refdesk-zip/1` unless its document needs version 2,
//! so that older editors keep opening it.
use crate::{
    assets,
    board::Board,
    platform::{self, Stamp, stamp},
    versions::Versions,
};
use anyhow::{Context, Result, ensure};
use refdesk_core::{
    AssetKind, Assets, BG, Extra, Item, View,
    archive::{FORMAT, FORMAT_2, Index, MAX_DOC, MAX_MEDIA, MAX_POSTER, MIME, TAIL},
    document::{Document, Lost, V2},
};
use serde_json::json;
use std::{
    collections::{BTreeSet, HashSet},
    fs::{self, File},
    io::{Seek, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::{NamedTempFile, TempDir};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

#[cfg(test)]
mod tests;

type Writer<'a> = ZipWriter<&'a mut File>;
/// Files a board refers to, sorted so that the same board packs the same way.
pub type Files = BTreeSet<(AssetKind, String)>;

/// Every file the items need, including originals behind cut-outs.
pub fn files_of<'a>(items: impl IntoIterator<Item = &'a Item>) -> Files {
    items
        .into_iter()
        .flat_map(Item::assets)
        .map(|(kind, key)| (kind, key.to_owned()))
        .collect()
}

/// Every file of a board: what its items need, and what a newer version's fields
/// name. Which of the latter are really files is not known, so they may be
/// missing.
pub fn files_of_board(doc: &Document) -> Files {
    let mut files = files_of(doc.items.iter());
    let named = doc.extras().flat_map(Extra::files);
    files.extend(named.map(|(kind, key)| (kind, key.to_owned())));
    files
}

/// An open project's files. Cloning is cheap and clones may be used by workers.
#[derive(Clone)]
pub enum Storage {
    /// The folder, what `board.json` was when last seen, and whether the board
    /// was opened read-only.
    Folder(PathBuf, Arc<Mutex<Option<Stamp>>>, bool),
    Packed(Arc<Package>),
}

fn limit(kind: AssetKind) -> u64 {
    match kind {
        AssetKind::Image => refdesk_core::MAX_IMAGE,
        _ => MAX_MEDIA,
    }
}

/// A name no other import will pick: time, a counter and the type.
fn fresh_key(ext: &str) -> Result<String> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    Ok(format!("{time}-{n}.{ext}"))
}

fn poster_name(id: u64) -> String {
    format!("{id}.png")
}

impl Storage {
    pub fn path(&self) -> &Path {
        match self {
            Self::Folder(dir, ..) => dir,
            Self::Packed(p) => &p.path,
        }
    }
    /// Only fresh imports are staged here. Existing members are never unpacked.
    pub fn staging(&self) -> &Path {
        match self {
            Self::Folder(dir, ..) => dir,
            Self::Packed(p) => p.stage.path(),
        }
    }
    /// A packed board stages files outside the project, a folder inside it.
    fn writable(&self) -> Result<()> {
        ensure!(
            !matches!(self, Self::Folder(.., true)),
            "This board was opened read-only"
        );
        Ok(())
    }
    fn file(&self, kind: AssetKind, key: &str) -> PathBuf {
        self.staging().join(kind.folder()).join(key)
    }
    fn poster_file(&self, id: u64) -> PathBuf {
        self.staging().join("posters").join(poster_name(id))
    }
    pub(crate) fn preview_file(&self, key: &str) -> PathBuf {
        self.staging().join(".previews").join(format!("{key}.png"))
    }
    fn staged(&self, kind: AssetKind, key: &str) -> Result<Vec<u8>> {
        let path = self.file(kind, key);
        ensure!(path.symlink_metadata()?.is_file(), "not a regular file");
        assets::read_limited(&path, limit(kind))
    }

    pub fn has(&self, kind: AssetKind, key: &str) -> bool {
        if !kind.valid(key) {
            return false;
        }
        matches!(self, Self::Packed(p) if p.index().members(kind).contains(key))
            || self.file(kind, key).is_file()
    }

    /// Store a new file under a fresh key, which is returned.
    pub fn add(&self, ext: &str, bytes: &[u8]) -> Result<String> {
        let key = fresh_key(ext)?;
        let kind = AssetKind::of_key(&key).context("unsupported file type")?;
        self.put(kind, &key, bytes)?;
        Ok(key)
    }

    /// Store a file under a known key. An existing file is never overwritten.
    pub fn put(&self, kind: AssetKind, key: &str, bytes: &[u8]) -> Result<()> {
        ensure!(kind.valid(key), "invalid asset name");
        ensure!(bytes.len() as u64 <= limit(kind), "file is too large");
        self.writable()?;
        let path = self.file(kind, key);
        fs::create_dir_all(path.parent().context("invalid staging path")?)?;
        let mut out = File::create_new(&path)?;
        // A folder keeps originals here for good, so they must be on disk before
        // a board that names them. A packed board only stages them.
        let keeps = matches!(self, Self::Folder(..));
        let written = out.write_all(bytes).and_then(|()| match keeps {
            true => out.sync_all(),
            false => Ok(()),
        });
        if let Err(e) = written {
            let _ = fs::remove_file(&path);
            return Err(e.into());
        }
        if keeps {
            platform::sync_parent(&path);
        }
        Ok(())
    }

    /// Forget a file that was staged for an edit which did not happen.
    pub(crate) fn discard(&self, kind: AssetKind, key: &str) {
        if self.writable().is_err() {
            return;
        }
        let _ = fs::remove_file(self.file(kind, key));
        let _ = fs::remove_file(self.preview_file(key));
    }

    /// Keep a still of a video or a rendered model. It is written with the
    /// board; a replaced one only on the next manual save or compaction.
    pub fn set_poster(&self, id: u64, png: &[u8]) -> Result<()> {
        ensure!(png.len() as u64 <= MAX_POSTER, "poster is too large");
        self.writable()?;
        let path = self.poster_file(id);
        fs::create_dir_all(path.parent().context("invalid staging path")?)?;
        let mut out = platform::temp_beside(&path)?;
        out.write_all(png)?;
        platform::persist(out, &path)
    }

    fn staged_poster(&self, id: u64) -> Option<Vec<u8>> {
        assets::read_limited(&self.poster_file(id), MAX_POSTER).ok()
    }
}

impl Assets for Storage {
    fn bytes(&self, kind: AssetKind, key: &str) -> Result<Vec<u8>> {
        ensure!(kind.valid(key), "invalid asset name");
        if let Self::Packed(p) = self {
            let index = p.index();
            if index.members(kind).contains(key) {
                return index.bytes(kind, key);
            }
        }
        self.staged(kind, key).or_else(|error| {
            // A reader can miss the old index, then race publication and cleanup.
            if let Self::Packed(p) = self {
                let index = p.index();
                if index.members(kind).contains(key) {
                    return index.bytes(kind, key);
                }
            }
            Err(error)
        })
    }
    fn thumb(&self, key: &str) -> Option<Vec<u8>> {
        if !AssetKind::Image.valid(key) {
            return None;
        }
        if let Self::Packed(p) = self {
            let index = p.index();
            if index.images.contains(key) {
                return index.thumb(key);
            }
        }
        let path = self.preview_file(key);
        if path.symlink_metadata().ok()?.is_file() {
            assets::read_limited(&path, refdesk_core::archive::MAX_THUMB).ok()
        } else {
            None
        }
    }
    fn poster(&self, item: &Item, _side: u32) -> Option<Vec<u8>> {
        self.staged_poster(item.id).or_else(|| match self {
            Self::Packed(p) => p.index().poster(item.id),
            Self::Folder(..) => None,
        })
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

fn add_file(w: &mut Writer<'_>, src: &Storage, kind: AssetKind, key: &str) -> Result<()> {
    let original = src
        .bytes(kind, key)
        .with_context(|| format!("reading {key}"))?;
    put(w, &format!("{}{key}", kind.folder()), &original)?;
    if kind == AssetKind::Image {
        // A picture that cannot be decoded must not stop the board from saving.
        if let Some(t) = src.thumb(key).or_else(|| assets::thumbnail(&original).ok()) {
            put(w, &format!("thumbnails/{key}.png"), &t)?;
        }
    }
    Ok(())
}

/// Leaves out missing files that no item shows. Originals behind cut-outs only
/// matter for touching them up again, so a missing one does not make the board
/// unsavable.
pub fn keep_available(files: &mut Files, src: &Storage, doc: &Document) {
    let main: HashSet<&str> = doc
        .items
        .iter()
        .filter_map(|i| i.asset())
        .map(|(_, key)| key)
        .collect();
    files.retain(|(kind, key)| main.contains(key.as_str()) || src.has(*kind, key));
}

fn add_files(w: &mut Writer<'_>, src: &Storage, doc: &Document, mut files: Files) -> Result<()> {
    keep_available(&mut files, src, doc);
    for (kind, key) in &files {
        add_file(w, src, *kind, key)?;
    }
    Ok(())
}

/// Ids of items whose stills belong in the project.
fn poster_ids(doc: &Document) -> BTreeSet<u64> {
    if doc.format != V2 {
        return BTreeSet::new();
    }
    doc.items
        .iter()
        .filter(|i| matches!(i.asset(), Some((AssetKind::Video | AssetKind::Model, _))))
        .map(|i| i.id)
        .collect()
}

fn add_posters(
    w: &mut Writer<'_>,
    src: &Storage,
    doc: &Document,
    ids: &BTreeSet<u64>,
) -> Result<()> {
    for item in doc.items.iter().filter(|i| ids.contains(&i.id)) {
        if let Some(png) = src.poster(item, 0) {
            put(w, &format!("posters/{}", poster_name(item.id)), &png)?;
        }
    }
    Ok(())
}

fn tail(
    w: &mut Writer<'_>,
    doc: &Document,
    data: &[u8],
    png: &[u8],
    preview_revision: u64,
) -> Result<()> {
    ensure!(data.len() as u64 <= MAX_DOC, "board.json exceeds 128 MiB");
    let format = if doc.format == V2 { FORMAT_2 } else { FORMAT };
    let info = json!({"format":format,"document":"board.json","revision":doc.revision,"preview":"preview.png","preview_revision":preview_revision,"images":"images/","thumbnails":"thumbnails/","sketch_index":"sketches/paths.json"});
    let paths = doc
        .items
        .iter()
        .filter(|i| i.is_path() || matches!(i.shape, refdesk_core::Shape::Rect))
        .collect::<Vec<_>>();
    put(w, TAIL[0], &serde_json::to_vec_pretty(&info)?)?;
    put(w, TAIL[1], data)?;
    put(w, TAIL[2], &serde_json::to_vec(&paths)?)?;
    put(w, TAIL[3], png)
}

/// The overview stored as `preview.png`. A board is saved even when it cannot
/// be drawn.
pub(crate) fn preview(src: &Storage, doc: &Document) -> Vec<u8> {
    let size = [896, 600];
    let screen = size.map(f64::from);
    let view = refdesk_core::bounds(doc.items.iter().filter(|i| !i.hidden).map(Item::ink_bounds))
        .map(|r| View::fit(r, screen, 20.))
        .unwrap_or_else(View::new);
    let scene = refdesk_render::Scene {
        items: &doc.items,
        view,
        size,
        background: Some(doc.background.as_deref().unwrap_or(BG)),
        max_side: 512,
    };
    refdesk_render::render(&scene, src)
        .and_then(|image| refdesk_render::png(&image))
        .unwrap_or_else(|e| {
            eprintln!("Refdesk preview: {e:#}");
            Vec::new()
        })
}

/// A whole new archive holding `files`.
fn complete(
    path: &Path,
    src: &Storage,
    doc: &Document,
    data: &[u8],
    files: Files,
    png: &[u8],
    preview_revision: u64,
) -> Result<NamedTempFile> {
    let mut out = platform::temp_beside(path)?;
    let mut w = ZipWriter::new(out.as_file_mut());
    put(&mut w, "mimetype", MIME)?;
    add_files(&mut w, src, doc, files)?;
    add_posters(&mut w, src, doc, &poster_ids(doc))?;
    tail(&mut w, doc, data, png, preview_revision)?;
    w.finish()?;
    out.as_file().sync_all()?;
    Ok(out)
}

/// Write the board and only the files it uses to a new `.refdesk` file.
pub fn create(path: &Path, src: &Board) -> Result<()> {
    ensure!(!path.try_exists()?, "destination already exists");
    let mut doc = src.doc.clone();
    doc.format = doc.needed_format().into();
    let png = preview(&src.storage, &doc);
    let out = complete(
        path,
        &src.storage,
        &doc,
        &serde_json::to_vec(&doc)?,
        files_of_board(&doc),
        &png,
        doc.revision,
    )?;
    Index::parse(out.reopen()?)?;
    platform::persist_new(out, path)?;
    platform::sync_parent(path);
    Ok(())
}

/// Keep files the archive is about to drop, because undo or a change that is
/// still waiting to be saved may bring them back.
fn stage(old: &Index, src: &Storage, dropped: &Files) -> Result<()> {
    for (kind, key) in dropped {
        if !src.file(*kind, key).is_file() {
            src.put(*kind, key, &old.bytes(*kind, key)?)?;
        }
    }
    Ok(())
}

fn members(index: &Index) -> Files {
    [AssetKind::Image, AssetKind::Video, AssetKind::Model]
        .into_iter()
        .flat_map(|kind| index.members(kind).iter().map(move |k| (kind, k.clone())))
        .collect()
}

pub struct Package {
    path: PathBuf,
    stage: TempDir,
    current: Mutex<Arc<Index>>,
    dirty: AtomicBool,
}
impl Package {
    /// Also returns what was left out.
    pub fn open(path: PathBuf) -> Result<(Storage, Document, Lost)> {
        let (index, doc, lost) = Index::open_loose(&path)?;
        let dirty = files_of_board(&doc).len() != members(&index).len()
            || doc.revision != index.preview_revision;
        let stage = tempfile::Builder::new()
            .prefix("refdesk-import-")
            .tempdir()?;
        let package = Arc::new(Self {
            path,
            stage,
            current: Mutex::new(Arc::new(index)),
            dirty: AtomicBool::new(dirty),
        });
        Ok((Storage::Packed(package), doc, lost))
    }
    pub(crate) fn index(&self) -> Arc<Index> {
        self.current.lock().unwrap().clone()
    }
    fn unchanged(&self, old: &Index) -> Result<()> {
        ensure!(
            stamp(&fs::metadata(&self.path)?) == stamp(&old.metadata),
            "Project changed outside Refdesk; use Save As instead"
        );
        Ok(())
    }
    fn publish(&self, old: &Arc<Index>, out: NamedTempFile) -> Result<bool> {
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
    /// Cloning leaves the immutable asset prefix shared where supported. Also
    /// says whether it had to be copied instead.
    fn update(
        &self,
        old: &Index,
        src: &Storage,
        doc: &Document,
        data: &[u8],
        png: Option<&[u8]>,
    ) -> Result<(NamedTempFile, bool)> {
        self.unchanged(old)?;
        let (mut out, copied) = platform::clone_beside(&self.path)?;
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
        let mut new = files_of_board(doc);
        new.retain(|(kind, key)| !old.members(*kind).contains(key));
        add_files(&mut w, src, doc, new)?;
        let mut posters = poster_ids(doc);
        posters.retain(|id| !old.posters.contains(id));
        add_posters(&mut w, src, doc, &posters)?;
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
        Ok((out, copied))
    }
    /// Every member is copied, which a version 1 container needs when videos or
    /// models leave the board, and replaced posters need in any case.
    fn rewrite(
        &self,
        old: &Index,
        src: &Storage,
        doc: &Document,
        data: &[u8],
        png: Option<&[u8]>,
        versions: Option<&Versions>,
    ) -> Result<NamedTempFile> {
        self.unchanged(old)?;
        let mut files = files_of_board(doc);
        let mut dropped = Files::new();
        for file in members(old) {
            if doc.format == V2 || file.0 == AssetKind::Image {
                files.insert(file);
            } else if !files.contains(&file) {
                dropped.insert(file);
            }
        }
        stage(old, src, &dropped)?;
        if let Some(versions) = versions {
            versions.rescue(&dropped, src);
        }
        let old_png;
        let (png, revision) = match png {
            Some(p) => (p, doc.revision),
            None => {
                old_png = old.read(TAIL[3], 8 << 20)?;
                (&old_png[..], old.preview_revision)
            }
        };
        complete(&self.path, src, doc, data, files, png, revision)
    }
    /// Remove staged copies of what the archive now holds.
    fn clean_stage(&self, src: &Storage, old: &Index, doc: &Document) {
        let new = self.index();
        for (kind, key) in files_of_board(doc) {
            if new.members(kind).contains(&key) && !old.members(kind).contains(&key) {
                src.discard(kind, &key);
            }
        }
        for &id in &new.posters {
            // A newer still than the stored one waits for the next rewrite.
            if poster_ids(doc).contains(&id)
                && src
                    .staged_poster(id)
                    .is_some_and(|png| new.poster(id) == Some(png))
            {
                let _ = fs::remove_file(src.poster_file(id));
            }
        }
    }
    /// True when the file system cannot clone, so that all pictures were copied.
    pub(crate) fn save(
        &self,
        src: &Storage,
        doc: &Document,
        refresh: bool,
        versions: Option<&Versions>,
    ) -> Result<bool> {
        let data = serde_json::to_vec(doc)?;
        loop {
            let old = self.index();
            let posters = poster_ids(doc);
            let new_posters = posters
                .iter()
                .any(|&id| !old.posters.contains(&id) && src.poster_file(id).is_file());
            let stale_posters = refresh
                && posters
                    .iter()
                    .any(|&id| old.posters.contains(&id) && src.poster_file(id).is_file());
            let media = !old.videos.is_empty() || !old.models.is_empty() || !old.posters.is_empty();
            let demote = doc.format != V2 && media;
            let changed = old.document != data;
            let needs_preview = refresh && doc.revision != old.preview_revision;
            if !changed && !needs_preview && !new_posters && !stale_posters && !demote {
                return self.unchanged(&old).map(|()| false);
            }
            let png = needs_preview.then(|| preview(src, doc));
            let out = if demote || stale_posters {
                // Copies on every file system, but the next save will not.
                self.rewrite(&old, src, doc, &data, png.as_deref(), versions)
                    .map(|out| (out, false))
            } else {
                self.update(&old, src, doc, &data, png.as_deref())
            };
            let (out, copied) = match out {
                Ok(done) => done,
                // Retry if another publisher advanced the index while we prepared this copy.
                Err(_) if !Arc::ptr_eq(&old, &self.index()) => continue,
                Err(e) => return Err(e),
            };
            if self.publish(&old, out)? {
                self.clean_stage(src, &old, doc);
                self.dirty.store(true, Ordering::Release);
                return Ok(copied);
            }
        }
    }
    pub fn take_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::AcqRel)
    }
    /// Serialized with normal saves by the board's writer. A pending view change
    /// or failed edit must never enter the archive through idle maintenance.
    /// `keep` names files undo may still need.
    pub(crate) fn maintain(
        &self,
        src: &Storage,
        doc: &Document,
        keep: &HashSet<String>,
        versions: Option<&Versions>,
    ) -> Result<()> {
        let old = self.index();
        let mut files = files_of_board(doc);
        let mut dropped = Files::new();
        for file in members(&old) {
            if keep.contains(&file.1) || files.contains(&file) {
                files.insert(file);
            } else {
                dropped.insert(file);
            }
        }
        let compact = !dropped.is_empty();
        if !compact && old.preview_revision == doc.revision {
            return Ok(());
        }
        let data = serde_json::to_vec(doc)?;
        if data != old.document {
            self.dirty.store(true, Ordering::Release);
            return Ok(());
        }
        let png = preview(src, doc);
        let out = if compact {
            // Earlier versions of the board may still show these.
            if let Some(versions) = versions {
                versions.rescue(&dropped, src);
            }
            self.unchanged(&old)?;
            // A paste or an agent may be reusing one of these right now.
            stage(&old, src, &dropped)?;
            complete(&self.path, src, doc, &data, files, &png, doc.revision)?
        } else {
            self.update(&old, src, doc, &data, Some(&png))?.0
        };
        if self.publish(&old, out)? {
            self.clean_stage(src, &old, doc);
        }
        Ok(())
    }
}
