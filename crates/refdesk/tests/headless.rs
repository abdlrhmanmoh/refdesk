//! Runs the built binary for the behaviour that needs no window.

mod pdf;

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
    mcp_saying(dir, board, calls).0
}

/// The same, with what it said on stderr.
fn mcp_saying(dir: &TempDir, board: &str, calls: &[(&str, Value)]) -> (Vec<Value>, String) {
    let mut child = refdesk(dir)
        .args(["mcp", "--headless", board])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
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
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    (replies, String::from_utf8(out.stderr).unwrap())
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
fn reading_a_board_lists_all_of_it() {
    let dir = tempdir().unwrap();
    let line = |n: usize| json!({"op": "stroke", "points": [[n, 0], [n, 9], [n + 3, 12]]});
    let ops: Vec<Value> = (0..450).map(line).collect();
    fs::write(dir.path().join("ops.json"), json!(ops).to_string()).unwrap();
    ok(&dir, &["-b", BOARD, "--run", "ops.json"]);
    let state = read(&dir, BOARD);
    let items = state["items"].as_array().unwrap();
    assert_eq!((items.len(), &state["total"]), (450, &json!(450)));
    assert_eq!(items[449]["points"][2], json!([452.0, 12.0]));
}

/// `refdesk mcp` and the commands for the window say how to switch AIs on, and
/// a no in the settings also holds for a server without a window.
#[test]
fn an_ai_is_told_when_the_person_does_not_want_any() {
    let dir = tempdir().unwrap();
    let said = |args: &[&str]| -> String {
        let mut child = refdesk(&dir)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let read = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "board_read", "arguments": {}}});
        writeln!(child.stdin.take().unwrap(), "{read}").unwrap();
        let out = child.wait_with_output().unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let choose = |text: &str| fs::write(home.join("settings.json"), text).unwrap();
    let alone = ["mcp", "--headless", BOARD];
    // Nothing chosen: off in the window, and a server someone started works.
    assert!(said(&["mcp"]).contains("under Settings"));
    assert!(said(&alone).contains("revision"));
    let out = run(&dir, &["board_read"]);
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        !out.status.success() && error.contains("switched on, under Settings"),
        "{error}"
    );
    choose(r#"{"ai": false}"#);
    assert!(said(&["mcp"]).contains("under Settings"));
    assert!(said(&alone).contains("switched off"));
    choose(r#"{"ai": true}"#);
    assert!(said(&["mcp"]).contains("Refdesk is not open"));
    assert!(said(&alone).contains("revision"));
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

/// board.json inside a folder or file, through `unpack`.
fn document(dir: &TempDir, board: &str) -> Value {
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = dir.path().join(board);
    let folder = if path.is_dir() {
        path
    } else {
        let out = format!("unpacked-{n}");
        ok(dir, &["unpack", board, &out]);
        dir.path().join(out)
    };
    serde_json::from_slice(&fs::read(folder.join("board.json")).unwrap()).unwrap()
}

/// What a newer version wrote survives every command, and stderr tells it from
/// damage.
#[test]
fn a_board_from_a_newer_version_goes_through_every_command() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("ops.json"),
        r#"[{"op":"note","x":900,"y":0,"text":"added"}]"#,
    )
    .unwrap();
    ok(&dir, &["-b", BOARD, "--import", PNG]);
    ok(&dir, &["unpack", BOARD, "folder"]);
    let file = dir.path().join("folder/board.json");
    let mut doc = document(&dir, "folder");
    doc["glow"] = json!({"a": [1.5, null]});
    doc["next"] = json!(100);
    doc["items"][0]["glow"] = json!("x".repeat(5000));
    let hologram = json!({"id": 50, "kind": "hologram", "size": "big"});
    doc["items"]
        .as_array_mut()
        .unwrap()
        .insert(0, hologram.clone());
    fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
    let kept = |board: &str| {
        let now = document(&dir, board);
        assert_eq!(now["glow"], doc["glow"], "{board}");
        assert_eq!(now["items"][0], hologram, "{board}");
        assert_eq!(now["items"][1], doc["items"][1], "{board}");
        now["items"].as_array().unwrap().len()
    };
    let said = |out: &Output| {
        assert!(out.status.success(), "{out:?}");
        let said = String::from_utf8(out.stderr.clone()).unwrap();
        assert!(
            said.contains("1 item in ") && said.contains("made by a newer Refdesk"),
            "{said}"
        );
        assert!(!said.contains("damaged") && !said.contains("cannot be kept"));
    };

    said(&run(&dir, &["pack", "folder", "packed.refdesk"]));
    assert_eq!(kept("packed.refdesk"), 2);
    for board in ["folder", "packed.refdesk"] {
        said(&run(&dir, &["-b", board, "--run", "ops.json"]));
        assert_eq!(kept(board), 3);
        said(&run(&dir, &["-b", board, "--read"]));

        let note = json!({"ops": [{"op": "note", "x": 10, "y": 900, "text": "more"}]});
        let ids = json!({"ids": [doc["items"][1]["id"]]});
        let calls = [
            ("board_edit", note),
            ("board_read", json!({})),
            ("board_read", ids),
        ];
        let (replies, said) = mcp_saying(&dir, board, &calls);
        assert!(said.contains("made by a newer Refdesk"), "{said}");
        assert!(!said.contains("damaged"), "{said}");
        // An unknown item is counted but not listed; unknown fields are named
        // in a list and shown on request.
        let list = &replies[1];
        assert_eq!((&list["total"], &list["lost"]), (&json!(3), &json!(0)));
        assert_eq!(
            list["from_newer_refdesk"],
            json!({"items_not_shown": 1, "details_lost": 0})
        );
        assert_eq!(list["items"][0]["newer_fields"], json!(["glow"]));
        assert!(list["items"][0].get("glow").is_none());
        assert!(list["items"][1].get("newer_fields").is_none());
        assert_eq!(replies[2]["items"][0]["glow"], doc["items"][1]["glow"]);
        assert_eq!(kept(board), 4);
    }
    let found = names(&dir.path().join("folder"));
    assert!(found.iter().all(|n| !n.contains("copy")), "{found:?}");
    assert!(names(dir.path()).iter().all(|n| !n.contains("copy")));

    // Damage is said as damage, with the place of the original.
    let mut broken = document(&dir, "folder");
    let items = broken["items"].as_array_mut().unwrap();
    items.push(json!({"id": 60, "kind": "note"}));
    fs::write(&file, serde_json::to_vec(&broken).unwrap()).unwrap();
    let (replies, said) = mcp_saying(&dir, "folder", &[("board_read", json!({}))]);
    assert_eq!(replies[0]["lost"], 1);
    assert!(said.contains("1 damaged item in "), "{said}");
    assert!(!said.contains("The original is kept"), "nothing was saved");
    let out = run(&dir, &["-b", "folder", "--run", "ops.json"]);
    let said = String::from_utf8(out.stderr).unwrap();
    assert!(said.contains("1 damaged item in "), "{said}");
    assert!(said.contains("board (damaged copy).json"), "{said}");
    assert_eq!(kept("folder"), 5);
}

