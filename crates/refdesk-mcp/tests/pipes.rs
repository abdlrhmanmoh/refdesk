//! The private socket, the one-shot call, and MCP over standard input and output.
#![cfg(unix)]

mod common;

use common::*;
use refdesk_mcp::{Server, call, forward, serve};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, PipeWriter, Write, pipe},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::PathBuf,
    sync::Arc,
    thread,
    time::Duration,
};

/// One end of a running stdio server or forwarder.
struct Client {
    to: Option<PipeWriter>,
    from: std::sync::mpsc::Receiver<Value>,
    running: thread::JoinHandle<()>,
}

impl Client {
    fn start(
        run: impl FnOnce(BufReader<std::io::PipeReader>, PipeWriter) + Send + 'static,
    ) -> Self {
        let (input, to) = pipe().unwrap();
        let (output, out) = pipe().unwrap();
        let running = thread::spawn(move || run(BufReader::new(input), out));
        let (heard, from) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let _ = heard.send(serde_json::from_str(&line.unwrap()).unwrap());
            }
        });
        Self {
            to: Some(to),
            from,
            running,
        }
    }
    fn headless(host: Arc<Fake>) -> Self {
        Self::start(move |input, output| serve(&*host, input, output).unwrap())
    }
    fn forwarder(socket: PathBuf) -> Self {
        Self::start(move |input, output| forward(&socket, &|| None, None, input, output).unwrap())
    }
    fn say(&mut self, message: &Value) {
        writeln!(self.to.as_mut().unwrap(), "{message}").unwrap();
    }
    fn hear(&mut self) -> Value {
        self.from.recv_timeout(Duration::from_secs(10)).unwrap()
    }
    fn ask(&mut self, message: &Value) -> Value {
        self.say(message);
        self.hear()
    }
    /// Closes the input and returns what was still said.
    fn close(mut self) -> Vec<Value> {
        drop(self.to.take());
        self.running.join().unwrap();
        self.from.iter().collect()
    }
}

fn cancel(id: u64) -> Value {
    json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id}})
}

fn init(name: &str) -> Value {
    rpc(
        0,
        "initialize",
        json!({"protocolVersion": "2025-11-25", "clientInfo": {"name": name}}),
    )
}

#[test]
fn one_shot_calls_on_the_window() {
    let w = Window::open();
    let reply = call(&w.socket, "board_view", json!({"width": 300})).unwrap();
    assert_eq!(reply.text, [r#"{"region":[0,0,10,10]}"#, "also this"]);
    assert_eq!(reply.pictures[0].mime, "image/png");
    assert_eq!(reply.pictures[0].bytes, PICTURE);
    let log = w.host.log.lock().unwrap().clone();
    assert_eq!(log[0].0.name, "Terminal");
    assert_eq!(log[0].2, json!({"width": 300}));
    let error = |tool| call(&w.socket, tool, json!({})).unwrap_err().to_string();
    assert_eq!(error("board_history"), "nothing to do");
    assert_eq!(error("board_fly"), "Unknown tool: board_fly");
    let nowhere = w.dir.path().join("none.sock");
    let error = call(&nowhere, "board_read", json!({})).unwrap_err();
    assert!(
        error.to_string().starts_with("Open Refdesk first"),
        "{error}"
    );
}

#[test]
fn the_socket_is_private_and_has_one_owner() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("ipc/live.sock");
    let host = Arc::new(Fake::default());
    // Left behind by a window that was killed.
    std::fs::create_dir(socket.parent().unwrap()).unwrap();
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    let mut server = Server::new(host.clone());
    server.listen_socket(&socket).unwrap();
    let mode = std::fs::metadata(socket.parent().unwrap())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    let error = Server::new(host.clone())
        .listen_socket(&socket)
        .unwrap_err();
    assert!(error.to_string().contains("already listening"), "{error}");
    drop(server);
    assert!(!socket.exists());
}

#[test]
fn dropping_the_server_removes_the_socket_with_a_client_still_in_line() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("ipc/live.sock");
    let host = Arc::new(Fake::default());
    for round in 0..500 {
        let mut server = Server::new(host.clone());
        server.listen_socket(&socket).unwrap();
        // Likely still waiting to be accepted when the server is dropped.
        let waiting = UnixStream::connect(&socket).unwrap();
        drop(server);
        assert!(!socket.exists(), "round {round}");
        drop(waiting);
    }
}

