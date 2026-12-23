//! Everything that differs between Linux, macOS and Windows lives here.
//! The rest of the engine must not use `std::os`, OS environment variables or raw syscalls.
use anyhow::{Context, Result};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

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

fn temp_name() -> tempfile::Builder<'static, 'static> {
    let mut b = tempfile::Builder::new();
    b.prefix(".refdesk-save-");
    b
}
pub fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}
pub fn temp_beside(path: &Path) -> Result<NamedTempFile> {
    Ok(temp_name().tempfile_in(parent(path))?)
}
/// A writable copy next to the original. Copy-on-write on Btrfs, XFS and APFS;
/// a full copy, slower but just as crash-safe, everywhere else.
pub fn clone_beside(path: &Path) -> Result<NamedTempFile> {
    let mut src = File::open(path)?;
    #[cfg(target_os = "macos")]
    {
        let cloned = temp_name().make_in(parent(path), |to| {
            rustix::fs::fclonefileat(&src, rustix::fs::CWD, to, rustix::fs::CloneFlags::empty())?;
            File::options().read(true).write(true).open(to)
        });
        if let Ok(out) = cloned {
            return Ok(out);
        }
    }
    let mut out = temp_beside(path)?;
    #[cfg(target_os = "linux")]
    if rustix::fs::ioctl_ficlone(out.as_file(), &src).is_ok() {
        return Ok(out);
    }
    std::io::copy(&mut src, out.as_file_mut())?;
    Ok(out)
}

/// Atomically replace `path`, which the app itself still has open for reading.
pub fn replace(out: NamedTempFile, path: &Path) -> Result<()> {
    #[cfg(unix)]
    out.persist(path)?;
    // MoveFileEx, which tempfile uses, refuses to replace an open file. std's
    // rename then asks for POSIX semantics, which NTFS allows as long as every
    // handle shares deletion, as File::open and tempfile's reopen do. Other
    // file systems may still refuse; the save then fails and the file stays.
    #[cfg(windows)]
    {
        let (file, tmp) = out.keep()?;
        drop(file);
        if let Err(e) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
    }
    sync_parent(path);
    Ok(())
}
/// Make a rename durable. Windows cannot open directories as files.
pub fn sync_parent(path: &Path) {
    if cfg!(unix)
        && let Err(e) = File::open(parent(path)).and_then(|d| d.sync_all())
    {
        eprintln!("Directory sync: {e}")
    }
}
/// Move a finished directory into place without overwriting anything.
pub fn move_new(from: &Path, to: &Path) -> Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        from,
        rustix::fs::CWD,
        to,
        rustix::fs::RenameFlags::NOREPLACE,
    )?;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        anyhow::ensure!(!to.try_exists()?, "destination already exists");
        fs::rename(from, to)?;
    }
    Ok(())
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
