//! Everything that differs between Linux, macOS and Windows lives here.
//! The rest of the engine must not use `std::os`, OS environment variables or raw syscalls.
use anyhow::{Context, Result};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use tempfile::NamedTempFile;

mod real;
pub use real::{is_remote, open_resolved, plain, resolve, shown};

// Windows 10+ has Unix domain sockets, but std does not expose them there.
#[cfg(unix)]
pub use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(windows)]
pub use uds_windows::{UnixListener, UnixStream};

/// Per-user application data, without the app's own folder name.
pub fn data_home() -> PathBuf {
    let var = |name| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let found = if cfg!(windows) {
        var("LOCALAPPDATA").or_else(|| var("USERPROFILE").map(|h| h.join("AppData").join("Local")))
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share")))
    };
    found.unwrap_or_else(std::env::temp_dir)
}

/// Refdesk's own folder under [`data_home`], or `REFDESK_HOME` when set
/// (tests and headless runs point it at a temp dir).
pub fn data_dir() -> PathBuf {
    std::env::var_os("REFDESK_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| data_home().join("refdesk"))
}

/// Keep other users out of the bridge. On Windows the folder is inside
/// LOCALAPPDATA, whose inherited permissions are already limited to the user.
pub fn private_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Identifies one version of a file, to notice edits made by other programs.
#[cfg(unix)]
#[derive(PartialEq, Eq)]
pub struct Stamp(u64, u64, u64, i64, i64);
#[cfg(unix)]
pub fn stamp(m: &fs::Metadata) -> Stamp {
    use std::os::unix::fs::MetadataExt;
    Stamp(m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec())
}
/// Stable Rust has no file ID on Windows. Creation time is left out on purpose:
/// NTFS can carry it over from the file that was just replaced.
#[cfg(windows)]
#[derive(PartialEq, Eq)]
pub struct Stamp(u64, u64);
#[cfg(windows)]
pub fn stamp(m: &fs::Metadata) -> Stamp {
    use std::os::windows::fs::MetadataExt;
    Stamp(m.file_size(), m.last_write_time())
}
/// Other targets (wasm32) get size and modification time only.
#[cfg(not(any(unix, windows)))]
#[derive(PartialEq, Eq)]
pub struct Stamp(u64, u64, u64);
#[cfg(not(any(unix, windows)))]
pub fn stamp(m: &fs::Metadata) -> Stamp {
    let modified = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .unwrap_or_default();
    Stamp(
        m.len(),
        modified.as_secs(),
        u64::from(modified.subsec_nanos()),
    )
}

/// What every temporary file of a save starts with.
const TEMP: &str = ".refdesk-save-";
/// How many random letters and digits `tempfile` ends a name with.
const RANDOM: usize = 6;

/// FNV-1a: stable between releases, unlike the standard hasher.
pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

/// What the temporary file of a poster starts with.
const TEMP_POSTER: &str = ".refdesk-save-poster-";

/// `.refdesk-save-HASH-` and then random: the hash of the name of the file the
/// temporary one is for, so that two boards in one folder tell theirs apart.
/// Posters, `posters/ID.png`, share one mark instead, as their names are not
/// known when leftovers are looked for.
fn temp_prefix(target: &Path) -> String {
    let name = target.file_name().unwrap_or_default();
    let poster = parent(target).ends_with("posters")
        && name
            .to_str()
            .and_then(|n| n.strip_suffix(".png"))
            .is_some_and(|id| id.parse::<u64>().is_ok());
    match poster {
        true => TEMP_POSTER.into(),
        false => format!("{TEMP}{:016x}-", fnv1a(name.as_encoded_bytes())),
    }
}
pub fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}
/// A temporary file to write `path` with. It already has the access rules of
/// the file it is to replace, or those of any new file when there is none.
pub fn temp_beside(path: &Path) -> Result<NamedTempFile> {
    let prefix = temp_prefix(path);
    let mut builder = tempfile::Builder::new();
    builder.prefix(&prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The umask applies. Closed to others until the old rules are on it.
        let mode = if path.try_exists()? { 0o600 } else { 0o666 };
        builder.permissions(fs::Permissions::from_mode(mode));
    }
    let out = builder.tempfile_in(parent(path))?;
    keep_access(out.as_file(), path)?;
    Ok(out)
}
/// A writable copy next to the original, as private as the original.
/// Copy-on-write on Btrfs, XFS and APFS; a full copy, slower but just as
/// crash-safe, everywhere else. Also says whether it had to copy.
pub fn clone_beside(path: &Path) -> Result<(NamedTempFile, bool)> {
    let mut src = File::open(path)?;
    #[cfg(target_os = "macos")]
    {
        let cloned =
            tempfile::Builder::new()
                .prefix(&temp_prefix(path))
                .make_in(parent(path), |to| {
                    rustix::fs::fclonefileat(
                        &src,
                        rustix::fs::CWD,
                        to,
                        rustix::fs::CloneFlags::empty(),
                    )?;
                    File::options().read(true).write(true).open(to)
                });
        if let Ok(out) = cloned {
            keep_access(out.as_file(), path)?;
            return Ok((out, false));
        }
    }
    let mut out = temp_beside(path)?;
    #[cfg(target_os = "linux")]
    if rustix::fs::ioctl_ficlone(out.as_file(), &src).is_ok() {
        return Ok((out, false));
    }
    std::io::copy(&mut src, out.as_file_mut())?;
    Ok((out, true))
}