/// Connections that ask for this and are left open.
fn left_open(w: &Window, tool: &str, count: usize) -> Vec<UnixStream> {
    let open = |n: usize| {
        let mut stream = UnixStream::connect(&w.socket).unwrap();
        let ask = json!({"agent": {"id": format!("{tool}{n}"), "name": "x"}, "tool": tool});
        writeln!(stream, "{ask}").unwrap();
        stream
    };
    (0..count).map(open).collect()
}

#[test]
fn apps_that_only_say_that_they_are_there_take_no_room_from_calls() {
    let w = Window::open();
    let here = left_open(&w, "here", 100);
    until(|| w.host.here.lock().unwrap().len() == 100);
    call(&w.socket, "board_read", json!({})).unwrap();
    drop(here);
    until(|| w.host.here.lock().unwrap().len() == 200);
}

#[test]
fn a_call_that_finds_no_room_hears_that_nothing_was_done() {
    let w = Window::open();
    let waiting = left_open(&w, "board_watch", 64);
    until(|| *w.host.watching.lock().unwrap() == 64);
    // Also one that is too large to be sent before the answer comes.
    for text in ["x".into(), "x".repeat(4 << 20)] {
        let why = call(&w.socket, "board_edit", json!({"say": text})).unwrap_err();
        let why = why.to_string();
        assert!(why.contains("nothing was changed"), "{why}");
        assert!(why.contains("again") && !why.contains("lost"), "{why}");
    }
    drop(waiting);
    until(|| *w.host.watching.lock().unwrap() == 0);
    until(|| call(&w.socket, "board_edit", json!({})).is_ok());
    assert_eq!(*w.host.revision.lock().unwrap(), 1);
}

#[test]
fn damaged_socket_lines_and_clients_that_go_away() {
    let w = Window::open();
    for junk in [
        &b""[..],
        b"\n",
        b"{\n",
        b"\xff\n",
        b"[1]\n",
        b"{}\n",
        b"{\"tool\":\"board_read\"}",
    ] {
        let mut stream = UnixStream::connect(&w.socket).unwrap();
        let _ = stream.write_all(junk);
        drop(stream);
    }
    let mut stream = UnixStream::connect(&w.socket).unwrap();
    writeln!(
        stream,
        r#"{{"agent":{{"id":"x","name":"y"}},"tool":"board_watch","args":{{}}}}"#
    )
    .unwrap();
    until(|| *w.host.watching.lock().unwrap() == 1);
    drop(stream);
    until(|| *w.host.stopped.lock().unwrap() == 1);
    assert!(call(&w.socket, "board_read", json!({})).is_ok());
}

#[test]
fn an_answer_that_nobody_took_is_reported_and_no_other() {
    let w = Window::open();
    let lost = || w.host.lost.lock().unwrap().clone();
    for _ in 0..100 {
        call(&w.socket, "board_read", json!({})).unwrap();
    }
    let mut c = Client::forwarder(w.socket.clone());
    c.say(&tool(1, "board_watch", json!({})));
    until(|| *w.host.watching.lock().unwrap() == 1);
    assert!(lost().is_empty());
    c.say(&cancel(1));
    until(|| lost().len() == 1);
    assert_eq!(lost()[0], w.host.log.lock().unwrap().last().unwrap().0.id);
    c.close();
}

