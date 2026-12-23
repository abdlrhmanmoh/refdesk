//! Runs the built binary for the behaviour that needs no window.

use refdesk_core::archive::Index;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::{TempDir, tempdir};

const PNG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/camera.png");
const BOARD: &str = "new.refdesk";

fn refdesk(dir: &TempDir) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_refdesk"));
    cmd.current_dir(dir.path())
        .env("REFDESK_HOME", dir.path().join("home"))
        // Also where no variable says that there is no display.
        .env("REFDESK_NO_DIALOG", "1")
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

fn fails(dir: &TempDir, args: &[&str]) {
    let out = run(dir, args);
    assert!(!out.status.success(), "{args:?}: {out:?}");
}

fn read(dir: &TempDir, board: &str) -> Value {
    serde_json::from_slice(&ok(dir, &["-b", board, "--read"])).unwrap()
}

/// Everything in the test directory, apart from Refdesk's own data.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "home")
        .collect();
    names.sort();
    names
}

/// One `mcp --headless` session making these tool calls.
fn mcp(dir: &TempDir, board: &str, calls: &[(&str, Value)]) -> Vec<Value> {
    let mut child = refdesk(dir)
        .args(["mcp", "--headless", board])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut request = |id: usize, method: &str, params: Value| {
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(input, "{message}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert!(
            reply["id"] == id && reply["result"]["isError"] != true,
            "{reply}"
        );
        reply["result"].clone()
    };
    request(
        0,
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": {},
               "clientInfo": {"name": "test", "version": "1"}}),
    );
    let replies = calls
        .iter()
        .enumerate()
        .map(|(n, (tool, args))| {
            let result = request(
                n + 1,
                "tools/call",
                json!({"name": tool, "arguments": args}),
            );
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
        })
        .collect();
    drop(input);
    assert!(child.wait().unwrap().success());
    replies
}

#[test]
fn import_creates_a_packed_board_that_reopens() {
    let dir = tempdir().unwrap();
    let stdout = ok(
        &dir,
        &[
            "-b", BOARD, "--import", PNG, "--render", "out.png", "--read",
        ],
    );
    let state: Value = serde_json::from_slice(&stdout).unwrap();
    assert_eq!(
        (&state["storage"], &state["total"]),
        (&json!("zip"), &json!(1))
    );
    assert!(dir.path().join(BOARD).is_file());
    let png = fs::read(dir.path().join("out.png")).unwrap();
    assert!(png.starts_with(b"\x89PNG"));
    assert_eq!(read(&dir, BOARD)["items"][0]["kind"], "image");
}

#[test]
fn failures_and_reads_leave_nothing_behind() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("bad.txt"), "not a picture").unwrap();
    fs::write(
        dir.path().join("bad.json"),
        r#"[{"op":"delete","ids":[99]}]"#,
    )
    .unwrap();
    let before = names(dir.path());
    fails(&dir, &["-b", BOARD, "--import", PNG, "--import", "bad.txt"]);
    fails(&dir, &["-b", BOARD, "--import", PNG, "--run", "bad.json"]);
    fails(&dir, &["-b", BOARD, "--import", PNG, "--render", "out.jpg"]);
    fails(&dir, &["-b", BOARD]);
    fails(&dir, &["-b", BOARD, "--render", "out.png"]);
    fails(&dir, &["-b", "folder", "--import", PNG]);
    fails(&dir, &["-b", "missing/new.refdesk", "--import", PNG]);
    fails(&dir, &["mcp", "--headless", "missing/new.refdesk"]);
    assert_eq!(names(dir.path()), before);
}

#[test]
fn a_failed_job_leaves_an_existing_board_alone() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("bad.txt"), "not a picture").unwrap();
    ok(&dir, &["-b", BOARD, "--import", PNG]);
    ok(&dir, &["unpack", BOARD, "folder"]);
    let images = dir.path().join("folder/images");
    for (board, saved) in [(BOARD, BOARD), ("folder", "folder/board.json")] {
        let before = fs::read(dir.path().join(saved)).unwrap();
        fails(&dir, &["-b", board, "--import", PNG, "--import", "bad.txt"]);
        assert!(
            fs::read(dir.path().join(saved)).unwrap() == before,
            "{board}"
        );
        assert_eq!(
            names(&images).iter().filter(|n| *n != ".previews").count(),
            1
        );
    }
    // Rendering never writes over a file.
    fails(&dir, &["-b", BOARD, "--render", "bad.txt"]);
    fs::write(dir.path().join("taken.png"), "mine").unwrap();
    fails(&dir, &["-b", BOARD, "--render", "taken.png"]);
    assert_eq!(fs::read(dir.path().join("taken.png")).unwrap(), b"mine");
}

#[test]
fn scripts_find_files_beside_them() {
    let dir = tempdir().unwrap();
    let inputs = dir.path().join("inputs");
    fs::create_dir(&inputs).unwrap();
    fs::copy(PNG, inputs.join("camera.png")).unwrap();
    fs::write(
        inputs.join("ops.json"),
        r#"[{"op":"image","path":"camera.png","x":0,"y":0}]"#,
    )
    .unwrap();
    // Only the board state reaches stdout, not the edit's reply.
    let stdout = ok(&dir, &["-b", BOARD, "--run", "inputs/ops.json", "--read"]);
    let state: Value = serde_json::from_slice(&stdout).unwrap();
    assert_eq!(state["total"], 1);
}

#[test]
fn headless_mcp_creates_and_saves() {
    let dir = tempdir().unwrap();
    // A session without edits still leaves a board that opens.
    mcp(&dir, BOARD, &[]);
    assert!(dir.path().join(BOARD).is_file());
    assert_eq!(read(&dir, BOARD)["total"], 0);

    let note = json!({"ops": [{"op": "note", "x": 10, "y": 20, "text": "kept"}]});
    let replies = mcp(
        &dir,
        BOARD,
        &[("board_edit", note), ("board_read", json!({}))],
    );
    assert_eq!(replies[1]["total"], 1);
    let state = read(&dir, BOARD);
    assert_eq!(state["items"][0]["text"], "kept");
    let index = Index::parse(File::open(dir.path().join(BOARD)).unwrap()).unwrap();
    assert_eq!(json!(index.preview_revision), state["revision"]);
}

#[test]
fn build_takes_the_files_of_a_folder_and_says_what_it_leaves_out() {
    let dir = tempdir().unwrap();
    let refs = dir.path().join("refs");
    fs::create_dir(&refs).unwrap();
    fs::copy(PNG, refs.join("a.png")).unwrap();
    let said = |board: &str| {
        let out = run(&dir, &["build", board, "refs"]);
        assert!(out.status.success(), "{out:?}");
        assert!(out.stdout.is_empty());
        assert_eq!(read(&dir, board)["total"], 1);
        String::from_utf8(out.stderr).unwrap()
    };
    assert_eq!(said("none.refdesk"), "");
    // Only the folder itself is looked into, so what is in these is not counted.
    fs::create_dir_all(refs.join("hands/left")).unwrap();
    fs::copy(PNG, refs.join("hands/b.png")).unwrap();
    assert!(said("one.refdesk").starts_with("Left out 1 subfolder:"));
    fs::create_dir(refs.join("feet")).unwrap();
    assert!(said("two.refdesk").starts_with("Left out 2 subfolders:"));
}
