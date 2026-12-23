//! A single writer per open window. CLI/offline boards still save synchronously.
use super::{Board, Document};
use crate::{archive::Storage, platform};
use anyhow::{Context, Result, ensure};
use std::{
    cell::Cell,
    collections::HashSet,
    io::Write,
    sync::{Arc, Mutex, mpsc},
    thread,
};

fn write(storage: &Storage, doc: &Document, refresh: bool) -> Result<()> {
    match storage {
        Storage::Packed(p) => p.save(storage, doc, refresh),
        Storage::Folder(root, stamp) => {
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

struct Save {
    doc: Document,
    refresh: bool,
}
enum Work {
    Save,
    Maintain(Document, HashSet<String>),
    AfterSave(Box<dyn FnOnce(Option<String>) + Send>),
}

pub(super) struct Writer {
    // The lock protects only the handoff, never serialization, rendering or I/O.
    next: Arc<Mutex<Option<Save>>>,
    tx: mpsc::Sender<Work>,
    done: mpsc::Receiver<Result<bool>>,
    outstanding: Cell<usize>,
}
impl Writer {
    fn start(storage: Storage) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let (reply, done) = mpsc::channel();
        let next = Arc::new(Mutex::new(None::<Save>));
        let slot = next.clone();
        thread::Builder::new()
            .name("refdesk-save".into())
            .spawn(move || {
                let mut error = None;
                for work in rx {
                    match work {
                        Work::Save => {
                            let job = slot.lock().unwrap().take().unwrap();
                            let result = write(&storage, &job.doc, job.refresh);
                            error = result.as_ref().err().map(|e| format!("{e:#}"));
                            let _ = reply.send(result.map(|_| job.refresh));
                        }
                        Work::AfterSave(callback) => callback(error.clone()),
                        Work::Maintain(doc, keep) => {
                            if let Storage::Packed(p) = &storage
                                && let Err(e) = p.maintain(&storage, &doc, keep)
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
        })
    }
    fn queue(&self, doc: &Document, refresh: bool) -> Result<()> {
        let mut slot = self.next.lock().unwrap();
        if let Some(job) = slot.as_mut() {
            // A newer autosave must not lose an outstanding Ctrl+S request.
            job.doc = doc.clone();
            job.refresh |= refresh;
        } else {
            self.tx
                .send(Work::Save)
                .map_err(|_| anyhow::anyhow!("Save worker stopped"))?;
            *slot = Some(Save {
                doc: doc.clone(),
                refresh,
            });
            self.outstanding.set(self.outstanding.get() + 1);
        }
        Ok(())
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
    pub fn background_saves(&mut self) -> Result<()> {
        if self.writer.is_none() {
            self.writer = Some(Writer::start(self.storage.clone())?);
        }
        Ok(())
    }
    fn submit(&self, refresh: bool) -> Result<()> {
        match &self.writer {
            Some(writer) => writer.queue(&self.doc, refresh),
            None => write(&self.storage, &self.doc, refresh),
        }
    }
    pub fn save(&self) -> Result<()> {
        // One-shot CLI operations are staged together until the final checkpoint.
        if self.defer_saves {
            return Ok(());
        }
        self.submit(false)
    }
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
    /// Run the bridge acknowledgement after the preceding save, without blocking GTK.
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
    pub fn idle(&self) {
        if let (Some(writer), Storage::Packed(p)) = (&self.writer, &self.storage)
            && writer.outstanding.get() == 0
            && p.take_dirty()
        {
            let mut keep = HashSet::new();
            self.keep_history_assets(&mut keep);
            let _ = writer.tx.send(Work::Maintain(self.doc.clone(), keep));
        }
    }
}
