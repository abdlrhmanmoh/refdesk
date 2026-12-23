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

/// One tool call to a headless server started with `args`: its answer, or why not.
fn one_call(dir: &TempDir, args: &[&str], tool: &str, arguments: Value) -> Result<Value, String> {
    let mut child = refdesk(dir)
        .args(["mcp", "--headless"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": tool, "arguments": arguments}});
    writeln!(child.stdin.take().unwrap(), "{message}").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    match reply["result"]["isError"] == true {
        true => Err(text.to_owned()),
        false => Ok(serde_json::from_str(text).unwrap()),
    }
}

#[test]
fn headless_mcp_reads_only_the_folder_of_the_board_and_those_allowed() {
    let dir = tempdir().unwrap();
    for folder in ["boards/refs", "pics/sub", "pics2"] {
        fs::create_dir_all(dir.path().join(folder)).unwrap();
        fs::copy(PNG, dir.path().join(folder).join("a.png")).unwrap();
    }
    let board = "boards/new.refdesk";
    let add = |args: &[&str], path: &str| {
        let path = dir.path().join(path);
        one_call(&dir, args, "board_add_image", json!({"path": path}))
            .map_err(|e| e.replace(&path.display().to_string(), "FILE"))
    };
    add(&[board], "boards/refs/a.png").unwrap();
    let refused = add(&[board], "pics/sub/a.png").unwrap_err();
    assert!(
        refused.contains("--allow FOLDER") && refused.contains("FILE"),
        "{refused}"
    );
    // Whether there is such a file is not said.
    assert_eq!(add(&[board], "pics/sub/none.png").unwrap_err(), refused);
    assert_eq!(
        add(&[board], "boards/../pics/sub/a.png").unwrap_err(),
        refused
    );
    #[cfg(unix)]
    {
        let link = dir.path().join("boards/link.png");
        std::os::unix::fs::symlink(dir.path().join("pics2/a.png"), link).unwrap();
        assert_eq!(add(&[board], "boards/link.png").unwrap_err(), refused);
    }

    let allowed = [board, "--allow", "pics", "--allow", "boards"];
    add(&allowed, "pics/sub/a.png").unwrap();
    assert_eq!(add(&allowed, "pics2/a.png").unwrap_err(), refused);
    let ops = |name: &str| {
        let at = |path: &str| {
            let path = dir.path().join(path);
            json!({"op": "image", "path": path, "x": 0, "y": 0})
        };
        json!({"ops": [at("pics/sub/a.png"), at(name)]})
    };
    let why = one_call(&dir, &allowed, "board_edit", ops("pics2/a.png")).unwrap_err();
    assert!(
        why.starts_with("Operation 2 (image): Refdesk may not read"),
        "{why}"
    );
    one_call(&dir, &allowed, "board_edit", ops("pics/sub/a.png")).unwrap();
    // Two alone and two in one batch; what was refused left nothing.
    assert_eq!(read(&dir, board)["total"], 4);
    // The person's own jobs read what the person can.
    ok(&dir, &["-b", board, "--import", "pics2/a.png"]);

    for args in [
        &["mcp", "--headless", board, "--allow"][..],
        &["mcp", "--headless", board, "--allow", "none"],
        &["mcp", "--headless", board, "--allow", "pics/sub/a.png"],
        &["mcp", "--headless", board, "pics"],
        &["mcp", "--allow", "pics"],
    ] {
        fails(&dir, args);
    }
}
