//! A single writer per open window. CLI and offline boards save synchronously.
use super::Board;
use crate::{archive::Storage, lock::Lock, platform, versions::Versions};
use anyhow::{Context, Result, ensure};
use refdesk_core::document::Document;
use std::{
    cell::Cell,
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread,
};

fn write(
    storage: &Storage,
    doc: &Document,
    refresh: bool,
    versions: Option<&Versions>,
) -> Result<()> {
    match storage {
        Storage::Packed(p) => p.save(storage, doc, refresh, versions),
        Storage::Folder(root, stamp, _) => {
            let path = root.join("board.json");
            let mut out = platform::temp_beside(&path)?;
            out.write_all(&serde_json::to_vec(doc)?)?;
            out.as_file().sync_all()?;
            let next = platform::stamp(&out.as_file().metadata()?);
            let mut expected = stamp.lock().unwrap();
            let current = match path.metadata() {
                Ok(meta) => Some(platform::stamp(&meta)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            ensure!(
                current == *expected,
                "Project changed outside Refdesk; use Save As instead"
            );
            platform::replace(out, &path)?;
            *expected = Some(next);
            Ok(())
        }
    }
}

/// Copy a board's original aside, once, because saving drops what was damaged
/// or too new to keep. `what` says which, in its name.
fn keep_original(source: &Path, what: &str, rescued: &OnceLock<PathBuf>) -> Result<()> {
    if rescued.get().is_some() {
        return Ok(());
    }
    let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, ext) = (part(source.file_stem()), part(source.extension()));
    let copy = platform::clone_beside(source)?;
    let target = (1..1000)
        .map(|n| {
            let count = if n == 1 {
                String::new()
            } else {
                format!(" {n}")
            };
            source.with_file_name(format!("{stem} ({what} copy{count}).{ext}"))
        })
        .find(|p| !p.exists())
        .with_context(|| format!("too many {what} copies beside the board"))?;
    // On disk before the save that replaces the original.
    copy.as_file().sync_all()?;
    platform::persist_new(copy, &target).context("Could not keep a copy of the original board")?;
    let _ = rescued.set(target);
    Ok(())
}

/// The original of a board that was not read in full, what kind of copy it needs,
/// and where to say what became of it.
type Rescue = (PathBuf, &'static str, Arc<OnceLock<PathBuf>>);

struct Save {
    rescue: Option<Rescue>,
    doc: Document,
    refresh: bool,
    versions: Option<Versions>,
}
enum Work {
    Save,
    KeepVersion(Versions, Box<Document>),
    Maintain(Box<Document>, HashSet<String>, Option<Versions>),
    AfterSave(Box<dyn FnOnce(Option<String>) + Send>),
}

pub(super) struct Writer {
    // The lock protects only the handoff, never serialization, rendering or I/O.
    next: Arc<Mutex<Option<Save>>>,
    tx: mpsc::Sender<Work>,
    done: mpsc::Receiver<Result<bool>>,
    outstanding: Cell<usize>,
    thread: Option<thread::JoinHandle<()>>,
}
/// Dropping the board finishes what is queued, so that a program which ends
/// right afterwards loses nothing.
impl Drop for Writer {
    fn drop(&mut self) {
        // Closing the channel ends the thread once it has done the rest.
        drop(std::mem::replace(&mut self.tx, mpsc::channel().0));
        if let Some(thread) = self.thread.take()
            // A callback on the save thread may hold the last owner of the board.
            && thread.thread().id() != thread::current().id()
        {
            let _ = thread.join();
        }
    }
}
impl Writer {
    fn start(storage: Storage, lock: Option<Lock>) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let (reply, done) = mpsc::channel();
        let next = Arc::new(Mutex::new(None::<Save>));
        let slot = next.clone();
        let thread = thread::Builder::new()
            .name("refdesk-save".into())
            .spawn(move || {
                // Queued saves outlive a dropped board, so the lock does too.
                let _lock = lock;
                let mut error = None;
                for work in rx {
                    match work {
                        Work::Save => {
                            let job = slot.lock().unwrap().take().unwrap();
                            let kept = job.rescue.map_or(Ok(()), |(source, what, to)| {
                                keep_original(&source, what, &to)
                            });
                            let result = kept.and_then(|()| {
                                write(&storage, &job.doc, job.refresh, job.versions.as_ref())
                            });
                            error = result.as_ref().err().map(|e| format!("{e:#}"));
                            let _ = reply.send(result.map(|_| job.refresh));
                        }
                        Work::AfterSave(callback) => callback(error.clone()),
                        Work::KeepVersion(versions, doc) => {
                            if let Err(e) = versions.keep(&doc) {
                                eprintln!("Refdesk earlier versions: {e:#}");
                            }
                        }
                        Work::Maintain(doc, keep, versions) => {
                            if let Storage::Packed(p) = &storage
                                && let Err(e) = p.maintain(&storage, &doc, &keep, versions.as_ref())
                            {
                                eprintln!("Refdesk background preview/compaction: {e:#}");
                            }
                        }
                    }
                }
            })?;
        Ok(Self {
            next,
            tx,
            done,
            outstanding: Cell::new(0),
            thread: Some(thread),
        })
    }
    fn queue(&self, save: Save) -> Result<()> {
        let mut slot = self.next.lock().unwrap();
        if let Some(job) = slot.as_mut() {
            // A newer autosave must not lose an outstanding Ctrl+S request.
            job.doc = save.doc;
            job.refresh |= save.refresh;
            job.versions = save.versions;
        } else {
            self.tx
                .send(Work::Save)
                .map_err(|_| anyhow::anyhow!("Save worker stopped"))?;
            *slot = Some(save);
            self.outstanding.set(self.outstanding.get() + 1);
        }
        Ok(())
    }
    pub fn keep_version(&self, versions: Versions, doc: Document) {
        let _ = self.tx.send(Work::KeepVersion(versions, Box::new(doc)));
    }
    fn poll(&self) -> Option<Result<bool>> {
        let count = self.outstanding.get();
        if count == 0 {
            return None;
        }
        let result = match self.done.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("Save worker stopped")),
            Ok(result) => result,
        };
        self.outstanding.set(count - 1);
        Some(result)
    }
}

