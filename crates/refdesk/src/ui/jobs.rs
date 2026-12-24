//! What the window must not do itself. Dialogs and file work run on threads of
//! their own, which wake the window when they are done.

use super::{files, lock, pages::Reading};
use crate::{convert::LeftOut, dialog, host::Wake, left_out, pdf};
use anyhow::Result;
use refdesk_core::{Item, Pt, Shape, document::Document};
use refdesk_engine::{archive, archive::Storage, assets, board::Board, platform};
use std::{
    fs,
    future::Future,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    pin::{Pin, pin},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    task::{Context, Poll, Waker},
    thread,
    time::{Duration, Instant},
};

/// The answer of a thread that is at work.
pub struct Task<T>(mpsc::Receiver<T>);

impl<T: Send + 'static> Task<T> {
    pub fn start(wake: &Arc<Wake>, work: impl FnOnce() -> T + Send + 'static) -> Self {
        /// Also wakes the window when the work panicked.
        struct Done(Arc<Wake>);
        impl Drop for Done {
            fn drop(&mut self) {
                self.0.now();
            }
        }
        let (tx, rx) = mpsc::channel();
        let done = Done(wake.clone());
        thread::spawn(move || {
            let _done = done;
            // Nobody is left to tell when the window has given up on it.
            let _ = tx.send(work());
        });
        Self(rx)
    }

    /// `None` while still at work, `Some(None)` when the thread died.
    pub fn poll(&self) -> Option<Option<T>> {
        match self.0.try_recv() {
            Ok(done) => Some(Some(done)),
            Err(mpsc::TryRecvError::Disconnected) => Some(None),
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }

    /// Block until the work is over; not for the window's thread.
    pub fn wait(self) -> Option<T> {
        self.0.recv().ok()
    }
}

/// Disconnects when what it stands for is gone; nothing is ever sent.
type Gone = Option<Arc<Mutex<mpsc::Receiver<()>>>>;

fn until_gone(gone: &Gone) {
    if let Some(gone) = gone {
        let _ = lock(gone).recv();
    }
}

/// What the window has let go of and may still hold a board's lock: a board
/// keeps it until dropped, which waits for its save thread, and so does an open
/// that was given up on. The next open waits for them, so that this window never
/// takes its own lock for another program's.
#[derive(Clone, Default)]
pub struct Releases {
    /// The latest, which is gone only after all those before it.
    last: Gone,
    /// Tells a test that an open has something to wait for.
    #[cfg(test)]
    pub held_up: Option<mpsc::Sender<()>>,
}

impl Releases {
    /// Run `release` away from the window.
    pub fn add(&mut self, release: impl FnOnce() + Send + 'static) {
        let (alive, gone) = mpsc::channel();
        let before = self.last.replace(Arc::new(Mutex::new(gone)));
        thread::spawn(move || {
            release();
            until_gone(&before);
            drop(alive);
        });
    }

    /// Block until everything added before this clone was made is gone.
    pub fn wait(&self) {
        #[cfg(test)]
        if let (Some(_), Some(test)) = (&self.last, &self.held_up) {
            let _ = test.send(());
        }
        until_gone(&self.last);
    }
}

/// The files a dialog ends with; none when the person cancels it.
pub type Picking = Pin<Box<dyn Future<Output = Vec<PathBuf>> + Send>>;

/// What to ask the person for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A board to open.
    Board,
    /// Files to add to the board.
    Files,
    /// Where to save a copy.
    Copy { folder: PathBuf, name: String },
    /// Where to make a new board.
    New,
    /// Where to write the board under a new name.
    SaveAs(Near),
    /// A folder of pictures to add.
    Folder,
    /// Where to export the board as a picture.
    Export(Near),
    /// Where to save the selected items as a picture.
    Selection(Near),
}

/// Where a dialog starts and the name it suggests, after the board on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Near {
    /// `None` where the system likes.
    pub folder: Option<PathBuf>,
    pub name: String,
}

