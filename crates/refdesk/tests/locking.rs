//! One writer per project, with real processes. The lock files and their
//! places are those of the GTK editor, which shares boards with this build.

use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio},
};
use tempfile::{TempDir, tempdir};

const PNG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/camera.png");
const BOARD: &str = "study.refdesk";

fn refdesk(dir: &TempDir) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_refdesk"));
    cmd.current_dir(dir.path())
        .env("REFDESK_HOME", dir.path().join("home"))
        // Also where no variable says that there is no display.
        .env("REFDESK_NO_DIALOG", "1")
        // Nothing here may reach a desktop.
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env_remove("DBUS_SESSION_BUS_ADDRESS");
    cmd
}

fn run(dir: &TempDir, args: &[&str]) -> Output {
    refdesk(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn ok(dir: &TempDir, args: &[&str]) -> Vec<u8> {
    let out = run(dir, args);
    assert!(out.status.success(), "{args:?}: {out:?}");
    out.stdout
}

fn refused(dir: &TempDir, args: &[&str]) {
    let out = run(dir, args);
    assert!(!out.status.success(), "{args:?}: {out:?}");
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        error.contains("Project is already open or locked"),
        "{args:?}: {error}"
    );
}

fn read(dir: &TempDir, board: &str) -> Value {
    serde_json::from_slice(&ok(dir, &["-b", board, "--read"])).unwrap()
}

fn note(text: &str) -> Value {
    json!({"ops": [{"op": "note", "x": 10, "y": 20, "text": text}]})
}

/// A running `mcp --headless`, killed if a test gives up on it.
struct Mcp {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    id: u64,
}
impl Mcp {
    fn spawn(dir: &TempDir, board: &str) -> Self {
        let mut child = refdesk(dir)
            .args(["mcp", "--headless", board])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            id: 0,
        }
    }
    /// The reply, or `None` when the process has given up.
    fn request(&mut self, method: &str, params: Value) -> Option<Value> {
        self.id += 1;
        let message = json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params});
        writeln!(self.input.as_mut().unwrap(), "{message}").ok()?;
        let mut line = String::new();
        if self.output.read_line(&mut line).unwrap() == 0 {
            return None;
        }
        let mut reply: Value = serde_json::from_str(&line).unwrap();
        assert!(
            reply["id"] == self.id && reply["result"]["isError"] != true,
            "{reply}"
        );
        Some(reply["result"].take())
    }
    fn hello(&mut self) -> bool {
        let params = json!({"protocolVersion": "2025-11-25", "capabilities": {},
                            "clientInfo": {"name": "test", "version": "1"}});
        self.request("initialize", params).is_some()
    }
    /// Once this returns, the session holds its board.
    fn open(dir: &TempDir, board: &str) -> Self {
        let mut mcp = Self::spawn(dir, board);
        assert!(mcp.hello(), "mcp --headless {board} did not start");
        mcp
    }
    fn call(&mut self, tool: &str, args: Value) -> Value {
        let result = self
            .request("tools/call", json!({"name": tool, "arguments": args}))
            .unwrap();
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    fn close(mut self) {
        drop(self.input.take());
        assert!(self.child.wait().unwrap().success());
    }
    fn kill(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
    /// The error of a session that ended without serving.
    fn failure(mut self) -> String {
        drop(self.input.take());
        let mut error = String::new();
        std::io::Read::read_to_string(self.child.stderr.as_mut().unwrap(), &mut error).unwrap();
        assert!(!self.child.wait().unwrap().success(), "{error}");
        error
    }
}
impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A packed board and a folder board, each holding one picture.
fn boards(dir: &TempDir) -> [(&'static str, &'static str, &'static str); 2] {
    ok(dir, &["-b", BOARD, "--import", PNG]);
    ok(dir, &["unpack", BOARD, "folder"]);
    // Board, the file a save replaces, and the GTK editor's lock for it.
    [
        (BOARD, BOARD, ".study.refdesk.lock"),
        ("folder", "folder/board.json", "folder/.refdesk.lock"),
    ]
}

/// Every file below `dir`, with its content.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut dirs = vec![dir.to_owned()];
    while let Some(next) = dirs.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            let name = path
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                out.push((name, Vec::new()));
                dirs.push(path);
            } else if name.ends_with(".lock") {
                // Windows lets nobody read it while it is held.
                out.push((name, Vec::new()));
            } else {
                out.push((name, fs::read(path).unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn a_second_writer_is_refused() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("note.json"), note("late").to_string()).unwrap();
    for (board, saved, lock) in boards(&dir) {
        let mut owner = Mcp::open(&dir, board);
        assert!(dir.path().join(lock).is_file(), "{lock}");
        // The save replaces the file; the lock must outlive that.
        owner.call("board_edit", note("kept"));
        let before = fs::read(dir.path().join(saved)).unwrap();
        refused(&dir, &["-b", board, "--import", PNG]);
        refused(&dir, &["-b", board, "--run", "note.json"]);
        refused(&dir, &["mcp", "--headless", board]);
        refused(&dir, &[board]);
        assert!(fs::read(dir.path().join(saved)).unwrap() == before);
        assert_eq!(owner.call("board_read", json!({}))["total"], 2);
        owner.close();
    }
    // `board.json` names the same project as its folder.
    let owner = Mcp::open(&dir, "folder/board.json");
    refused(&dir, &["mcp", "--headless", "folder"]);
    assert_eq!(read(&dir, "folder/board.json")["total"], 2);
    owner.close();
}

#[cfg(unix)]
#[test]
fn a_link_to_a_board_shares_its_lock_and_stays_a_link() {
    let dir = tempdir().unwrap();
    ok(&dir, &["-b", BOARD, "--import", PNG]);
    fs::create_dir(dir.path().join("elsewhere")).unwrap();
    let link = dir.path().join("elsewhere/link.refdesk");
    std::os::unix::fs::symlink(dir.path().join(BOARD), &link).unwrap();
    let mut owner = Mcp::open(&dir, "elsewhere/link.refdesk");
    refused(&dir, &["mcp", "--headless", BOARD]);
    owner.call("board_edit", note("through the link"));
    owner.close();
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(read(&dir, BOARD)["total"], 2);
}

/// The GTK editor takes a `flock` or `LockFileEx` on the same file.
#[test]
fn a_lock_held_like_the_gtk_editor_does_is_honoured() {
    let dir = tempdir().unwrap();
    for (board, _, lock) in boards(&dir) {
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.path().join(lock))
            .unwrap();
        file.try_lock().unwrap();
        refused(&dir, &["-b", board, "--import", PNG]);
        refused(&dir, &["mcp", "--headless", board]);
        assert_eq!(read(&dir, board)["total"], 1);
        drop(file);
        ok(&dir, &["-b", board, "--import", PNG]);
    }
}

#[test]
fn read_only_jobs_run_beside_a_writer_and_write_nothing() {
    let dir = tempdir().unwrap();
    for (n, (board, _, _)) in boards(&dir).into_iter().enumerate() {
        let mut owner = Mcp::open(&dir, board);
        owner.call("board_edit", note("saved"));
        // Neither a missing folder nor a missing preview is filled in.
        let project = dir.path().join(board);
        if project.is_dir() {
            let _ = fs::remove_dir_all(project.join(".previews"));
        }
        let state = || match project.is_dir() {
            true => snapshot(&project),
            false => vec![(String::new(), fs::read(&project).unwrap())],
        };
        let before = state();
        assert_eq!(read(&dir, board)["total"], 2);
        ok(&dir, &["-b", board, "--render", &format!("{n}.png")]);
        ok(&dir, &["unpack", board, &format!("unpacked-{n}")]);
        ok(&dir, &["pack", board, &format!("packed-{n}.refdesk")]);
        assert!(state() == before, "{board} was written to");
        assert_eq!(read(&dir, &format!("unpacked-{n}"))["total"], 2);
        assert_eq!(read(&dir, &format!("packed-{n}.refdesk"))["total"], 2);
        owner.close();
    }
}

#[test]
fn reading_a_folder_without_pictures_creates_nothing() {
    let dir = tempdir().unwrap();
    let folder = dir.path().join("bare");
    fs::create_dir(&folder).unwrap();
    assert_eq!(read(&dir, "bare")["total"], 0);
    assert_eq!(snapshot(&folder), []);
}

#[test]
fn the_lock_is_free_after_a_normal_exit_and_after_a_kill() {
    let dir = tempdir().unwrap();
    for (board, _, lock) in boards(&dir) {
        Mcp::open(&dir, board).close();
        ok(&dir, &["-b", board, "--import", PNG]);
        // A one-shot job lets go too.
        let mut owner = Mcp::open(&dir, board);
        owner.call("board_edit", note("before the crash"));
        owner.kill();
        assert!(dir.path().join(lock).is_file(), "the lock file stays");
        let mut next = Mcp::open(&dir, board);
        assert_eq!(next.call("board_read", json!({}))["total"], 3);
        next.close();
        ok(&dir, &["-b", board, "--import", PNG]);
    }
}

#[test]
fn two_sessions_on_a_new_board_give_one_owner() {
    let dir = tempdir().unwrap();
    for n in 0..8 {
        for board in [format!("new-{n}.refdesk"), format!("folder-{n}")] {
            let mut both = [Mcp::spawn(&dir, &board), Mcp::spawn(&dir, &board)];
            let [first, second] = &mut both;
            // Both are started before either is asked anything.
            let served = [first.hello(), second.hello()];
            assert_eq!(
                served.iter().filter(|s| **s).count(),
                1,
                "{board}: {served:?}"
            );
            for (mcp, served) in both.into_iter().zip(served) {
                if served {
                    mcp.close();
                } else {
                    let error = mcp.failure();
                    assert!(
                        error.contains("Project is already open or locked"),
                        "{error}"
                    );
                }
            }
            assert_eq!(read(&dir, &board)["total"], 0);
        }
    }
}

#[test]
fn a_missing_board_is_an_error_and_is_not_created() {
    let dir = tempdir().unwrap();
    for args in [
        &["missing.refdesk"][..],
        &["missing.pur"],
        &["missing/board.json"],
        &["pack", "missing.refdesk", "out.refdesk"],
        &["unpack", "missing.refdesk", "out"],
    ] {
        let out = run(&dir, args);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && error.contains("No board at"),
            "{args:?}: {error}"
        );
    }
    assert!(snapshot(dir.path()).is_empty());
}