/// The group bits become those of everyone else, so that a group which could
/// not be kept does not pass its rights on to another one.
#[cfg(unix)]
fn without_group(mode: u32) -> u32 {
    mode & !0o070 | (mode & 0o007) << 3
}

/// Give `file` what says who may use the file at `path`, which it is about to
/// replace or copies. Nothing happens when there is no such file.
///
/// Like Qt's `QSaveFile` this keeps the permission bits. It also keeps what a
/// shared folder needs on Linux: the group, `user.` attributes and the access
/// list. The owner stays whoever saves, which only root could change. All of it
/// is best effort: a file system that refuses must not stop the save.
#[cfg(unix)]
fn keep_access(file: &File, path: &Path) -> Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, fchown};
    let old = match fs::metadata(path) {
        Ok(old) => old,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    // Only works for a group this user is in.
    let grouped =
        file.metadata()?.gid() == old.gid() || fchown(file, None, Some(old.gid())).is_ok();
    let mode = old.mode() & 0o777;
    let set = |mode| {
        if let Err(e) = file.set_permissions(fs::Permissions::from_mode(mode)) {
            eprintln!("Refdesk permissions: {e}");
        }
    };
    #[cfg(target_os = "linux")]
    let source = File::open(path).ok();
    // Before the mode, which may take away the right to write them.
    #[cfg(target_os = "linux")]
    if let Some(source) = &source {
        attributes::copy_user(source, file);
    }
    set(if grouped { mode } else { without_group(mode) });
    #[cfg(target_os = "linux")]
    if let Some(source) = &source
        && !attributes::copy_access_list(source, file, grouped)
    {
        set(without_group(mode));
    }
    Ok(())
}
/// A file on Windows takes its access list from the folder it is in.
#[cfg(not(unix))]
fn keep_access(_file: &File, _path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "linux")]
mod attributes {
    use rustix::fs::{
        XattrFlags, fgetxattr, fgetxattr_query, flistxattr, flistxattr_query, fremovexattr,
        fsetxattr,
    };
    use std::fs::File;

    const ACCESS_LIST: &[u8] = b"system.posix_acl_access";

    fn get(file: &File, name: &[u8]) -> Option<Vec<u8>> {
        let mut value = vec![0; fgetxattr_query(file, name).ok()?];
        let n = fgetxattr(file, name, &mut value[..]).ok()?;
        value.truncate(n);
        Some(value)
    }

    /// Tags, ratings and whatever else the person's tools put on the file.
    pub(super) fn copy_user(from: &File, to: &File) {
        let Ok(len) = flistxattr_query(from) else {
            return;
        };
        let mut names = vec![0; len];
        let Ok(len) = flistxattr(from, &mut names[..]) else {
            return;
        };
        for name in names[..len].split(|&b| b == 0) {
            if name.starts_with(b"user.")
                && let Some(value) = get(from, name)
            {
                let _ = fsetxattr(to, name, &value, XattrFlags::empty());
            }
        }
    }

    /// The same access list, or none: not one that a folder gives new files.
    /// False when the old list could not be kept.
    pub(super) fn copy_access_list(from: &File, to: &File, grouped: bool) -> bool {
        match get(from, ACCESS_LIST) {
            // Its entry for "the group" would now mean another group.
            Some(list) if grouped => fsetxattr(to, ACCESS_LIST, &list, XattrFlags::empty()).is_ok(),
            list => {
                let _ = fremovexattr(to, ACCESS_LIST);
                list.is_none()
            }
        }
    }
}