impl Near {
    fn apply(self, dialog: rfd::AsyncFileDialog) -> rfd::AsyncFileDialog {
        let dialog = dialog.set_file_name(self.name);
        match self.folder {
            Some(folder) => dialog.set_directory(folder),
            None => dialog,
        }
    }
}

/// The system's dialog. It is made here, on the window's thread, as some
/// systems require, and waited for elsewhere.
pub fn system_dialog(pick: Pick) -> Picking {
    assert!(!cfg!(test), "tests must not open dialogs");
    match pick {
        Pick::Board => {
            let dialog = rfd::AsyncFileDialog::new()
                .add_filter("Boards", &["refdesk", "pur"])
                .pick_file();
            Box::pin(async move {
                dialog
                    .await
                    .map(|f| f.path().to_owned())
                    .into_iter()
                    .collect()
            })
        }
        Pick::Files => {
            let dialog = rfd::AsyncFileDialog::new()
                .add_filter(
                    "Pictures and PDFs",
                    &[
                        "png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "tif", "tiff", "ico",
                        "zip", "pdf",
                    ],
                )
                .add_filter("All files", &["*"])
                .pick_files();
            Box::pin(async move {
                let files = dialog.await.unwrap_or_default();
                files.iter().map(|f| f.path().to_owned()).collect()
            })
        }
        Pick::Copy { folder, name } => one(board_to_save()
            .set_directory(folder)
            .set_file_name(name)
            .save_file()),
        Pick::New => one(board_to_save()
            .set_title("New board")
            .set_file_name("Study.refdesk")
            .save_file()),
        Pick::SaveAs(near) => one(near
            .apply(board_to_save().set_title("Save board as"))
            .save_file()),
        Pick::Folder => one(rfd::AsyncFileDialog::new()
            .set_title("Add a folder of images")
            .pick_folder()),
        Pick::Export(near) => one(near
            .apply(rfd::AsyncFileDialog::new().set_title("Export PNG"))
            .add_filter("PNG picture", &["png"])
            .save_file()),
        Pick::Selection(near) => one(near
            .apply(rfd::AsyncFileDialog::new().set_title("Save as picture"))
            .add_filter("PNG or JPG picture", &["png", "jpg", "jpeg"])
            .save_file()),
    }
}

fn board_to_save() -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new().add_filter("Refdesk board", &["refdesk"])
}

/// A dialog that ends with one file or none.
fn one(dialog: impl Future<Output = Option<rfd::FileHandle>> + Send + 'static) -> Picking {
    Box::pin(async move {
        dialog
            .await
            .map(|f| f.path().to_owned())
            .into_iter()
            .collect()
    })
}

/// Wait for a future on this thread, which has nothing else to do.
pub fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut context = Context::from_waker(&waker);
    loop {
        if let Poll::Ready(done) = future.as_mut().poll(&mut context) {
            return done;
        }
        thread::park();
    }
}

/// How a board is opened; tests put a gate in front.
pub type Opener = Arc<dyn Fn(&Path) -> Result<(Board, LeftOut)> + Send + Sync>;
/// How one file is read into a board's storage; tests put a gate in front.
pub type Importer = Arc<dyn Fn(&Storage, &Path) -> Result<Vec<Item>> + Send + Sync>;

pub enum Opened {
    /// The board chosen is the one on screen.
    Already,
    /// The board, saving in the background, and what a conversion left out.
    Ready(Box<Board>, Option<String>),
    /// What to tell the person.
    Failed(String),
}

/// Open or convert the board at `path`; `current` is the one on screen, whose
/// lock this window already holds, and `releases` those it is letting go of.
pub fn open(path: &Path, current: &Path, releases: &Releases, opener: &Opener) -> Opened {
    if platform::canonical(path).is_ok_and(|p| p == current) {
        return Opened::Already;
    }
    // All of them: a conversion locks another file than the one chosen.
    releases.wait();
    let opened = opener(path).and_then(|(mut board, left)| {
        board.background_saves()?;
        Ok((board, left.sentence()))
    });
    match opened {
        Ok((board, left)) => Opened::Ready(Box::new(board), left),
        Err(e) => Opened::Failed(dialog::open_message(path, &e)),
    }
}