/// Files that only an unknown field names go into packed boards and out again.
#[test]
fn packing_takes_the_files_of_unknown_fields_along() {
    let dir = tempdir().unwrap();
    ok(&dir, &["-b", BOARD, "--import", PNG]);
    ok(&dir, &["unpack", BOARD, "folder"]);
    fs::copy(PNG, dir.path().join("folder/images/mask-1.png")).unwrap();
    let mut doc = document(&dir, "folder");
    doc["backdrop"] = json!({"file": "mask-1.png", "other": "gone-1.png"});
    let text = serde_json::to_vec(&doc).unwrap();
    fs::write(dir.path().join("folder/board.json"), text).unwrap();
    ok(&dir, &["pack", "folder", "packed.refdesk"]);
    ok(&dir, &["unpack", "packed.refdesk", "again"]);
    let mask = fs::read(dir.path().join("again/images/mask-1.png")).unwrap();
    assert_eq!(mask, fs::read(PNG).unwrap());
    assert_eq!(document(&dir, "again")["backdrop"], doc["backdrop"]);
}

/// The names of the pictures in what `--read` prints.
fn pictures(board: &Value) -> Vec<&str> {
    let items = board["items"].as_array().unwrap();
    items.iter().filter_map(|i| i["name"].as_str()).collect()
}

#[test]
fn the_pages_of_a_pdf_are_imported() {
    let dir = tempdir().unwrap();
    let pages = [pdf::page(1), pdf::bomb(), pdf::page(3)];
    fs::write(dir.path().join("a.pdf"), pdf::file(&pages, "")).unwrap();
    fs::write(dir.path().join("locked.pdf"), pdf::locked()).unwrap();
    fs::write(dir.path().join("long.pdf"), pdf::pages(201)).unwrap();
    let out = run(&dir, &["-b", BOARD, "--import", "a.pdf", "--read"]);
    assert!(out.status.success(), "{out:?}");
    let board = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(pictures(&board), ["a, page 1", "a, page 3"]);
    let said = String::from_utf8(out.stderr).unwrap();
    assert_eq!(said, "Not added: a.pdf (page 2 could not be read)\n");
    for (name, why) in [
        ("locked.pdf", "This PDF has a password."),
        ("long.pdf", "This PDF has 201 pages"),
    ] {
        let out = run(&dir, &["-b", BOARD, "--import", name]);
        assert!(!out.status.success());
        let said = String::from_utf8(out.stderr).unwrap();
        assert!(said.contains(why), "{said}");
    }
    assert_eq!(pictures(&read(&dir, BOARD)).len(), 2);

    fs::create_dir(dir.path().join("refs")).unwrap();
    fs::write(dir.path().join("refs/b.pdf"), pdf::pages(2)).unwrap();
    ok(&dir, &["build", "built.refdesk", "refs"]);
    assert_eq!(
        pictures(&read(&dir, "built.refdesk")),
        ["b, page 1", "b, page 2"]
    );
}

