//! A call that waits for the person's leave to read a file: progress for the client that asks for it, and what becomes
//! of the call when the client cancels or goes away. In the crate, so that the beat is short.

use crate::{Agent, BEAT, Host, Reply, Server, Stop, forward, lock, new_key, protocol};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, PipeReader, PipeWriter, Read, Write, pipe},
    net::{Ipv4Addr, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Board {
    waiting: AtomicUsize,
    stopped: AtomicUsize,
    /// Whether the last question's client hears that its call still runs.
    told: AtomicBool,
    /// The person answers: every question ends.
    message: AtomicBool,
    asked: Mutex<Vec<Stop>>,
}

impl Board {
    fn answer(&self) {
        self.message.store(true, Ordering::SeqCst);
        lock(&self.asked).iter().for_each(Stop::wake);
    }
}

impl Host for Board {
    fn call(&self, _: &Agent, tool: &str, _: Value, _: &Stop) -> Result<Reply, String> {
        Ok(Reply::text(format!("did {tool}")))
    }

    fn ask(&self, _: &Agent, _: &str, args: &Value, stop: &Stop) -> Result<(), String> {
        if args["path"].is_null() {
            return Ok(());
        }
        self.told.store(stop.is_told(), Ordering::SeqCst);
        lock(&self.asked).push(stop.clone());
        self.waiting.fetch_add(1, Ordering::SeqCst);
        while !self.message.load(Ordering::SeqCst) {
            stop.wait(Duration::from_secs(10));
            if stop.has_left() {
                self.stopped.fetch_add(1, Ordering::SeqCst);
                return Err("nobody answered".into());
            }
        }
        Ok(())
    }
}

fn until(what: impl Fn() -> bool) {
    let limit = Instant::now() + Duration::from_secs(10);
    while !what() {
        assert!(Instant::now() < limit, "waited too long");
        thread::sleep(Duration::from_millis(2));
    }
}

struct Client {
    to: Option<PipeWriter>,
    from: mpsc::Receiver<Value>,
}

impl Client {
    fn start(run: impl FnOnce(BufReader<PipeReader>, PipeWriter) + Send + 'static) -> Self {
        let (input, to) = pipe().unwrap();
        let (output, out) = pipe().unwrap();
        thread::spawn(move || run(BufReader::new(input), out));
        let (heard, from) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let _ = heard.send(serde_json::from_str(&line.unwrap()).unwrap());
            }
        });
        Self { to: Some(to), from }
    }
    fn say(&mut self, message: &Value) {
        writeln!(self.to.as_mut().unwrap(), "{message}").unwrap();
    }
    fn hear(&self) -> Value {
        self.from.recv_timeout(Duration::from_secs(10)).unwrap()
    }
    /// The next line that is not progress.
    fn answer(&self) -> Value {
        loop {
            let heard = self.hear();
            if heard["method"] != "notifications/progress" {
                return heard;
            }
        }
    }
    /// Nothing more comes, for many beats.
    fn silent(&self) {
        let heard = self.from.recv_timeout(10 * BEAT);
        assert!(heard.is_err(), "{heard:?}");
    }
}

fn asking(id: u64) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": {"name": "board_add_image", "arguments": {"path": "/x.png"}}})
}

/// The same from a client that asks to be told that it still runs.
fn telling(id: u64, token: Value) -> Value {
    let mut call = asking(id);
    call["params"]["_meta"] = json!({"progressToken": token});
    call
}

fn other(id: u64) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": "board_read"}})
}

fn progress_then_answer(c: &Client, board: &Board, token: &Value) {
    let mut last = 0;
    for _ in 0..3 {
        let beat = c.hear();
        assert_eq!(beat["method"], "notifications/progress", "{beat}");
        assert_eq!(beat["jsonrpc"], "2.0");
        assert!(beat.get("id").is_none());
        assert_eq!(&beat["params"]["progressToken"], token);
        assert_eq!(beat["params"]["message"], "Waiting for the person");
        let now = beat["params"]["progress"].as_u64().unwrap();
        assert!(now > last, "{beat}");
        last = now;
    }
    board.answer();
    let answer = c.answer();
    assert_eq!(
        answer["result"]["content"][0]["text"],
        "did board_add_image"
    );
    c.silent();
    board.message.store(false, Ordering::SeqCst);
}