/// Files that came without a path, as from a browser: what each is called, and
/// what is in it or why that is not known.
pub type Loose = Vec<(String, Result<Vec<u8>, String>)>;

/// Files that are added together, as one undo step.
pub struct Batch {
    pub paths: Vec<PathBuf>,
    /// Whether `paths` were dropped, and may be a board to open.
    pub dropped: bool,
    pub loose: Loose,
}

impl Batch {
    pub fn of(paths: Vec<PathBuf>, dropped: bool) -> Self {
        Self {
            paths,
            dropped,
            loose: Loose::new(),
        }
    }
    pub fn len(&self) -> usize {
        self.paths.len() + self.loose.len()
    }
}

/// What is left of a name that a stranger chose: one that stays in the folder it
/// is put in.
fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let odd = |c: char| c.is_control() || "<>:\"|?*".contains(c);
    let safe = last.replace(odd, "_");
    match safe.trim_end_matches(['.', ' ']) {
        "" => "Picture".into(),
        safe => safe.into(),
    }
}

/// Give each of `loose` a path, in a folder that is gone when this is dropped.
fn lay_out(loose: Loose, found: &mut files::Found) -> Option<tempfile::TempDir> {
    if loose.is_empty() {
        return None;
    }
    let folder = match tempfile::tempdir() {
        Ok(folder) => folder,
        Err(e) => {
            found.failed.push(format!("the files ({e})"));
            return None;
        }
    };
    // On Windows a path in this form takes every name as it is, also `NUL.png`.
    let root = folder.path().canonicalize();
    let root = root.unwrap_or_else(|_| folder.path().to_owned());
    for (n, (name, bytes)) in loose.into_iter().enumerate() {
        let name = safe_name(&name);
        // Two may have the same name.
        let path = root.join(n.to_string()).join(&name);
        let written = bytes.and_then(|bytes| {
            fs::create_dir(root.join(n.to_string()))
                .and_then(|()| fs::write(&path, bytes))
                .map_err(|e| e.to_string())
        });
        match written {
            Ok(()) => found.files.push((path, None)),
            Err(why) => found.failed.push(format!("{name} ({why})")),
        }
    }
    Some(folder)
}

/// What a batch of files came to.
#[derive(Default)]
pub struct Added {
    pub items: Vec<Item>,
    /// File names, each with why it could not be added.
    pub failed: Vec<String>,
    /// Pictures were looked for in a folder.
    pub folder: bool,
    /// What was dropped turned out to be a board folder, to be opened.
    pub board: Option<PathBuf>,
}

/// Files being read for one board, away from the window.
pub struct Adding {
    /// Files in the batch; 0 while folders are gone through.
    pub total: Arc<AtomicUsize>,
    pub done: Arc<AtomicUsize>,
    /// Set when the items are no longer wanted.
    pub cancel: Arc<AtomicBool>,
    /// The PDF being read.
    pub pdf: Arc<Reading>,
    pub storage: Storage,
    /// Where on the board they go.
    pub at: Pt,
    pub task: Task<Added>,
    /// When they were no longer wanted.
    stopped: Option<Instant>,
}

/// How long to wait for a thread that was told to stop and may have to take back
/// files. One that hangs in a file does not hear it.
pub const STOPS: Duration = Duration::from_millis(500);

