use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdout, Command, Stdio},
};
use tempfile::{TempDir, tempdir};

const IMAGE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/camera.png");
const PROJECT: &str = "study.refdesk";

fn refdesk(dir: &TempDir) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_refdesk"));
    cmd.current_dir(dir.path())
        .env("REFDESK_HOME", dir.path().join("home"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY");
    cmd
}

fn no_ui_state(dir: &TempDir) {
    let home = dir.path().join("home");
    for name in [
        "active.json",
        "Workspace.refdesk",
        "board.lock",
        "ipc/live.sock",
    ] {
        assert!(!home.join(name).exists(), "unexpected UI state: {name}");
    }
}

fn cli(dir: &TempDir, args: &[&str], success: bool) {
    let out = refdesk(dir).args(args).output().unwrap();
    assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
    no_ui_state(dir);
}

fn batch() -> Value {
    json!({"ops":[{"op":"note","x":10,"y":20,"text":"Check lens"}],"fit":true})
}

fn read_project(dir: &TempDir) -> Value {
    let mut mcp = Mcp::open(dir);
    let items = mcp.items();
    mcp.close();
    no_ui_state(dir);
    items
}

fn assert_image_and_note(dir: &TempDir) {
    let items = read_project(dir);
    let items = items.as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert!(items.iter().any(|i| i["kind"] == "image"));
    assert!(items.iter().any(|i| i["text"] == "Check lens"));
}

#[test]
fn import_edit_and_render_then_render_read_only() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("batch.json"), batch().to_string()).unwrap();
    let args = [
        "-b",
        PROJECT,
        "--import",
        IMAGE,
        "--run",
        "batch.json",
        "--render",
        "first.png",
    ];
    cli(&dir, &args, true);
    let project = dir.path().join(PROJECT);
    let saved = fs::read(&project).unwrap();
    cli(
        &dir,
        &["--background", PROJECT, "--render", "again.png"],
        true,
    );
    assert!(fs::read(project).unwrap() == saved);
    for name in ["first.png", "again.png"] {
        let png = fs::read(dir.path().join(name)).unwrap();
        image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap();
    }
    assert_image_and_note(&dir);
}

#[test]
fn invalid_batches_leave_existing_project_intact() {
    let dir = tempdir().unwrap();
    cli(&dir, &["-b", PROJECT, "--import", IMAGE], true);
    let project = dir.path().join(PROJECT);
    let saved = fs::read(&project).unwrap();
    let mut failing = batch();
    failing["ops"]
        .as_array_mut()
        .unwrap()
        .push(json!({"op":"delete","id":99999}));
    for input in ["{".to_owned(), failing.to_string()] {
        fs::write(dir.path().join("bad.json"), input).unwrap();
        for name in [PROJECT, "new.refdesk"] {
            cli(
                &dir,
                &["-b", name, "--import", IMAGE, "--run", "bad.json"],
                false,
            );
        }
        assert!(fs::read(&project).unwrap() == saved);
        assert!(!dir.path().join("new.refdesk").exists());
    }
}

#[test]
fn scripts_resolve_images_beside_the_json_and_support_pipes() {
    let dir = tempdir().unwrap();
    let inputs = dir.path().join("inputs");
    fs::create_dir(&inputs).unwrap();
    fs::copy(IMAGE, inputs.join("camera.png")).unwrap();
    let ops = json!([{"op":"image","path":"camera.png","x":10,"y":15}]);
    fs::write(inputs.join("ops.json"), ops.to_string()).unwrap();
    cli(&dir, &["-b", PROJECT, "--run", "inputs/ops.json"], true);
    let mut child = refdesk(&dir)
        .args(["-b", PROJECT, "--run", "-", "--render", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{}", batch()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    image::load_from_memory_with_format(&out.stdout, image::ImageFormat::Png).unwrap();
    assert_image_and_note(&dir);
}

struct Mcp {
    child: Child,
    stdout: BufReader<ChildStdout>,
    id: u64,
}

impl Mcp {
    fn open(dir: &TempDir) -> Self {
        let mut child = refdesk(dir)
            .args(["mcp", "--headless", PROJECT])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut mcp = Self {
            child,
            stdout,
            id: 0,
        };
        let init = mcp.request(
            "initialize",
            json!({
                "protocolVersion":"2025-11-25", "capabilities":{},
                "clientInfo":{"name":"integration-test","version":"1"}
            }),
        );
        assert!(init["capabilities"]["tools"].is_object());
        let ready = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
        writeln!(mcp.child.stdin.as_mut().unwrap(), "{ready}").unwrap();
        mcp
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let msg = json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params});
        writeln!(self.child.stdin.as_mut().unwrap(), "{msg}").unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        let mut reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], self.id, "{reply}");
        assert!(
            reply["result"].is_object() && reply["result"]["isError"] != true,
            "{msg}: {reply}"
        );
        reply["result"].take()
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        self.request("tools/call", json!({"name":name,"arguments":args}))["content"].take()
    }

    fn items(&mut self) -> Value {
        let content = self.call("board_read", json!({}));
        let mut state: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
        state["items"].take()
    }

    fn close(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn mcp_edits_are_reversible_and_persist_after_eof() {
    let dir = tempdir().unwrap();
    let mut mcp = Mcp::open(&dir);
    let list = mcp.request("tools/list", json!({}));
    let tools = list["tools"].as_array().unwrap();
    for suffix in ["read", "view", "edit", "focus", "history"] {
        let name = format!("board_{suffix}");
        assert!(tools.iter().any(|t| t["name"] == name), "missing {name}");
    }
    assert_eq!(mcp.items(), json!([]));
    mcp.call("board_edit", batch());
    let edited = mcp.items();
    assert_eq!(edited[0]["text"], "Check lens");
    mcp.call("board_focus", json!({"id":edited[0]["id"]}));
    let view = mcp.call("board_view", json!({"all":true,"width":256}));
    assert_eq!(view[0]["mimeType"], "image/png");
    let png = STANDARD.decode(view[0]["data"].as_str().unwrap()).unwrap();
    assert_eq!(image::load_from_memory(&png).unwrap().width(), 256);
    mcp.call("board_history", json!({"direction":"undo"}));
    assert_eq!(mcp.items(), json!([]));
    mcp.call("board_history", json!({"direction":"redo"}));
    assert_eq!(mcp.items(), edited);
    mcp.close();

    assert_eq!(read_project(&dir), edited);
}

#[test]
fn mcp_excludes_a_second_writer_until_eof() {
    let dir = tempdir().unwrap();
    let mut mcp = Mcp::open(&dir);
    mcp.call("board_edit", batch());
    let writer = ["-b", PROJECT, "--import", IMAGE];
    cli(&dir, &writer, false);
    let other = refdesk(&dir)
        .env("REFDESK_HOME", dir.path().join("other"))
        .args(["mcp", "--headless", PROJECT])
        .output()
        .unwrap();
    assert!(!other.status.success());
    assert!(String::from_utf8_lossy(&other.stderr).contains("locked"));
    let reader = refdesk(&dir)
        .args(["-b", PROJECT, "--read"])
        .output()
        .unwrap();
    assert!(reader.status.success());
    let on_disk: Value = serde_json::from_slice(&reader.stdout).unwrap();
    assert_eq!(on_disk["items"], mcp.items());
    mcp.close();
    cli(&dir, &writer, true);
    assert_image_and_note(&dir);
}