/// The window on a socket, and `refdesk mcp` passing on to it.
fn forwarding() -> (Arc<Board>, Client, Server, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("ipc/live.sock");
    let board = Arc::new(Board::default());
    let mut server = Server::new(board.clone());
    server.listen_socket(&socket).unwrap();
    let client = Client::start(move |input, output| {
        forward(&socket, &|| None, None, input, output).unwrap()
    });
    (board, client, server, dir)
}

#[test]
fn a_token_brings_progress_until_the_answer() {
    let (board, mut c, _server, _dir) = forwarding();
    for (id, token) in [(1, json!(7)), (2, json!("abc"))] {
        c.say(&telling(id, token.clone()));
        progress_then_answer(&c, &board, &token);
    }
    let mut new = telling(3, json!(5));
    new["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!("2026-07-28");
    c.say(&new);
    progress_then_answer(&c, &board, &json!(5));
}

#[test]
fn without_a_token_there_is_no_progress() {
    let (board, mut c, _server, _dir) = forwarding();
    // An object is none.
    for (id, call) in [asking(0), telling(1, json!({"a": 1}))].iter().enumerate() {
        c.say(call);
        until(|| board.waiting.load(Ordering::SeqCst) == id + 1);
        c.silent();
        board.answer();
        assert_eq!(c.hear()["id"], id);
        board.message.store(false, Ordering::SeqCst);
    }
}

#[test]
fn the_first_version_gets_progress_without_words() {
    let (_board, mut c, _server, _dir) = forwarding();
    c.say(&json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
        "params": {"protocolVersion": "2024-11-05"}}));
    assert_eq!(c.hear()["result"]["protocolVersion"], "2024-11-05");
    c.say(&telling(1, json!(1)));
    let beat = c.hear();
    assert_eq!(beat["params"], json!({"progressToken": 1, "progress": 1}));
    c.to.take();
}

#[test]
fn a_question_does_not_hold_up_what_else_the_same_agent_does() {
    let (board, _client, _server, dir) = forwarding();
    let socket = dir.path().join("ipc/live.sock");
    // Both are "cli".
    let first = {
        let socket = socket.clone();
        thread::spawn(move || crate::call(&socket, "board_add_image", json!({"path": "/x.png"})))
    };
    until(|| board.waiting.load(Ordering::SeqCst) == 1);
    let other = crate::call(&socket, "board_read", json!({})).unwrap();
    assert_eq!(other.text, ["did board_read"]);
    assert!(!first.is_finished());
    board.answer();
    first.join().unwrap().unwrap();
}

/// So that a client does not give up on it after a minute.
#[test]
fn a_question_sends_progress_to_a_client_that_asks_for_it() {
    let (board, mut c, _server, _dir) = forwarding();
    c.say(&telling(1, json!("t")));
    until(|| board.waiting.load(Ordering::SeqCst) == 1);
    assert_eq!(c.hear()["params"]["progressToken"], "t");
    assert!(board.told.load(Ordering::SeqCst), "the window knows");
    c.to.take();
}

#[test]
fn a_question_ends_when_its_call_is_cancelled() {
    let (board, mut c, _server, _dir) = forwarding();
    c.say(&asking(1));
    until(|| board.waiting.load(Ordering::SeqCst) == 1);
    c.say(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": {"requestId": 1}}),
    );
    until(|| board.stopped.load(Ordering::SeqCst) == 1);
    c.say(&other(2));
    assert_eq!(c.answer()["id"], 2, "no answer to the first");
}

