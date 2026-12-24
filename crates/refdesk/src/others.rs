//! The other Refdesk windows of this person. Each listens on a socket of its own,
//! beside the one for AIs, for three things: to come forward if it has a certain
//! board, that the settings have changed, and to let go of the socket for AIs.
//! Nothing about a board can be learned or changed here.

use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

/// A window that hangs must not hold up the others for longer.
const PATIENCE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    /// Come forward if you show this board. The token is what the desktop gave the
    /// program that was started, to pass on.
    Board(PathBuf, Option<String>),
    /// Read the settings again.
    Settings,
    /// Let another window have the socket for AIs.
    LetGo,
}

impl Wish {
    fn write(&self) -> String {
        let wish = match self {
            Self::Board(path, token) => json!({"board": path.to_string_lossy(), "token": token}),
            Self::Settings => json!({"settings": true}),
            Self::LetGo => json!({"let_go": true}),
        };
        format!("{wish}\n")
    }

    fn read(line: &str) -> Option<Self> {
        let wish: Value = serde_json::from_str(line).ok()?;
        if let Some(path) = wish["board"].as_str() {
            let token = wish["token"].as_str().map(str::to_owned);
            Some(Self::Board(path.into(), token))
        } else if wish["settings"] == true {
            Some(Self::Settings)
        } else {
            (wish["let_go"] == true).then_some(Self::LetGo)
        }
    }
}

/// This window's end. Dropping it takes the socket away.
pub struct Ear {
    path: PathBuf,
    closed: Arc<AtomicBool>,
}

impl Ear {
    /// Listen in `dir`. `hear` runs on a thread of its own and says whether the wish
    /// is one for this window.
    pub fn open(dir: &Path, hear: impl Fn(Wish) -> bool + Send + 'static) -> io::Result<Self> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("window-{}-{number}.sock", std::process::id()));
        let _ = fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        let closed = Arc::new(AtomicBool::new(false));
        let done = closed.clone();
        thread::Builder::new().spawn(move || {
            while let Ok((stream, _)) = listener.accept() {
                if done.load(Ordering::SeqCst) {
                    return;
                }
                let _ = answer(stream, &hear);
            }
        })?;
        Ok(Self { path, closed })
    }

    /// Tell every other window, without waiting for what they say.
    pub fn tell_later(&self, wish: Wish) {
        let own = self.path.clone();
        thread::spawn(move || own.parent().map(|dir| tell(dir, &wish, Some(&own))));
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = fs::remove_file(&self.path);
        // Its thread ends with the process, or with whatever comes next.
    }
}

fn answer(mut stream: UnixStream, hear: &impl Fn(Wish) -> bool) -> io::Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let mut line = String::new();
    BufReader::new((&mut stream).take(64 << 10)).read_line(&mut line)?;
    let yes = Wish::read(&line).is_some_and(hear);
    stream.write_all(if yes { b"yes\n" } else { b"no\n" })
}

/// Tell every window that listens in `dir`, for a program that has none yet.
pub fn tell_all(dir: &Path, wish: &Wish) -> bool {
    tell(dir, wish, None)
}

fn tell(dir: &Path, wish: &Wish, own: Option<&Path>) -> bool {
    let mut any = false;
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, name) = (entry.path(), entry.file_name());
        let name = name.to_string_lossy();
        if !name.starts_with("window-") || !name.ends_with(".sock") || Some(&*path) == own {
            continue;
        }
        match UnixStream::connect(&path) {
            Ok(stream) => any |= ask(stream, wish).unwrap_or(false),
            // Left behind by a window that was killed.
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                let _ = fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
    any
}

fn ask(mut stream: UnixStream, wish: &Wish) -> io::Result<bool> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    stream.write_all(wish.write().as_bytes())?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    Ok(line == "yes\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn every_other_window_hears_a_wish() {
        let dir = tempfile::tempdir().unwrap();
        let heard: Arc<Mutex<Vec<(usize, Wish)>>> = Arc::default();
        let ears = [0, 1, 2].map(|n| {
            let heard = heard.clone();
            let hear = move |wish: Wish| {
                heard.lock().unwrap().push((n, wish.clone()));
                wish == Wish::Board("/2.refdesk".into(), Some("t".into())) && n == 2
            };
            Ear::open(dir.path(), hear).unwrap()
        });
        assert!(!tell(dir.path(), &Wish::Settings, Some(&ears[0].path)));
        let mut said = std::mem::take(&mut *heard.lock().unwrap());
        said.sort_by_key(|h| h.0);
        assert_eq!(said, [(1, Wish::Settings), (2, Wish::Settings)]);
        let board = |n: u8| Wish::Board(format!("/{n}.refdesk").into(), Some("t".into()));
        assert!(tell_all(dir.path(), &board(2)));
        assert!(!tell_all(dir.path(), &board(1)));
        drop(ears);
        assert!(!tell_all(dir.path(), &board(2)));
    }

    #[cfg(unix)]
    #[test]
    fn what_a_killed_window_left_is_cleared_away() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("window-1-0.sock");
        drop(UnixListener::bind(&left).unwrap());
        fs::write(dir.path().join("window-notes.txt"), "mine").unwrap();
        assert!(!tell_all(dir.path(), &Wish::LetGo));
        assert!(!left.exists() && dir.path().join("window-notes.txt").exists());
        // Nonsense is a no, not the end of the window.
        let ear = Ear::open(dir.path(), |_| true).unwrap();
        for nonsense in ["", "{}\n", "[1]\n", "\u{1}\n"] {
            let mut stream = UnixStream::connect(&ear.path).unwrap();
            stream.write_all(nonsense.as_bytes()).unwrap();
            drop(stream);
        }
        assert!(tell_all(dir.path(), &Wish::LetGo));
    }
}