impl Adding {
    pub fn start(
        wake: &Arc<Wake>,
        importer: Importer,
        storage: Storage,
        batch: Batch,
        at: Pt,
    ) -> Self {
        let total = Arc::new(AtomicUsize::new(batch.len()));
        let Batch {
            paths,
            dropped,
            loose,
        } = batch;
        let found_total = total.clone();
        let done = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (count, unwanted, files) = (done.clone(), cancel.clone(), storage.clone());
        let pdf = Arc::new(Reading::default());
        let reading = pdf.clone();
        let progress = wake.clone();
        let task = Task::start(wake, move || {
            let mut added = Added::default();
            // As in GTK, a board folder dropped on its own is a board.
            if dropped
                && let [one] = &paths[..]
                && one.join("board.json").is_file()
            {
                added.board = Some(one.clone());
                return added;
            }
            if paths.iter().any(|p| p.is_dir()) {
                found_total.store(0, Ordering::SeqCst);
                progress.now();
            }
            let mut found = files::find(&paths, &unwanted);
            let _folder = lay_out(loose, &mut found);
            (added.failed, added.folder) = (found.failed, found.folder);
            found_total.store(found.files.len(), Ordering::SeqCst);
            progress.now();
            for (path, place) in &found.files {
                if unwanted.load(Ordering::SeqCst) {
                    break;
                }
                let name = path.file_name().unwrap_or(path.as_os_str());
                let name = name.to_string_lossy();
                let read = || {
                    let pages = reading.read(&files, path, &unwanted, &progress)?;
                    match pages {
                        Some(pages) => {
                            let failed = pages.failed.map(|why| format!("{name} ({why})"));
                            added.failed.extend(failed);
                            added.items.extend(pages.items);
                            Ok(Vec::new())
                        }
                        None => importer(&files, path),
                    }
                };
                // Files are untrusted; a decoder that panics costs one file.
                match catch_unwind(AssertUnwindSafe(read)) {
                    Ok(Ok(mut items)) => {
                        if let [item] = &mut items[..]
                            && let Shape::Image(picture) = &mut item.shape
                        {
                            picture.source.clone_from(place);
                        }
                        added.items.extend(items);
                    }
                    Ok(Err(e)) => added.failed.push(match format!("{e:#}") {
                        why if why == pdf::LOCKED && found.files.len() == 1 => why,
                        why => format!("{name} ({why})"),
                    }),
                    Err(_) => added.failed.push(format!("{name} (it could not be read)")),
                }
                count.fetch_add(1, Ordering::SeqCst);
                progress.now();
            }
            if unwanted.load(Ordering::SeqCst) {
                assets::discard(&files, &added.items);
                added.items.clear();
            }
            added
        });
        Self {
            total,
            done,
            cancel,
            pdf,
            storage,
            at,
            task,
            stopped: None,
        }
    }

    /// Read no further, and add nothing of it.
    pub fn stop(&mut self) {
        self.stopped.get_or_insert_with(Instant::now);
        self.cancel.store(true, Ordering::SeqCst);
        self.pdf.dismiss();
    }

    /// It was told to stop and does not come back.
    pub fn hangs(&self) -> bool {
        self.stopped.is_some_and(|since| since.elapsed() >= STOPS)
    }

    /// Such as "Adding 3 of 12".
    pub fn progress(&self) -> String {
        let total = self.total.load(Ordering::SeqCst);
        if total == 0 {
            return "Looking for pictures".into();
        }
        let at = (self.done.load(Ordering::SeqCst) + 1).min(total);
        match self.pdf.progress() {
            Some(page) if total == 1 => format!("Adding {page}"),
            Some(page) => format!("Adding {at} of {total}, {page}"),
            None => format!("Adding {at} of {total}"),
        }
    }
}

/// Write the board as it was to a new `.refdesk` file. Returns its path, and what
/// could not be brought along.
pub fn save_copy(
    storage: Storage,
    doc: Document,
    mut path: PathBuf,
) -> Result<(PathBuf, Option<String>), String> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("refdesk"))
    {
        path.as_mut_os_string().push(".refdesk");
    }
    let shown = path.display();
    if path.try_exists().is_ok_and(|there| there) {
        return Err(format!(
            "{shown} already exists. Refdesk never overwrites a file: choose another name."
        ));
    }
    let lost = archive::create(&path, &Board::from_document(storage, doc))
        .map_err(|e| format!("Could not save a copy to {shown}: {e:#}"))?;
    Ok((path, left_out::unreadable(lost)))
}