/// The app closed its end. What needs nobody is still done and answered.
#[test]
fn a_question_ends_when_the_client_leaves_and_other_calls_do_not() {
    let (board, mut c, _server, _dir) = forwarding();
    c.say(&asking(1));
    until(|| board.waiting.load(Ordering::SeqCst) == 1);
    c.say(&other(2));
    c.say(&asking(3));
    c.to.take();
    let mut answers: Vec<(u64, String)> = (0..3)
        .map(|_| {
            let reply = c.answer();
            let text = reply["result"]["content"][0]["text"].as_str().unwrap();
            (reply["id"].as_u64().unwrap(), text.to_owned())
        })
        .collect();
    answers.sort_unstable();
    let said: Vec<&str> = answers.iter().map(|a| a.1.as_str()).collect();
    assert_eq!(
        said,
        ["nobody answered", "did board_read", "nobody answered"]
    );
}

#[test]
fn a_question_does_not_hold_up_later_calls_of_the_same_client() {
    let (board, mut c, _server, _dir) = forwarding();
    c.say(&asking(1));
    until(|| board.waiting.load(Ordering::SeqCst) == 1);
    c.say(&other(2));
    assert_eq!(c.answer()["id"], 2);
    let ops = json!([{"op": "note"}, {"op": "image", "path": "/x.png"}]);
    assert!(protocol::names_files(
        &json!({"params": {"name": "board_edit", "arguments": {"ops": ops}}})
    ));
    assert!(!protocol::names_files(&other(3)));
    c.to.take();
}

/// POSTs a message and returns the connection.
fn post(port: u16, key: &str, accept: &str, message: &Value) -> TcpStream {
    let body = message.to_string();
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "POST /mcp/{key} HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\naccept: {accept}\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    stream
}

#[test]
fn over_http_progress_comes_as_events() {
    let board = Arc::new(Board::default());
    let mut server = Server::new(board.clone());
    let key = new_key().unwrap();
    let port = server.listen_http(&key, 0..=0).unwrap();
    let both = "application/json, text/event-stream";

    let call = telling(1, json!("t"));
    let mut reader = BufReader::new(post(port, &key, both, &call));
    let mut heard = String::new();
    while heard.matches("notifications/progress").count() < 3 {
        assert!(reader.read_line(&mut heard).unwrap() > 0, "{heard}");
    }
    board.answer();
    reader.read_to_string(&mut heard).unwrap();
    let (head, body) = heard.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(head.contains("content-type: text/event-stream"), "{head}");
    let events: Vec<Value> = body
        .split_terminator("\n\n")
        .map(|e| serde_json::from_str(e.strip_prefix("event: message\ndata: ").unwrap()).unwrap())
        .collect();
    let (answer, beats) = events.split_last().unwrap();
    assert_eq!(answer["id"], 1);
    assert_eq!(
        answer["result"]["content"][0]["text"],
        "did board_add_image"
    );
    for (n, beat) in beats.iter().enumerate() {
        assert_eq!(beat["params"]["progress"], n + 1);
        assert_eq!(beat["params"]["progressToken"], "t");
    }

    // No stream wanted, or no token: one JSON answer.
    for (accept, call) in [
        ("application/json", telling(2, json!(1))),
        (both, asking(2)),
    ] {
        let mut answer = String::new();
        post(port, &key, accept, &call)
            .read_to_string(&mut answer)
            .unwrap();
        assert!(
            answer.contains("content-type: application/json"),
            "{answer}"
        );
        assert!(!answer.contains("progress"), "{answer}");
    }

    // Closing the stream is how it is cancelled.
    board.message.store(false, Ordering::SeqCst);
    let stream = post(port, &key, both, &call);
    until(|| board.waiting.load(Ordering::SeqCst) == 4);
    assert!(board.told.load(Ordering::SeqCst));
    drop(stream);
    until(|| board.stopped.load(Ordering::SeqCst) == 1);
}
