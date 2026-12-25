//! A single writer per open window. CLI and offline boards save synchronously.
//!
//! Where a save has to copy the whole board, the next automatic one waits a
//! while (see `pace`), and then covers all changes made meanwhile. Nothing that
//! someone waits for does: `hurry_saves`.
use super::{Board, pace};
use crate::{
    archive::{Saving, Storage},
    lock::Lock,
    platform,
    versions::Versions,
};
use anyhow::{Context, Result, ensure};
use refdesk_core::document::Document;
use std::{
    cell::Cell,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

/// True when the pictures had to be copied, for want of cloning.
fn write(
    storage: &Storage,
    doc: &Document,
    saving: Saving,
    versions: Option<&Versions>,
) -> Result<bool> {
    match storage {
        Storage::Packed(p) => p.save(storage, doc, saving, versions),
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
            Ok(false)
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
    let (copy, _) = platform::clone_beside(source)?;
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
    saving: Saving,
    versions: Option<Versions>,
    /// Someone waits for it, so it does not pause first.
    hurry: bool,
}
enum Work {
    Save,
    KeepVersion(Versions, Box<Document>),
    AfterSave(Box<dyn FnOnce(Option<String>) + Send>),
}

/// The next save. The lock protects only the handoff, never serialization,
/// rendering or I/O.
#[derive(Default)]
struct Slot {
    next: Mutex<Option<Save>>,
    hurried: Condvar,
}
impl Slot {
    /// Take the save out at `earliest`, or as soon as it is in a hurry.
    fn take(&self, earliest: Instant) -> Save {
        let mut next = self.next.lock().unwrap();
        while next.as_ref().is_some_and(|save| !save.hurry) {
            let left = earliest.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            next = self.hurried.wait_timeout(next, left).unwrap().0;
        }
        next.take().unwrap()
    }
    fn hurry(&self) {
        if let Some(save) = self.next.lock().unwrap().as_mut() {
            save.hurry = true;
            self.hurried.notify_one();
        }
    }
}

/// How long to pause after a save, from whether it copied and what it took.
type Pause = Box<dyn Fn(bool, Duration) -> Duration + Send>;

pub(super) struct Writer {
    slot: Arc<Slot>,
    tx: mpsc::Sender<Work>,
    done: mpsc::Receiver<Result<bool>>,
    outstanding: Cell<usize>,
    thread: Option<thread::JoinHandle<()>>,
}
/// Dropping the board finishes what is queued, so that a program which ends
/// right afterwards loses nothing.
impl Drop for Writer {
    fn drop(&mut self) {
        self.slot.hurry();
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
    fn start(storage: Storage, lock: Option<Lock>, pause: Pause) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let (reply, done) = mpsc::channel();
        let slot = Arc::new(Slot::default());
        let queued = slot.clone();
        let thread = thread::Builder::new()
            .name("refdesk-save".into())
            .spawn(move || {
                // Queued saves outlive a dropped board, so the lock does too.
                let _lock = lock;
                let mut error = None;
                let mut earliest = Instant::now();
                for work in rx {
                    match work {
                        Work::Save => {
                            let job = queued.take(earliest);
                            let started = Instant::now();
                            let kept = job.rescue.map_or(Ok(()), |(source, what, to)| {
                                keep_original(&source, what, &to)
                            });
                            let result = kept.and_then(|()| {
                                write(&storage, &job.doc, job.saving, job.versions.as_ref())
                            });
                            let now = Instant::now();
                            earliest = match result {
                                Ok(copied) => earliest.max(now + pause(copied, now - started)),
                                // What is not on disk is tried again at once.
                                Err(_) => now,
                            };
                            error = result.as_ref().err().map(|e| format!("{e:#}"));
                            let _ = reply.send(result.map(|_| job.saving != Saving::Auto));
                        }
                        Work::AfterSave(callback) => callback(error.clone()),
                        Work::KeepVersion(versions, doc) => {
                            if let Err(e) = versions.keep(&doc, &storage) {
                                eprintln!("Refdesk earlier versions: {e:#}");
                            }
                        }
                    }
                }
            })?;
        Ok(Self {
            slot,
            tx,
            done,
            outstanding: Cell::new(0),
            thread: Some(thread),
        })
    }
    fn queue(&self, save: Save) -> Result<()> {
        let mut slot = self.slot.next.lock().unwrap();
        if let Some(job) = slot.as_mut() {
            // A newer autosave must not lose an outstanding Ctrl+S request.
            job.doc = save.doc;
            job.saving = job.saving.max(save.saving);
            job.hurry |= save.hurry;
            job.versions = save.versions;
            self.slot.hurried.notify_one();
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
        self.background_saves_with(pace::pause_after)
    }
    /// The same with another pause after each save, given whether it had to copy
    /// the pictures and how long it took. For tests, which cannot wait that long.
    pub fn background_saves_with(
        &mut self,
        pause: impl Fn(bool, Duration) -> Duration + Send + 'static,
    ) -> Result<()> {
        if self.writer.is_none() {
            let (storage, lock) = (self.storage.clone(), self.lock.clone());
            self.writer = Some(Writer::start(storage, lock, Box::new(pause))?);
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
    fn submit(&self, saving: Saving) -> Result<()> {
        ensure!(!self.read_only, "This board was opened read-only");
        let rescue = self.rescue();
        let doc = self.snapshot();
        match &self.writer {
            Some(writer) => writer.queue(Save {
                rescue,
                doc,
                saving,
                versions: self.versions.clone(),
                hurry: saving != Saving::Auto,
            }),
            None => {
                if let Some((source, what, to)) = rescue {
                    keep_original(&source, what, &to)?;
                }
                write(&self.storage, &doc, saving, self.versions.as_ref()).map(drop)
            }
        }
    }
    /// Save items and view. Cheap when nothing changed.
    pub fn save(&self) -> Result<()> {
        // One-shot CLI operations are staged together until the final checkpoint.
        if self.defer_saves {
            return Ok(());
        }
        self.submit(Saving::Auto)
    }
    /// Hold back saves while several steps are applied, then `checkpoint`.
    pub fn defer_saves(&mut self, defer: bool) {
        self.defer_saves = defer;
    }
    /// A manual save, which also refreshes the preview.
    pub fn request_save(&self) -> Result<()> {
        self.submit(Saving::Asked)
    }
    /// The save before the board is let go of. The file is then as small as it
    /// gets: what was deleted is out of it. Undo still works for whoever stays.
    pub fn request_last_save(&self) -> Result<()> {
        self.submit(Saving::Last)
    }
    /// Whether the last save would take something out of the file though nothing
    /// was changed: a crash or an older version left it there. A board that was
    /// not read in full is left alone.
    pub fn holds_unused(&self) -> bool {
        matches!(&self.storage, Storage::Packed(p)
            if !self.read_only && self.lost + self.newer == 0 && p.holds_unused(&self.doc))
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
    /// Someone waits for what is queued, such as an AI for its answer or the
    /// person to leave the board: save it now, whatever was written just before.
    pub fn hurry_saves(&self) {
        if let Some(writer) = &self.writer {
            writer.slot.hurry();
        }
    }
    /// Run `callback` after the preceding save with its error, without blocking.
    /// That save may still be pausing: see `hurry_saves`.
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
        self.hurry_saves();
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
    /// The last save, waited for.
    pub fn checkpoint(&self) -> Result<()> {
        self.request_last_save()?;
        self.flush_saves()
    }
}
