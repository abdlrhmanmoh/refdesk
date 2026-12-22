//! New projects are portable ZIPs. Directory projects remain editable in place.
use crate::{assets, board::*, platform};
use anyhow::{Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
};

pub(crate) fn active() -> PathBuf {
    let root = data_dir();
    fs::read(root.join("active.json"))
        .ok()
        .and_then(|v| serde_json::from_slice::<PathBuf>(&v).ok())
        .filter(|p| p.is_file() || p.join("board.json").is_file())
        .unwrap_or_else(|| root.join("Workspace.refdesk"))
}
pub fn remember(path: &Path) -> Result<()> {
    fs::write(data_dir().join("active.json"), serde_json::to_vec(path)?)?;
    Ok(())
}
pub fn open(path: &Path) -> Result<Board> {
    let mut root = platform::canonical(path)?;
    if root.file_name().is_some_and(|n| n == "board.json") && root.is_file() {
        root.pop();
    }
    ensure!(
        root.is_file() || root.join("board.json").is_file(),
        "Choose a .refdesk file or a directory project’s board.json"
    );
    Board::open(root)
}
pub fn resume() -> Result<Board> {
    let path = active();
    if path.exists() {
        return open(&path);
    }
    let old = data_dir();
    let old = if old.join("board.json").is_file() {
        Some(open(&old)?)
    } else {
        None
    };
    let b = create(&path, old.as_ref())?;
    remember(&b.root)?;
    Ok(b)
}
fn filename(path: &Path) -> PathBuf {
    let mut p = path.to_owned();
    if p.extension().is_none_or(|s| s != "refdesk") {
        p.as_mut_os_string().push(".refdesk")
    }
    p
}
pub fn create(path: &Path, copy: Option<&Board>) -> Result<Board> {
    let path = filename(path);
    let blank = Board::from_document(
        crate::archive::Storage::Folder(PathBuf::new(), Default::default()),
        Board::empty(),
    );
    crate::archive::create(&path, copy.unwrap_or(&blank))?;
    open(&path)
}
pub fn convert(src: &Path, dst: &Path, unpack: bool) -> Result<()> {
    let b = open(src)?;
    if !unpack {
        let exported = create(dst, Some(&b))?;
        println!("{}", exported.root.display());
    } else {
        ensure!(!dst.try_exists()?, "destination already exists");
        let dir = dst
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let tmp = tempfile::tempdir_in(dir)?;
        let mut out = Board::open(tmp.path().to_path_buf())?;
        fs::create_dir_all(tmp.path().join(".previews"))?;
        for item in b.doc.items.iter() {
            if let Shape::Image { asset, .. } = &item.shape {
                let target = tmp.path().join("images").join(asset);
                if !target.exists() {
                    fs::write(target, b.storage.image(asset)?)?;
                    if let Some(bytes) = b.storage.thumb(asset) {
                        fs::write(
                            tmp.path().join(".previews").join(format!("{asset}.png")),
                            bytes,
                        )?;
                    }
                }
            }
        }
        out.doc = b.doc;
        out.save()?;
        platform::move_new(tmp.path(), dst)?;
        println!("{}", dst.display());
    }
    Ok(())
}

pub fn files(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    let mut files = vec![];
    let mut dirs = vec![];
    for p in paths {
        if p.is_dir() {
            dirs.push(p)
        } else {
            files.push(p)
        }
    }
    while let Some(dir) = dirs.pop() {
        for f in fs::read_dir(dir)? {
            let f = f?;
            let ty = f.file_type()?;
            let p = f.path();
            if f.file_name().to_string_lossy().starts_with('.') || ty.is_symlink() {
                continue;
            }
            if ty.is_dir() {
                if p.extension().is_none_or(|s| s != "refdesk") {
                    dirs.push(p)
                }
            } else if ty.is_file()
                && p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    matches!(
                        e.to_ascii_lowercase().as_str(),
                        "jpg" | "jpeg" | "png" | "webp" | "bmp" | "gif"
                    )
                })
            {
                files.push(p)
            }
        }
    }
    files.sort();
    ensure!(!files.is_empty(), "No supported images found");
    Ok(files)
}

