//! Where a board's files live, and saving into the stored ZIP64 container that
//! `refdesk-core` reads and writes. Immutable asset entries come first. The four
//! mutable entries at the end can be replaced on an atomic copy-on-write clone.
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
pub use refdesk_core::archive::{Files, files_of, files_of_board};
use refdesk_core::{
    AssetKind, Assets, BG, Item, View,
    archive::{
        Index, MAX_MEDIA, MAX_POSTER, TAIL, add_file, add_posters, add_tail, copy_file,
        keep_available, poster_ids, start,
    },
    document::{Document, Lost, V2},
};
use std::{
    fs::{self, File},
    io::{Seek, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::{NamedTempFile, TempDir};
use zip::ZipWriter;

#[cfg(test)]
mod tests;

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
        self.staging().join("posters").join(format!("{id}.png"))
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

    /// Those of `files` that a packed board has outside its file, or not at all. A
    /// folder never drops any.
    pub(crate) fn not_in_archive(&self, mut files: Files) -> Files {
        match self {
            Self::Folder(..) => files.clear(),
            Self::Packed(p) => {
                let index = p.index();
                files.retain(|(kind, key)| !index.members(*kind).contains(key));
            }
        }
        files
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

/// Write the board and only the files it uses to a new `.refdesk` file. Items
/// whose file is missing or damaged are left out, and how many is returned.
pub fn create(path: &Path, src: &Board) -> Result<usize> {
    ensure!(!path.try_exists()?, "destination already exists");
    let mut out = platform::temp_beside(path)?;
    let storage = &src.storage;
    let draw = |doc: &Document| preview(storage, doc);
    let (_, lost) =
        refdesk_core::archive::create(out.as_file_mut(), storage, src.doc.clone(), draw)?;
    out.as_file().sync_all()?;
    Index::parse(out.reopen()?)?;
    platform::persist_new(out, path)?;
    platform::sync_parent(path);
    Ok(lost)
}

/// Keep a file the archive is about to drop, because undo or a change that is
/// still waiting to be saved may bring it back.
fn stage(old: &Index, src: &Storage, kind: AssetKind, key: &str) -> Result<()> {
    if !src.file(kind, key).is_file() {
        src.put(kind, key, &old.bytes(kind, key)?)?;
    }
    Ok(())
}

/// What a save does besides writing the document. A later one covers those
/// before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Saving {
    /// After every edit, and as cheap as it can be.
    Auto,
    /// Someone asked for it: with a fresh preview.
    Asked,
    /// The board is about to be let go of: also without the files that only
    /// undo needed. Undo still works afterwards.
    Last,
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
}
impl Package {
    /// Also returns what was left out.
    pub fn open(path: PathBuf) -> Result<(Storage, Document, Lost)> {
        let (index, doc, lost) = Index::open_loose(&path)?;
        let stage = tempfile::Builder::new()
            .prefix("refdesk-import-")
            .tempdir()?;
        let package = Arc::new(Self {
            path,
            stage,
            current: Mutex::new(Arc::new(index)),
        });
        Ok((Storage::Packed(package), doc, lost))
    }
    pub(crate) fn index(&self) -> Arc<Index> {
        self.current.lock().unwrap().clone()
    }
    fn unchanged(&self, old: &Index) -> Result<()> {
        let known = old.metadata.as_ref().map(stamp);
        ensure!(
            known == Some(stamp(&fs::metadata(&self.path)?)),
            "Project changed outside Refdesk; use Save As instead"
        );
        Ok(())
    }
    fn publish(&self, old: &Index, out: NamedTempFile) -> Result<()> {
        let mut next = Some(Index::parse(out.reopen()?)?);
        let mut current = self.current.lock().unwrap();
        self.unchanged(old)?;
        // Held, so that whoever reads meanwhile waits and misses nothing.
        let mut reader = old.reader.lock().unwrap();
        let replaced = platform::replace_open(out, &self.path, || {
            *reader = None;
            next = None;
        });
        let open = || Ok(File::open(&self.path)?);
        if reader.is_none() {
            // The new file has all that the old one is still asked for.
            *reader = open().and_then(Index::reader).ok();
        }
        replaced?;
        *current = Arc::new(match next {
            Some(next) => next,
            None => Index::parse(open()?)?,
        });
        Ok(())
    }
    /// Whether the file has some that `doc` does not need.
    pub(crate) fn holds_unused(&self, doc: &Document) -> bool {
        let used = files_of_board(doc);
        members(&self.index()).iter().any(|f| !used.contains(f))
    }
    /// The board as a new file beside the old one, and whether the pictures had to
    /// be copied for want of cloning, which leaves them where they are. With `keep`
    /// only these files of the old one are taken along, which copies them on every
    /// file system.
    fn write(
        &self,
        old: &Index,
        src: &Storage,
        doc: &Document,
        data: &[u8],
        (png, preview_revision): (&[u8], u64),
        keep: Option<&Files>,
    ) -> Result<(NamedTempFile, bool)> {
        self.unchanged(old)?;
        let mut posters = poster_ids(doc);
        let (mut out, copied) = match keep {
            Some(_) => (platform::temp_beside(&self.path)?, false),
            None => platform::clone_beside(&self.path)?,
        };
        let mut end = out.as_file().try_clone()?;
        let mut w;
        if let Some(keep) = keep {
            w = start(out.as_file_mut())?;
            for (kind, key) in keep {
                copy_file(&mut w, old, *kind, key)?;
            }
        } else {
            w = ZipWriter::new_append(out.as_file_mut())?;
            for _ in TAIL {
                w.abort_file()?;
            }
            ensure!(
                end.stream_position()? == old.tail,
                "unexpected archive layout"
            );
            end.set_len(old.tail)?;
            posters.retain(|id| !old.posters.contains(id));
        }
        let mut new = files_of_board(doc);
        new.retain(|(kind, key)| !old.members(*kind).contains(key));
        keep_available(&mut new, doc, |kind, key| src.has(kind, key));
        for (kind, key) in new {
            let original = src
                .bytes(kind, &key)
                .with_context(|| format!("reading {key}"))?;
            add_file(&mut w, src, kind, &key, &original)?;
        }
        add_posters(&mut w, src, doc, &posters)?;
        add_tail(&mut w, doc, data, png, preview_revision)?;
        w.finish()?;
        out.as_file().sync_all()?;
        Ok((out, copied))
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
    /// Only the board's writer calls this, so nobody else publishes meanwhile.
    pub(crate) fn save(
        &self,
        src: &Storage,
        doc: &Document,
        saving: Saving,
        versions: Option<&Versions>,
    ) -> Result<bool> {
        let data = serde_json::to_vec(doc)?;
        let old = self.index();
        let used = files_of_board(doc);
        let mut keep = members(&old);
        let mut dropped = Files::new();
        for (kind, key) in members(&old).difference(&used) {
            // A version 1 container cannot hold videos and models.
            let must = doc.format != V2 && *kind != AssetKind::Image;
            if !must && saving != Saving::Last {
                continue;
            }
            match stage(&old, src, *kind, key) {
                Ok(()) => {
                    keep.remove(&(*kind, key.clone()));
                    dropped.insert((*kind, key.clone()));
                }
                Err(e) if must => return Err(e),
                // The file can wait for the next time, the board cannot.
                Err(e) => eprintln!("Refdesk could not take {key} out of the board: {e:#}"),
            }
        }
        if let Some(versions) = versions
            && !dropped.is_empty()
        {
            versions.rescue(&dropped, src);
        }
        let posters = poster_ids(doc);
        let staged = |id: &u64| src.poster_file(*id).is_file();
        let (stored, fresh): (Vec<u64>, Vec<u64>) =
            posters.iter().partition(|id| old.posters.contains(id));
        let replaced = saving >= Saving::Asked && stored.iter().any(staged);
        let unused = (doc.format != V2 || saving == Saving::Last)
            && old.posters.iter().any(|id| !posters.contains(id));
        let whole = !dropped.is_empty() || replaced || unused;
        let redraw = saving >= Saving::Asked && doc.revision != old.preview_revision;
        if old.document == data && !whole && !redraw && !fresh.iter().any(staged) {
            return self.unchanged(&old).map(|()| false);
        }
        // One that cannot be read is drawn again too.
        let png = (!redraw).then(|| old.read(TAIL[3], 8 << 20).ok()).flatten();
        let (png, revision) = match png {
            Some(png) => (png, old.preview_revision),
            None => (preview(src, doc), doc.revision),
        };
        let keep = whole.then_some(&keep);
        let (out, copied) = self.write(&old, src, doc, &data, (&png, revision), keep)?;
        self.publish(&old, out)?;
        self.clean_stage(src, &old, doc);
        Ok(copied)
    }
}