/// How Chromium's `ImportantFileWriter` waits for a virus scanner or indexer on
/// Windows: five more tries, 100 ms apart (`kReplaceRetries`,
/// `kReplacePauseInterval`).
const RETRIES: u32 = 5;
const PAUSE: Duration = Duration::from_millis(100);

/// `ERROR_ACCESS_DENIED`, `ERROR_SHARING_VIOLATION`, `ERROR_LOCK_VIOLATION`.
fn held_on_windows(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

/// Whether a refused rename onto `to` may work in a moment. A folder or a
/// read-only file there refuses for good.
fn may_pass(e: &io::Error, to: &Path) -> bool {
    held_on_windows(e)
        && !to
            .metadata()
            .is_ok_and(|m| m.is_dir() || m.permissions().readonly())
}

fn retry(
    passing: impl Fn(&io::Error) -> bool,
    mut attempt: impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    for _ in 0..RETRIES {
        match attempt() {
            Err(e) if passing(&e) => thread::sleep(PAUSE),
            done => return done,
        }
    }
    attempt()
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(all(test, target_os = "linux"))]
    if stubborn::refuses(from, to) {
        return Err(io::Error::from_raw_os_error(5));
    }
    fs::rename(from, to)
}

/// Stands for Windows on a disk that is not NTFS, which renames no open file and
/// nothing over one.
#[cfg(all(test, target_os = "linux"))]
pub(crate) mod stubborn {
    use std::{cell::Cell, fs, path::Path};
    thread_local! {
        pub static HERE: Cell<bool> = const { Cell::new(false) };
    }
    pub(super) fn refuses(from: &Path, to: &Path) -> bool {
        let mut open = fs::read_dir("/proc/self/fd").unwrap().flatten();
        HERE.get()
            && open.any(|fd| fs::read_link(fd.path()).is_ok_and(|file| file == from || file == to))
    }
}

/// Atomically put `out` in the place of `path`. When this fails the old file is
/// as it was.
pub fn persist(out: NamedTempFile, path: &Path) -> Result<()> {
    persist_open(out, path, || ())
}
/// The same for files the app itself may still have open. `close` lets go of them
/// where that is refused.
fn persist_open(out: NamedTempFile, path: &Path, close: impl FnOnce()) -> Result<()> {
    // Once more: the rules may have changed while the file was written.
    keep_access(out.as_file(), path)?;
    // MoveFileEx, which tempfile uses on Windows, refuses to replace an open
    // file. std's rename then asks for POSIX semantics, which NTFS allows as
    // long as every handle shares deletion, as File::open and tempfile's reopen
    // do. Others, such as exFAT on USB sticks, rename no open file and nothing
    // over one (FILE_RENAME_INFORMATION in Microsoft's documentation).
    let (file, tmp) = out.keep()?;
    drop(file);
    let seen = path.metadata().ok().map(|m| stamp(&m));
    let mut again = false;
    let mut close = Some(close);
    let renamed = retry(
        |e| cfg!(windows) && may_pass(e, path),
        || {
            // Someone else may have written during the wait.
            let changed = std::mem::replace(&mut again, true)
                && path.metadata().is_ok_and(|m| Some(stamp(&m)) != seen);
            if changed {
                return Err(io::Error::other(
                    "Project changed outside Refdesk; use Save As instead",
                ));
            }
            rename(&tmp, path).or_else(|e| match close.take() {
                Some(close) => {
                    close();
                    rename(&tmp, path)
                }
                None => Err(e),
            })
        },
    );
    if let Err(e) = renamed {
        let _ = fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("replacing {}", path.display()));
    }
    Ok(())
}
/// Like `persist` for a place that must still be free.
pub fn persist_new(out: NamedTempFile, path: &Path) -> Result<()> {
    let mut out = Some(out);
    retry(
        |e| cfg!(windows) && may_pass(e, path),
        || {
            let file = out.take().expect("kept by every failed try");
            file.persist_noclobber(path).map(drop).map_err(|e| {
                out = Some(e.file);
                e.error
            })
        },
    )
    .with_context(|| format!("creating {}", path.display()))
}
/// `persist` that survives a power cut.
pub fn replace(out: NamedTempFile, path: &Path) -> Result<()> {
    replace_open(out, path, || ())
}
/// `replace` for files that the app has open: see `persist_open`.
pub fn replace_open(out: NamedTempFile, path: &Path, close: impl FnOnce()) -> Result<()> {
    persist_open(out, path, close)?;
    sync_parent(path);
    Ok(())
}