/// Import in parallel, but keep the original order for a stable grid and make
/// just one undoable edit. Board IDs are allocated only at commit time.
enum Progress {
    Scanned(Result<usize>),
    Decoded(usize, Result<Item>),
}
pub struct Batch {
    rx: mpsc::Receiver<Progress>,
    results: Vec<(usize, Item)>,
    pub total: usize,
    pub done: usize,
    origin: Pt,
    width: f64,
    gap: f64,
    first_error: Option<String>,
}
impl Batch {
    pub fn start(root: &Path, paths: Vec<PathBuf>, origin: Pt, z: f64) -> Result<Self> {
        let width = (340. / z).min(2000.);
        let (tx, rx) = mpsc::channel();
        let root = root.to_owned();
        thread::Builder::new()
            .name("refdesk-scan".into())
            .spawn(move || Self::scan(root, paths, width, tx))?;
        Ok(Self {
            rx,
            results: vec![],
            total: 0,
            done: 0,
            origin,
            width,
            gap: 20. / z,
            first_error: None,
        })
    }
    fn scan(root: PathBuf, paths: Vec<PathBuf>, width: f64, tx: mpsc::Sender<Progress>) {
        // Paths are provenance, not file locators. Do not record absolute home paths.
        let base = if paths.len() == 1 && paths[0].is_dir() {
            Some(paths[0].clone())
        } else if paths.len() > 1 {
            paths[0].parent().and_then(|p| {
                p.ancestors()
                    .find(|d| d.parent().is_some() && paths.iter().all(|p| p.starts_with(d)))
                    .map(Path::to_owned)
            })
        } else {
            None
        };
        let paths = match files(paths) {
            Ok(paths) => paths,
            Err(e) => {
                let _ = tx.send(Progress::Scanned(Err(e)));
                return;
            }
        };
        let total = paths.len();
        if tx.send(Progress::Scanned(Ok(total))).is_err() {
            return;
        }
        let jobs = Arc::new(Mutex::new(paths.into_iter().enumerate()));
        for _ in 0..total.min(4) {
            let (root, jobs, tx) = (root.to_owned(), jobs.clone(), tx.clone());
            let base = base.clone();
            thread::spawn(move || {
                loop {
                    let Some((n, path)) = jobs.lock().unwrap().next() else {
                        break;
                    };
                    let mut result =
                        assets::from_path(&root, n as u64, &path, [0., 0.], Some(width));
                    if let Ok(Item {
                        shape: Shape::Image { source, .. },
                        ..
                    }) = &mut result
                    {
                        *source = base
                            .as_ref()
                            .and_then(|base| path.strip_prefix(base).ok())
                            .map(platform::portable);
                    }
                    if tx.send(Progress::Decoded(n, result)).is_err() {
                        break;
                    }
                }
            });
        }
    }
    pub fn poll(&mut self) -> bool {
        // Bound the work per frame even when there are thousands of files.
        for _ in 0..256 {
            match self.rx.try_recv() {
                Ok(Progress::Scanned(Ok(total))) => self.total = total,
                Ok(Progress::Scanned(Err(e))) => {
                    self.first_error = Some(e.to_string());
                    return true;
                }
                Ok(Progress::Decoded(n, item)) => {
                    self.done += 1;
                    match item {
                        Ok(i) => self.results.push((n, i)),
                        Err(e) => {
                            self.first_error.get_or_insert_with(|| e.to_string());
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.done < self.total || self.total == 0 {
                        self.first_error = Some("Import worker stopped".into());
                        self.results.clear();
                    }
                    return true;
                }
            }
        }
        self.total > 0 && self.done == self.total
    }
    pub fn finish(mut self, b: &mut Board) -> Result<usize> {
        let count = self.results.len();
        ensure!(
            count > 0,
            "{}",
            self.first_error
                .unwrap_or_else(|| "No images could be loaded".into())
        );
        self.results.sort_unstable_by_key(|r| r.0);
        let cols = (count as f64).sqrt().ceil() as usize;
        let [x, y] = self.origin;
        let w = self.width;
        let mut top = y - w * 0.35;
        let mut row = 0_f64;
        let prev = b.doc.items.clone();
        let mut ids = vec![];
        for (n, (_, mut item)) in self.results.into_iter().enumerate() {
            let col = n % cols;
            if col == 0 && n > 0 {
                top += row + self.gap;
                row = 0.
            }
            let k = (w / item.bounds[3]).min(1.);
            item.id = b.alloc();
            item.transform(x - w / 2. + col as f64 * (w + self.gap), top, k);
            row = row.max(item.bounds[3]);
            ids.push(item.id);
            b.doc.items_mut().push(item);
        }
        b.commit(prev)?;
        if count > 1 {
            b.focus(None)?;
            b.save()?
        }
        b.selection = ids;
        Ok(count)
    }
}

pub fn build(out: PathBuf, dir: PathBuf) -> Result<()> {
    let out = filename(&out);
    ensure!(!out.try_exists()?, "destination already exists");
    ensure!(dir.is_dir(), "expected an image directory");
    let staging = tempfile::Builder::new()
        .prefix(".refdesk-build-")
        .tempdir_in(
            out.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?;
    let mut b = Board::open(staging.path().to_owned())?;
    let mut job = Batch::start(&b.root, vec![platform::canonical(&dir)?], [0., 0.], 1.)?;
    let mut reported = 0;
    while !job.poll() {
        if job.done >= reported + 100 {
            reported = job.done;
            eprintln!("{reported}/{}", job.total)
        }
        thread::sleep(std::time::Duration::from_millis(15))
    }
    let total = job.total;
    let n = job.finish(&mut b)?;
    crate::archive::create(&out, &b)?;
    println!("{n} imported, {} skipped: {}", total - n, out.display());
    Ok(())
}