impl Board {
    /// Save on a background thread from now on. Save failures then arrive
    /// through `poll_save`; the board keeps every change in memory.
    pub fn background_saves(&mut self) -> Result<()> {
        if self.writer.is_none() {
            self.writer = Some(Writer::start(self.storage.clone(), self.lock.clone())?);
        }
        Ok(())
    }
    /// The document to write: without a change that is still in progress.
    pub fn snapshot(&self) -> Document {
        let mut doc = self.doc.clone();
        if let Some(items) = &self.live {
            doc.items = items.clone();
        }
        doc
    }
    /// A board that was not read in full keeps a copy of the original beside it
    /// before the first save over it.
    fn rescue(&self) -> Option<Rescue> {
        if self.lost + self.newer == 0 || self.rescued.get().is_some() {
            return None;
        }
        let what = if self.lost > 0 { "damaged" } else { "newer" };
        let source = match self.storage {
            Storage::Packed(_) => self.root.clone(),
            Storage::Folder(..) => self.root.join("board.json"),
        };
        Some((source, what, self.rescued.clone()))
    }
    /// Where the original went, once the board has been saved over.
    pub fn rescue_copy(&self) -> Option<&Path> {
        self.rescued.get().map(|p| p.as_path())
    }
    fn submit(&self, refresh: bool) -> Result<()> {
        ensure!(!self.read_only, "This board was opened read-only");
        let rescue = self.rescue();
        let doc = self.snapshot();
        match &self.writer {
            Some(writer) => writer.queue(Save {
                rescue,
                doc,
                refresh,
                versions: self.versions.clone(),
            }),
            None => {
                if let Some((source, what, to)) = rescue {
                    keep_original(&source, what, &to)?;
                }
                write(&self.storage, &doc, refresh, self.versions.as_ref())
            }
        }
    }
    /// Save items and view. Cheap when nothing changed.
    pub fn save(&self) -> Result<()> {
        // One-shot CLI operations are staged together until the final checkpoint.
        if self.defer_saves {
            return Ok(());
        }
        self.submit(false)
    }
    /// Hold back saves while several steps are applied, then `checkpoint`.
    pub fn defer_saves(&mut self, defer: bool) {
        self.defer_saves = defer;
    }
    /// A manual save, which also refreshes the preview.
    pub fn request_save(&self) -> Result<()> {
        self.submit(true)
    }
    /// True on completion of a manual save, false for autosave.
    pub fn poll_save(&self) -> Option<Result<bool>> {
        self.writer.as_ref()?.poll()
    }
    pub fn save_pending(&self) -> bool {
        self.writer
            .as_ref()
            .is_some_and(|w| w.outstanding.get() > 0)
    }
    /// Run `callback` after the preceding save with its error, without blocking.
    /// It must not wait for whoever owns the board: dropping the board waits for
    /// the save thread.
    pub fn after_save(&self, callback: impl FnOnce(Option<String>) + Send + 'static) {
        if let Some(writer) = &self.writer {
            if let Err(mpsc::SendError(Work::AfterSave(cb))) =
                writer.tx.send(Work::AfterSave(Box::new(callback)))
            {
                cb(Some("Save worker stopped".into()));
            }
        } else {
            callback(None);
        }
    }
    pub fn flush_saves(&self) -> Result<()> {
        if self.writer.is_none() {
            return Ok(());
        }
        // This fence also waits for compaction, so an old writer cannot replace
        // a project after the window has switched away and reopened it.
        let (tx, rx) = mpsc::channel();
        self.after_save(move |error| {
            let _ = tx.send(error);
        });
        let error = rx.recv().context("Save worker stopped")?;
        // The latest snapshot supersedes all earlier successes and failures.
        while self.poll_save().is_some() {}
        match error {
            None => Ok(()),
            Some(error) => Err(anyhow::Error::msg(error)),
        }
    }
    /// Before replacing the live board, wait for its latest view and preview too.
    pub fn checkpoint(&self) -> Result<()> {
        self.request_save()?;
        self.flush_saves()
    }
    /// Call when nothing is happening: refreshes the preview and drops files
    /// that neither the board nor undo needs.
    pub fn idle(&self) {
        if let (Some(writer), Storage::Packed(p)) = (&self.writer, &self.storage)
            && !self.read_only
            && writer.outstanding.get() == 0
            && self.live.is_none()
            && p.take_dirty()
        {
            let mut keep = HashSet::new();
            self.keep_history_assets(&mut keep);
            let _ = writer.tx.send(Work::Maintain(
                Box::new(self.doc.clone()),
                keep,
                self.versions.clone(),
            ));
        }
    }
}
