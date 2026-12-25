//! Earlier versions of a board: copies of `board.json` in the data directory,
//! never inside the project. Files that the project later drops are copied
//! beside them, so that a version can still be shown.
use crate::{
    archive::{Files, Storage, files_of_board},
    platform,
};
use anyhow::{Context, Result};
use refdesk_core::{AssetKind, Assets, Item, document::Document};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// At most one version is kept in this time while someone works.
pub const EVERY: Duration = Duration::from_secs(5 * 60);
/// The newest versions are all kept.
const RECENT: usize = 12;
/// Older ones keep the last of each day for this long.
const DAYS: u64 = 30;
const MAX_VERSIONS: usize = 40;
/// Versions and their rescued files together. The newest one always stays.
const MAX_BYTES: u64 = 512 << 20;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    /// When it was kept, in milliseconds since 1970. Also names it.
    pub id: u64,
    pub items: usize,
    pub bytes: u64,
}

#[derive(Clone, Debug)]
pub struct Versions {
    dir: PathBuf,
}

/// An earlier version that has been read, and its files brought back, for
/// `Board::restore`.
pub struct Loaded {
    pub(crate) doc: Document,
    /// Items that are left out because their files are gone.
    pub(crate) lost: usize,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut out = platform::temp_beside(path)?;
    out.write_all(bytes)?;
    platform::persist(out, path)
}

impl Versions {
    /// Each project path has its own list: its name and a hash of the whole path.
    pub fn new(data_dir: &Path, project: &Path) -> Self {
        let hash = platform::fnv1a(project.as_os_str().as_encoded_bytes());
        let name: String = project
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .filter(|c| c.is_alphanumeric() || " -_".contains(*c))
            .take(40)
            .collect();
        Self {
            dir: data_dir
                .join("versions")
                .join(format!("{name}-{hash:016x}")),
        }
    }

    /// Where the window keeps the note that is being typed on this board.
    pub fn draft(&self) -> PathBuf {
        self.dir.join("draft.json")
    }

    fn json(&self, v: Version) -> PathBuf {
        self.dir.join(format!("{}-{}.json", v.id, v.items))
    }
    fn keys(&self, v: Version) -> PathBuf {
        self.dir.join(format!("{}-{}.keys", v.id, v.items))
    }
    fn asset(&self, key: &str) -> PathBuf {
        self.dir.join("assets").join(key)
    }