#[test]
fn headless_watches_beside_changes_and_keeps_their_order() {
    let host = Arc::new(Fake::default());
    let mut c = Client::headless(host.clone());
    assert_eq!(
        c.ask(&init("claude-code"))["result"]["serverInfo"]["name"],
        "refdesk"
    );
    c.say(&tool(1, "board_watch", json!({})));
    until(|| *host.watching.lock().unwrap() == 1);
    c.say(&tool(2, "board_edit", json!({})));
    let mut got = [c.hear(), c.hear()];
    got.sort_by_key(|r| r["id"].as_u64());
    assert_eq!(text(&got[0]), "changed to 1");
    assert_eq!(text(&got[1]), r#"{"ids":[1]}"#);
    // Changes sent all at once happen and are answered in the order sent.
    for id in 10..20 {
        c.say(&tool(id, "board_edit", json!({"sleep": (20 - id) % 3})));
    }
    for id in 10..20 {
        let reply = c.hear();
        assert_eq!(reply["id"], id);
        assert_eq!(text(&reply), format!(r#"{{"ids":[{}]}}"#, id - 8));
    }
    assert!(c.close().is_empty());
    let log = host.log.lock().unwrap();
    assert_eq!(log[0].0.name, "Claude Code");
    assert!(log.iter().all(|call| call.0 == log[0].0));
}

#[test]
fn headless_cancellation_and_end_of_input() {
    let host = Arc::new(Fake::default());
    let mut c = Client::headless(host.clone());
    c.say(&tool(1, "board_watch", json!({})));
    until(|| *host.watching.lock().unwrap() == 1);
    c.say(&cancel(1));
    until(|| *host.stopped.lock().unwrap() == 1);
    assert_eq!(
        c.ask(&rpc(2, "ping", json!({})))["id"],
        2,
        "no answer to the cancelled call"
    );

    // A queued call that is cancelled is never made.
    c.say(&tool(3, "board_edit", json!({"sleep": 200})));
    c.say(&tool(4, "board_edit", json!({})));
    c.say(&cancel(4));
    assert_eq!(c.hear()["id"], 3);

    // What was asked is still done and answered; only waiting is cut short.
    c.say(&tool(5, "board_watch", json!({})));
    until(|| *host.watching.lock().unwrap() == 1);
    c.say(&tool(6, "board_history", json!({})));
    c.say(&tool(7, "board_read", json!({"sleep": 50})));
    let mut ids: Vec<u64> = c
        .close()
        .iter()
        .map(|r| r["id"].as_u64().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, [5, 6, 7]);
    let made = host
        .log
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.1 == "board_edit")
        .count();
    assert_eq!(made, 1);
}

#[test]
fn headless_survives_bad_lines() {
    let host = Arc::new(Fake::default());
    let mut c = Client::headless(host);
    let code = |reply: Value| reply["error"]["code"].as_i64().unwrap();
    for bad in ["{", "\u{1}", "}{", &"[".repeat(100_000)] {
        writeln!(c.to.as_mut().unwrap(), "{bad}").unwrap();
        assert_eq!(code(c.hear()), -32700);
    }
    for bad in ["7", "[]", "null", r#"{"jsonrpc":"2.0"}"#] {
        writeln!(c.to.as_mut().unwrap(), "{bad}").unwrap();
        assert_eq!(code(c.hear()), -32600, "{bad}");
    }
    let huge = "x".repeat((24 << 20) + 10);
    writeln!(c.to.as_mut().unwrap(), "\r\n{huge}").unwrap();
    assert_eq!(code(c.hear()), -32600);
    // A batch, as apps from early 2025 may send.
    let many = json!([rpc(1, "ping", json!({})), tool(2, "board_read", json!({}))]);
    let replies = c.ask(&many);
    assert_eq!(replies.as_array().unwrap().len(), 2);
    assert!(c.close().is_empty());
}

#[test]
fn forwarding_connects_while_the_window_is_closed() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::forwarder(dir.path().join("live.sock"));
    let hello = c.ask(&init("openai-mcp"));
    assert_eq!(hello["result"]["protocolVersion"], "2025-11-25");
    assert!(
        hello["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("board_watch")
    );
    let list = c.ask(&rpc(1, "tools/list", json!({})));
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 8);
    assert_eq!(c.ask(&rpc(2, "ping", json!({})))["result"], json!({}));
    let meta = json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}});
    let found = c.ask(&rpc(3, "server/discover", meta.clone()));
    assert_eq!(found["result"]["resultType"], "complete");
    let mut new = tool(4, "board_read", json!({}));
    new["params"]["_meta"] = meta["_meta"].clone();
    let reply = c.ask(&new);
    assert_eq!(reply["result"]["isError"], true);
    assert_eq!(reply["result"]["resultType"], "complete");
    assert!(text(&reply).contains("not open"), "{reply}");
    assert!(c.close().is_empty());
}

