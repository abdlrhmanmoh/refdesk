//! One editor per project. These are the lock files of the GTK editor, which
//! shares boards and data folders with this build: the same names in the same
//! places, locked whole with `File::try_lock` (`flock`, or `LockFileEx` on
//! Windows). The system drops a lock with the process, so a crash leaves only
//! an empty file behind.
use crate::platform;
use anyhow::{Context, Result, anyhow};
use std::{
    ffi::OsString,
    fs::{File, TryLockError},
    path::{Path, PathBuf},
    sync::Arc,
};

/// Unlocked by hand: closing the file frees the lock only once every copy of the
/// handle is closed, as one in a process being started is for a moment, and
/// Windows may then free it late.
struct Held(File);
impl Drop for Held {
    fn drop(&mut self) {
        // Closing frees it too, so a failure here loses nothing.
        let _ = self.0.unlock();
    }
}

/// The right to write one project, held until the last clone is dropped.
#[derive(Clone)]
pub struct Lock {
    target: PathBuf,
    _file: Arc<Held>,
}
impl Lock {
    /// The project: an absolute path with links resolved. Saves go here, so that
    /// they replace the file the lock is for and not a link to it.
    pub fn path(&self) -> &Path {
        &self.target
    }
}

/// `board.json` names the folder it is in.
pub(crate) fn target(path: &Path) -> Result<PathBuf> {
    if !path.try_exists()? {
        // A packed board that is about to be created.
        let name = path.file_name().context("Invalid project path")?;
        return Ok(platform::canonical(platform::parent(path))?.join(name));
    }
    let mut target = platform::canonical(path)?;
    if target.file_name().is_some_and(|n| n == "board.json") && target.is_file() {
        target.pop();
    }
    Ok(target)
}

/// The lock is a file of its own, because a save replaces the project file:
/// `.refdesk.lock` in a folder, `.NAME.lock` beside a packed file. It is never
/// deleted, as another process may already have opened it.
fn sidecar(target: &Path) -> Result<PathBuf> {
    if target.is_dir() {
        return Ok(target.join(".refdesk.lock"));
    }
    let mut name = OsString::from(".");
    name.push(target.file_name().context("Invalid project path")?);
    name.push(".lock");
    Ok(target.with_file_name(name))
}

fn open(path: &Path) -> std::io::Result<File> {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

/// Lock a project folder or `.refdesk` file, or the place a new one will take.
/// Fails at once when someone else holds it.
pub fn project(path: &Path) -> Result<Lock> {
    let target = target(path)?;
    let sidecar = sidecar(&target)?;
    let cannot = || format!("Cannot open project lock {}", sidecar.display());
    let file = open(&sidecar).with_context(cannot)?;
    match file.try_lock() {
        Ok(()) => {
            // Nobody else is saving this board now.
            platform::remove_leftovers(&target);
            Ok(Lock {
                target,
                _file: Arc::new(Held(file)),
            })
        }
        Err(TryLockError::WouldBlock) => Err(anyhow!(
            "Project is already open or locked: {}. Close the Refdesk window or MCP session that has it first.",
            target.display()
        )),
        Err(TryLockError::Error(e)) => Err(e).with_context(cannot),
    }
}

/// `board.lock` in the data folder. The GTK window holds it and takes over the
/// live socket, so it must not start while a window here serves that socket.
/// `None` when another window has it already.
pub fn window(data_dir: &Path) -> Option<File> {
    std::fs::create_dir_all(data_dir).ok()?;
    let file = open(&data_dir.join("board.lock")).ok()?;
    file.try_lock().ok()?;
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Board;
    use std::sync::mpsc;

    #[test]
    fn the_names_are_the_gtk_editors_and_the_last_holder_frees_them() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder)?;
        std::fs::write(folder.join("board.json"), "{}")?;
        let held = project(&folder.join("board.json"))?;
        assert!(folder.join(".refdesk.lock").is_file());
        assert!(project(&folder).is_err());
        let packed = project(&dir.path().join("new.refdesk"))?;
        assert!(dir.path().join(".new.refdesk.lock").is_file());
        let second = held.clone();
        drop(held);
        assert!(project(&folder).is_err());
        drop((second, packed));
        project(&folder)?;
        project(&dir.path().join("new.refdesk"))?;
        Ok(())
    }

    #[test]
    fn the_lock_is_free_at_once_though_a_copy_of_its_handle_lives() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let held = project(dir.path())?;
        let copy = held._file.0.try_clone()?;
        drop(held);
        project(dir.path())?;
        drop(copy);
        Ok(())
    }

    #[test]
    fn queued_saves_keep_the_lock_after_the_board_is_gone() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut board = Board::open(dir.path().to_owned())?;
        board.background_saves()?;
        let (go, wait) = mpsc::channel::<()>();
        board.after_save(move |_| {
            let _ = wait.recv();
        });
        // Dropping waits for the save thread, so it happens elsewhere.
        let closing = std::thread::spawn(move || drop(board));
        assert!(project(dir.path()).is_err());
        go.send(())?;
        closing.join().expect("dropping the board");
        project(dir.path())?;
        Ok(())
    }

    #[test]
    fn a_read_only_board_writes_nothing() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut board = Board::open_read_only(dir.path())?;
        assert!(board.save().is_err());
        assert!(board.checkpoint().is_err());
        assert!(board.set_background(Some("#112233")).is_err());
        assert_eq!(board.doc.background, None);
        assert!(board.storage.add("png", b"picture").is_err());
        assert!(board.storage.set_poster(1, b"still").is_err());
        assert_eq!(std::fs::read_dir(dir.path())?.count(), 0);
        assert!(Board::open_read_only(&dir.path().join("missing")).is_err());
        Ok(())
    }
}