/// Only where removing the display variables keeps a window from appearing.
#[cfg(target_os = "linux")]
#[test]
fn the_window_makes_the_default_board_and_notes_a_named_one() {
    let dir = tempdir().unwrap();
    let out = run(&dir, &[]);
    assert!(!out.status.success(), "there is no display: {out:?}");
    let home = dir.path().join("home");
    assert!(home.join("Workspace.refdesk").is_file(), "{out:?}");
    assert!(home.join(".Workspace.refdesk.lock").is_file(), "{out:?}");
    // The lock the GTK window holds for this data folder.
    assert!(home.join("board.lock").is_file(), "{out:?}");

    ok(&dir, &["-b", BOARD, "--import", PNG]);
    assert!(!home.join("active.json").exists(), "jobs note nothing");
    let out = run(&dir, &[BOARD]);
    assert!(!out.status.success(), "there is no display: {out:?}");
    let note = fs::read(home.join("active.json")).unwrap();
    let last: std::path::PathBuf = serde_json::from_slice(&note).unwrap();
    assert!(last.is_absolute() && last.ends_with(BOARD), "{last:?}");
}

#[test]
fn a_pureref_board_is_converted_once_into_a_locked_project() {
    let dir = tempdir().unwrap();
    let pur = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../refdesk-pur/tests/fixtures/v1.pur"
    );
    fs::copy(pur, dir.path().join("old.pur")).unwrap();
    let owner = Mcp::open(&dir, "old.pur");
    assert!(dir.path().join("old.refdesk").is_file());
    refused(&dir, &["mcp", "--headless", "old.refdesk"]);
    owner.close();
    let again = run(&dir, &["-b", "old.pur", "--read"]);
    let error = String::from_utf8_lossy(&again.stderr);
    assert!(error.contains("already exists"), "{error}");
}