#[test]
fn forwarding_reaches_the_window_and_finds_it_again() {
    let w = Window::open();
    let socket = w.socket.clone();
    let mut a = Client::forwarder(socket.clone());
    let mut b = Client::forwarder(socket.clone());
    a.ask(&init("openai-mcp"));
    b.ask(&init("cursor-vscode"));
    a.say(&tool(1, "board_watch", json!({})));
    until(|| *w.host.watching.lock().unwrap() == 1);
    assert_eq!(
        text(&b.ask(&tool(2, "board_edit", json!({})))),
        r#"{"ids":[1]}"#
    );
    assert_eq!(text(&a.hear()), "changed to 1");
    // The same agent too: a call passes while its watch waits.
    a.say(&tool(3, "board_watch", json!({})));
    until(|| *w.host.watching.lock().unwrap() == 1);
    a.say(&tool(4, "board_say", json!({})));
    assert_eq!(a.hear()["id"], 4);
    a.say(&cancel(3));
    until(|| *w.host.stopped.lock().unwrap() == 1);
    a.say(&tool(5, "board_watch", json!({})));
    until(|| *w.host.watching.lock().unwrap() == 1);
    assert_eq!(
        a.close()[0]["id"],
        5,
        "leaving stops the watch in the window"
    );
    until(|| *w.host.stopped.lock().unwrap() == 2);
    {
        let log = w.host.log.lock().unwrap();
        assert_eq!(
            (log[0].0.name.as_str(), log[1].0.name.as_str()),
            ("ChatGPT", "Cursor")
        );
        assert_ne!(log[0].0.id, log[1].0.id);
    }

    let Window {
        server, dir, host, ..
    } = w;
    drop(server);
    assert_eq!(
        b.ask(&tool(6, "board_read", json!({})))["result"]["isError"],
        true
    );
    let mut server = Server::new(host);
    server.listen_socket(&socket).unwrap();
    assert_eq!(
        text(&b.ask(&tool(7, "board_read", json!({})))),
        "did board_read"
    );
    b.close();
    drop(dir);
}

#[test]
fn a_closed_window_can_have_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("none.sock");
    let mut c = Client::start(move |input, output| {
        forward(
            &socket,
            &|| Some("switched off".into()),
            None,
            input,
            output,
        )
        .unwrap()
    });
    let reply = c.ask(&tool(1, "board_read", json!({})));
    assert_eq!(text(&reply), "switched off");
    assert_eq!(reply["result"]["isError"], true);
}

#[test]
fn an_app_that_called_is_there_until_it_is_closed() {
    let w = Window::open();
    let here = |w: &Window| w.host.here.lock().unwrap().clone();
    let mut c = Client::forwarder(w.socket.clone());
    c.ask(&init("pi"));
    c.ask(&rpc(1, "tools/list", json!({})));
    thread::sleep(Duration::from_millis(50));
    assert!(here(&w).is_empty(), "it only could");
    for id in 2..5 {
        c.ask(&tool(id, "board_read", json!({})));
    }
    until(|| here(&w).len() == 1);
    thread::sleep(Duration::from_millis(50));
    let id = w.host.log.lock().unwrap()[0].0.id.clone();
    assert_eq!(here(&w), [(id.clone(), true)], "once");
    c.close();
    until(|| here(&w).len() == 2);
    assert_eq!(here(&w)[1], (id, false));

    // Closing the window ends it too, without waiting.
    let mut c = Client::forwarder(w.socket.clone());
    c.ask(&init("pi"));
    c.ask(&tool(1, "board_read", json!({})));
    until(|| here(&w).len() == 3);
    let Window { server, host, .. } = w;
    drop(server);
    until(|| host.here.lock().unwrap().len() == 4);
    c.close();
}

#[test]
fn an_app_is_there_during_its_first_call_and_says_in_which_folder() {
    let w = Window::open();
    let socket = w.socket.clone();
    let folder = Some("website".to_owned());
    let mut c = Client::start(move |input, output| {
        forward(&socket, &|| None, folder, input, output).unwrap()
    });
    c.ask(&init("pi"));
    c.say(&tool(1, "board_watch", json!({})));
    until(|| *w.host.watching.lock().unwrap() == 1);
    until(|| w.host.here.lock().unwrap().len() == 1);
    let agent = w.host.log.lock().unwrap()[0].0.clone();
    assert_eq!(
        (&*agent.name, agent.folder.as_deref()),
        ("Pi", Some("website"))
    );
    c.close();
    call(&w.socket, "board_read", json!({})).unwrap();
    assert_eq!(w.host.log.lock().unwrap()[1].0.folder, None);
}