/// Remove the temporary files that crashed saves of the board at `project` left.
///
/// Only call this while holding the board's lock. Every save of an existing
/// board happens under that lock, so no file named for it is still being
/// written. A temporary file for another name, or with an older name that does
/// not say, may be another board's save in progress and stays.
pub(crate) fn remove_leftovers(project: &Path) {
    if project.is_file() {
        sweep(parent(project), &temp_prefix(project));
    } else if project.is_dir() {
        sweep(project, &temp_prefix(Path::new("board.json")));
        let posters = project.join("posters");
        if posters.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            sweep(&posters, TEMP_POSTER);
        }
    }
}

/// Remove the files in `dir` named `prefix` and then `tempfile`'s random part.
fn sweep(dir: &Path, prefix: &str) {
    let ours = |name: &str| {
        name.strip_prefix(prefix).is_some_and(|random| {
            random.len() == RANDOM && random.bytes().all(|b| b.is_ascii_alphanumeric())
        })
    };
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_file())
            && entry.file_name().to_str().is_some_and(ours)
            && let Err(e) = fs::remove_file(entry.path())
        {
            eprintln!("Refdesk could not remove {}: {e}", entry.path().display());
        }
    }
}

/// Make a rename durable. Windows cannot open directories as files.
pub fn sync_parent(path: &Path) {
    if cfg!(unix)
        && let Err(e) = File::open(parent(path)).and_then(|d| d.sync_all())
    {
        eprintln!("Directory sync: {e}")
    }
}
/// Absolute path without the `\\?\` prefix Windows adds.
pub fn canonical(path: &Path) -> Result<PathBuf> {
    dunce::canonicalize(path).with_context(|| format!("Cannot open {}", path.display()))
}
/// Paths stored in a board use forward slashes on every system.
pub fn portable(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Name that key correctly in interface text.
pub fn keys(text: &str) -> String {
    if cfg!(target_os = "macos") {
        text.replace("Ctrl", "Cmd")
    } else {
        text.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Fails with Windows' error `code` the first `times` times.
    fn busy(times: u32, code: i32) -> (io::Result<()>, u32) {
        let mut calls = 0;
        let result = retry(held_on_windows, || {
            calls += 1;
            match calls > times {
                true => Ok(()),
                false => Err(io::Error::from_raw_os_error(code)),
            }
        });
        (result, calls)
    }

    #[test]
    fn a_file_held_for_a_moment_is_tried_again() {
        for code in [5, 32, 33] {
            let (result, calls) = busy(2, code);
            assert!(result.is_ok(), "error {code}");
            assert_eq!(calls, 3);
        }
    }

    #[test]
    fn a_file_held_for_good_is_given_up_on() {
        let start = std::time::Instant::now();
        let (result, calls) = busy(u32::MAX, 32);
        assert_eq!(result.unwrap_err().raw_os_error(), Some(32));
        assert_eq!(calls, 6);
        assert!(start.elapsed() >= PAUSE * RETRIES);
    }

    #[test]
    fn errors_that_stay_are_not_tried_again() -> Result<()> {
        // Not found, write protected, disk full, already there.
        for code in [2, 19, 112, 183] {
            assert_eq!(busy(u32::MAX, code).1, 1, "error {code}");
        }
        let denied = io::Error::from_raw_os_error(5);
        let dir = tempfile::tempdir()?;
        assert!(!may_pass(&denied, dir.path()));
        let file = dir.path().join("file");
        fs::write(&file, "")?;
        assert!(may_pass(&denied, &file));
        let mut readonly = fs::metadata(&file)?.permissions();
        readonly.set_readonly(true);
        fs::set_permissions(&file, readonly)?;
        assert!(!may_pass(&denied, &file));
        Ok(())
    }

    #[test]
    fn a_rename_that_fails_leaves_the_target_and_no_temporary_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("in the way");
        fs::create_dir(&target)?;
        fs::write(target.join("kept"), "kept")?;
        let mut out = temp_beside(&target)?;
        out.write_all(b"new")?;
        assert!(replace(out, &target).is_err());
        assert_eq!(fs::read(target.join("kept"))?, b"kept");
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_group_that_cannot_be_kept_gets_no_more_than_others() {
        assert_eq!(without_group(0o660), 0o600);
        assert_eq!(without_group(0o664), 0o644);
        assert_eq!(without_group(0o604), 0o644);
    }
}