    /// Newest first.
    pub fn list(&self) -> Vec<Version> {
        let mut out: Vec<Version> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let (id, items) = name.strip_suffix(".json")?.split_once('-')?;
                Some(Version {
                    id: id.parse().ok()?,
                    items: items.parse().ok()?,
                    bytes: entry.metadata().ok()?.len(),
                })
            })
            .collect();
        out.sort_unstable_by_key(|v| std::cmp::Reverse(v.id));
        out
    }

    /// Keep `doc` as a version. `src` has its files.
    pub fn keep(&self, doc: &Document, src: &Storage) -> Result<()> {
        platform::private_dir(&self.dir)?;
        let id = self.list().first().map_or(now(), |v| now().max(v.id + 1));
        let version = Version {
            id,
            items: doc.items.len(),
            bytes: 0,
        };
        let keys: Vec<String> = files_of_board(doc)
            .into_iter()
            .map(|(_, key)| key)
            .collect();
        write(&self.keys(version), keys.join("\n").as_bytes())?;
        write(&self.json(version), &serde_json::to_vec(doc)?)?;
        // A save that came first may have taken files out of the project already.
        let gone = src.not_in_archive(files_of_board(doc));
        if !gone.is_empty() {
            self.rescue(&gone, src);
        }
        self.prune(now());
        Ok(())
    }

    /// Read a version and bring back those of its files that the project no
    /// longer has. This takes as long as the disk does; the board itself is only
    /// changed by `Board::restore`.
    pub fn load(&self, id: u64, storage: &Storage) -> Result<Loaded> {
        let mut doc = self.read(id)?;
        let count = doc.items.len();
        let recover = |kind: AssetKind, key: &str| self.recover(storage, kind, key);
        let items = doc.items_mut();
        items.retain(|i| i.asset().is_none_or(|(kind, key)| recover(kind, key)));
        for item in items.iter_mut() {
            if let Some(p) = item.picture_mut()
                && p.cut
                    .as_deref()
                    .is_some_and(|k| !recover(AssetKind::Image, k))
            {
                p.cut = None;
            }
        }
        for (kind, key) in doc.items.iter().flat_map(Item::assets) {
            recover(kind, key);
        }
        let lost = count - doc.items.len();
        Ok(Loaded { doc, lost })
    }

    fn read(&self, id: u64) -> Result<Document> {
        let version = self
            .list()
            .into_iter()
            .find(|v| v.id == id)
            .context("That earlier version is gone")?;
        let (doc, _) = Document::parse_loose(&fs::read(self.json(version))?)?;
        Ok(doc)
    }

    /// Keys of the files the kept versions show.
    fn referenced(&self, list: &[Version]) -> HashSet<String> {
        list.iter()
            .filter_map(|&v| fs::read_to_string(self.keys(v)).ok())
            .flat_map(|keys| keys.lines().map(str::to_owned).collect::<Vec<_>>())
            .collect()
    }

    /// Copy files a kept version shows before the project drops them.
    pub(crate) fn rescue(&self, dropped: &Files, src: &Storage) {
        let needed = self.referenced(&self.list());
        for (kind, key) in dropped {
            let path = self.asset(key);
            if !needed.contains(key) || path.exists() {
                continue;
            }
            let copy = || -> Result<()> {
                fs::create_dir_all(self.dir.join("assets"))?;
                write(&path, &src.bytes(*kind, key)?)
            };
            // The project must still be saved and compacted when this fails.
            if let Err(e) = copy() {
                eprintln!("Refdesk earlier versions: {e:#}");
            }
        }
        self.prune(now());
    }

    /// Put back a rescued file that the project no longer has.
    fn recover(&self, storage: &Storage, kind: AssetKind, key: &str) -> bool {
        storage.has(kind, key)
            || (kind.valid(key)
                && fs::read(self.asset(key))
                    .is_ok_and(|bytes| storage.put(kind, key, &bytes).is_ok()))
    }

    fn prune(&self, now: u64) {
        let list = self.list();
        let mut kept: Vec<Version> = Vec::new();
        let mut days = HashSet::new();
        for (n, &v) in list.iter().enumerate() {
            // The list runs newest first, so this is the last of its day.
            let first = days.insert(v.id / DAY_MS);
            let young = v.id + DAYS * DAY_MS >= now;
            if kept.len() < MAX_VERSIONS && (n < RECENT || (first && young)) {
                kept.push(v);
            }
        }
        let size = |key: &String| fs::metadata(self.asset(key)).map_or(0, |m| m.len());
        let total = |list: &[Version]| {
            list.iter().map(|v| v.bytes).sum::<u64>()
                + self.referenced(list).iter().map(size).sum::<u64>()
        };
        while kept.len() > 1 && total(&kept) > MAX_BYTES {
            kept.pop();
        }
        for &v in &list {
            if !kept.contains(&v) {
                let _ = fs::remove_file(self.json(v));
                let _ = fs::remove_file(self.keys(v));
            }
        }
        let needed = self.referenced(&kept);
        for entry in fs::read_dir(self.dir.join("assets"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if !needed.contains(entry.file_name().to_string_lossy().as_ref()) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_recent_versions_and_one_per_day() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let versions = Versions::new(dir.path(), Path::new("/boards/Study.refdesk"));
        fs::create_dir_all(&versions.dir)?;
        let today = 20_000 * DAY_MS + DAY_MS / 2;
        let file = |id: u64| fs::write(versions.dir.join(format!("{id}-0.json")), b"{}");
        // Twenty today, two on each of the three days before, one a season ago.
        for n in 0..20 {
            file(today - n * 1000)?;
        }
        for day in 1..=3 {
            file(today - day * DAY_MS)?;
            file(today - day * DAY_MS - 1000)?;
        }
        file(today - 90 * DAY_MS)?;
        versions.prune(today);
        let ids: Vec<u64> = versions.list().iter().map(|v| v.id).collect();
        let mut expected: Vec<u64> = (0..RECENT as u64).map(|n| today - n * 1000).collect();
        expected.extend((1..=3).map(|day| today - day * DAY_MS));
        assert_eq!(ids, expected);
        assert_ne!(
            versions.dir,
            Versions::new(dir.path(), Path::new("/other/Study.refdesk")).dir
        );
        Ok(())
    }
}