#[test]
fn an_ai_can_add_a_short_pdf() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.pdf"), pdf::pages(2)).unwrap();
    fs::write(dir.path().join("long.pdf"), pdf::pages(41)).unwrap();
    let add = |name: &str| {
        let path = dir.path().join(name);
        one_call(&dir, &[BOARD], "board_add_image", json!({"path": path}))
    };
    assert_eq!(add("a.pdf").unwrap()["ids"].as_array().unwrap().len(), 2);
    let refused = add("long.pdf").unwrap_err();
    assert!(refused.contains("has 41 pages"), "{refused}");
}

#[test]
fn a_lost_picture_does_not_stop_packing_and_is_told() {
    let dir = tempdir().unwrap();
    ok(&dir, &["-b", BOARD, "--import", PNG, "--import", PNG]);
    ok(&dir, &["unpack", BOARD, "folder"]);
    let first = fs::read_dir(dir.path().join("folder/images")).unwrap();
    fs::remove_file(first.last().unwrap().unwrap().path()).unwrap();
    for args in [
        ["pack", "folder", "packed.refdesk"],
        ["unpack", "folder", "again"],
    ] {
        let out = run(&dir, &args);
        assert!(out.status.success(), "{out:?}");
        let said = String::from_utf8(out.stderr).unwrap();
        assert!(said.contains("1 picture could not be saved"), "{said}");
        assert_eq!(read(&dir, args[2])["total"], 1);
    }
}

/// Linux allows any bytes in a file name, such as those of an old archive.
#[cfg(target_os = "linux")]
#[test]
fn a_board_whose_name_is_no_utf_8_opens() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let dir = tempdir().unwrap();
    let name = OsStr::from_bytes(b"caf\xe9.refdesk");
    let picture = OsStr::from_bytes(b"p\xe9.png");
    fs::copy(PNG, dir.path().join(picture)).unwrap();
    let run = |args: &[&OsStr]| {
        let out = refdesk(&dir).args(args).stdin(Stdio::null()).output();
        let out = out.unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        out.stdout
    };
    let [job, import, read] = ["-b", "--import", "--read"].map(OsStr::new);
    run(&[job, name, import, picture]);
    let board: Value = serde_json::from_slice(&run(&[job, name, read])).unwrap();
    assert_eq!(board["total"], 1);
    assert!(board["project_path"].as_str().unwrap().contains("caf"));
    let folder = OsStr::from_bytes(b"f\xe9");
    run(&[OsStr::new("unpack"), name, folder]);
    run(&[
        OsStr::new("pack"),
        folder,
        OsStr::from_bytes(b"\xe9.refdesk"),
    ]);
    // The window cannot appear here, but it gets as far as trying to.
    let out = refdesk(&dir)
        .arg(name)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        said.contains("DISPLAY") && !said.contains("panicked"),
        "{said}"
    );
}

/// Its parser follows the clip paths by calling itself until the stack is full.
#[test]
fn an_ai_cannot_end_refdesk_with_a_drawing() {
    let dir = tempdir().unwrap();
    let mut drawing = String::from("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>");
    for n in 0..150_000 {
        let next = n + 1;
        drawing += &format!(
            "<clipPath id='c{n}' clip-path='url(#c{next})'><path d='M0 0h9v9z'/></clipPath>"
        );
    }
    drawing += "<rect width='9' height='9' clip-path='url(#c0)'/></svg>";
    fs::write(dir.path().join("chain.svg"), &drawing).unwrap();
    let add = |args| one_call(&dir, &[BOARD], "board_add_image", args);
    for args in [
        json!({"svg": drawing}),
        json!({"path": dir.path().join("chain.svg")}),
    ] {
        let error = add(args).unwrap_err();
        assert!(error.contains("The drawing could not be read"), "{error}");
    }
    let fine = "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'/>";
    assert_eq!(add(json!({"svg": fine})).unwrap()["ids"], json!([1]));
}
