//! A call that waits for the person. A board_watch: progress for the client that asks for it, and what becomes of the wait when the client
//! cancels, goes away or moves on. Then a call that needs the person's leave. In the crate, so that the beat and the grace are short.

use crate::{
    Agent, BEAT, Host, LONGEST_WAIT, Reply, Server, Stop, forward, lock, new_key, protocol, serve,
};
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
    /// The seconds each watch was asked to wait.
    asked: Mutex<Vec<Value>>,
    waiting: AtomicUsize,
    stopped: AtomicUsize,
    /// Whether the last question's client hears that its call still runs.
    told: AtomicBool,
    /// The person asks: every watch ends.
    message: AtomicBool,
}

impl Host for Board {
    fn call(&self, _: &Agent, tool: &str, args: Value, stop: &Stop) -> Result<Reply, String> {
        if tool != "board_watch" {
            return Ok(Reply::text(format!("did {tool}")));
        }
        lock(&self.asked).push(args["seconds"].clone());
        self.waiting.fetch_add(1, Ordering::SeqCst);
        while !self.message.load(Ordering::SeqCst) && !stop.is_set() {
            stop.wait(Duration::from_millis(5));
        }
        if stop.is_set() {
            self.stopped.fetch_add(1, Ordering::SeqCst);
            return Ok(Reply::text("stopped"));
        }
        Ok(Reply::text("the message"))
    }

    fn ask(&self, _: &Agent, _: &str, args: &Value, stop: &Stop) -> Result<(), String> {
        if args["path"].is_null() {
            return Ok(());
        }
        self.told.store(stop.is_told(), Ordering::SeqCst);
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
    fn headless(board: Arc<Board>) -> Self {
        Self::start(move |input, output| serve(&*board, input, output).unwrap())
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

fn watch(id: u64, token: Option<Value>, args: Value) -> Value {
    let mut call = json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": {"name": "board_watch", "arguments": args}});
    if let Some(token) = token {
        call["params"]["_meta"] = json!({"progressToken": token});
    }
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
    board.message.store(true, Ordering::SeqCst);
    let answer = c.answer();
    assert_eq!(answer["result"]["content"][0]["text"], "the message");
    c.silent();
    board.message.store(false, Ordering::SeqCst);
}

#[test]
fn a_token_brings_progress_and_a_long_wait() {
    let board = Arc::new(Board::default());
    let mut c = Client::headless(board.clone());
    for (id, token) in [(1, json!(7)), (2, json!("abc"))] {
        c.say(&watch(id, Some(token.clone()), json!({})));
        progress_then_answer(&c, &board, &token);
    }
    c.say(&watch(3, Some(json!(1)), json!({"seconds": 40})));
    progress_then_answer(&c, &board, &json!(1));
    assert_eq!(
        *lock(&board.asked),
        [json!(LONGEST_WAIT), json!(LONGEST_WAIT), json!(40)]
    );
}

#[test]
fn codex_is_answered_before_it_gives_up() {
    let board = Arc::new(Board::default());
    let mut c = Client::headless(board.clone());
    let hello = json!({"protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "codex-mcp-client", "version": "1"}});
    c.say(&json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": hello}));
    c.hear();
    let mut bare = watch(1, Some(json!(1)), json!({}));
    bare["params"].as_object_mut().unwrap().remove("arguments");
    c.say(&bare);
    progress_then_answer(&c, &board, &json!(1));
    for (id, seconds) in [(2, 1800), (3, 40)] {
        c.say(&watch(id, Some(json!(id)), json!({"seconds": seconds})));
        progress_then_answer(&c, &board, &json!(id));
    }
    assert_eq!(*lock(&board.asked), [json!(280), json!(280), json!(40)]);
}

#[test]
fn without_a_token_there_is_no_progress_and_the_wait_stays_short() {
    let board = Arc::new(Board::default());
    let mut c = Client::headless(board.clone());
    let cases = [
        (None, json!({})),
        (None, json!({"seconds": 9000})),
        (None, json!({"seconds": 200})),
        // Not a token.
        (Some(json!({"a": 1})), json!({})),
    ];
    for (id, (token, args)) in cases.into_iter().enumerate() {
        c.say(&watch(id as u64, token, args));
        until(|| board.waiting.load(Ordering::SeqCst) == id + 1);
        c.silent();
        board.message.store(true, Ordering::SeqCst);
        assert_eq!(c.hear()["id"], id);
        board.message.store(false, Ordering::SeqCst);
    }
    assert_eq!(
        *lock(&board.asked),
        [Value::Null, json!(300), json!(200), Value::Null]
    );
}

#[test]
fn the_first_version_gets_progress_without_words() {
    let board = Arc::new(Board::default());
    let mut c = Client::headless(board.clone());
    c.say(&json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
        "params": {"protocolVersion": "2024-11-05"}}));
    assert_eq!(c.hear()["result"]["protocolVersion"], "2024-11-05");
    c.say(&watch(1, Some(json!(1)), json!({})));
    let beat = c.hear();
    assert_eq!(beat["params"], json!({"progressToken": 1, "progress": 1}));
}

#[test]
fn the_newest_version_gets_progress_too() {
    let board = Arc::new(Board::default());
    let mut c = Client::headless(board.clone());
    let mut call = watch(1, Some(json!(5)), json!({}));
    call["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!("2026-07-28");
    c.say(&call);
    progress_then_answer(&c, &board, &json!(5));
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
fn forwarding_sends_progress_until_cancelled() {
    let (board, mut c, _server, _dir) = forwarding();
    c.say(&watch(1, Some(json!(1)), json!({})));
    progress_then_answer(&c, &board, &json!(1));
    c.say(&watch(2, Some(json!(2)), json!({})));
    assert_eq!(c.hear()["method"], "notifications/progress");
    c.say(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": {"requestId": 2}}),
    );
    until(|| board.stopped.load(Ordering::SeqCst) == 1);
    // At most one beat was on its way, and no answer follows.
    while let Ok(heard) = c.from.recv_timeout(10 * BEAT) {
        assert_eq!(heard["method"], "notifications/progress", "{heard}");
    }
    assert_eq!(
        *lock(&board.asked),
        [json!(LONGEST_WAIT), json!(LONGEST_WAIT)]
    );
}

#[test]
fn a_client_that_leaves_stops_the_wait_in_the_window() {
    let (board, mut c, _server, _dir) = forwarding();
    c.say(&watch(1, Some(json!(1)), json!({})));
    until(|| board.waiting.load(Ordering::SeqCst) == 1);
    c.to.take();
    until(|| board.stopped.load(Ordering::SeqCst) == 1);
}

#[test]
fn a_client_that_stops_reading_stops_the_wait() {
    let board = Arc::new(Board::default());
    let (input, mut to) = pipe().unwrap();
    let (output, out) = pipe().unwrap();
    let running = board.clone();
    thread::spawn(move || serve(&*running, BufReader::new(input), out));
    writeln!(to, "{}", watch(1, Some(json!(1)), json!({}))).unwrap();
    until(|| board.waiting.load(Ordering::SeqCst) == 1);
    // Its input stays open: only the progress finds out.
    drop(output);
    until(|| board.stopped.load(Ordering::SeqCst) == 1);
}

#[test]
fn a_later_call_ends_a_wait_the_client_may_have_given_up_on() {
    let (board, mut c, _server, _dir) = forwarding();
    for token in [None, Some(json!(1))] {
        c.say(&watch(1, token, json!({})));
        until(|| board.waiting.load(Ordering::SeqCst) > board.stopped.load(Ordering::SeqCst));
        // Sent together with it: both run.
        c.say(&other(2));
        assert_eq!(c.answer()["id"], 2);
        let stopped = board.stopped.load(Ordering::SeqCst);
        thread::sleep(super::stdio::SETTLED);
        assert_eq!(board.stopped.load(Ordering::SeqCst), stopped);
        c.say(&other(3));
        let mut got = [c.answer(), c.answer()];
        got.sort_by_key(|r| r["id"].as_u64());
        assert_eq!(
            got[0]["result"]["content"],
            json!([{"type": "text", "text": r#"{"asked":false,"stopped":true}"#}])
        );
        assert!(got[0]["result"].get("isError").is_none());
        assert_eq!(got[1]["id"], 3);
        until(|| board.stopped.load(Ordering::SeqCst) == stopped + 1);
    }
}

fn asking(id: u64) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": {"name": "board_add_image", "arguments": {"path": "/x.png"}}})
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
    // An answer that needs no wake-up of ours: the call goes on by itself.
    board.message.store(true, Ordering::SeqCst);
    drop(first);
}

/// So that a client does not give up on it after a minute.
#[test]
fn a_question_sends_progress_to_a_client_that_asks_for_it() {
    let (board, mut c, _server, _dir) = forwarding();
    let mut call = asking(1);
    call["params"]["_meta"] = json!({"progressToken": "t"});
    c.say(&call);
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

    let call = watch(1, Some(json!("t")), json!({}));
    let mut reader = BufReader::new(post(port, &key, both, &call));
    let mut heard = String::new();
    while heard.matches("notifications/progress").count() < 3 {
        assert!(reader.read_line(&mut heard).unwrap() > 0, "{heard}");
    }
    board.message.store(true, Ordering::SeqCst);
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
    assert_eq!(answer["result"]["content"][0]["text"], "the message");
    for (n, beat) in beats.iter().enumerate() {
        assert_eq!(beat["params"]["progress"], n + 1);
        assert_eq!(beat["params"]["progressToken"], "t");
    }

    // So does that of a question about a file, and the person gets longer to answer.
    board.message.store(false, Ordering::SeqCst);
    let mut question = asking(5);
    question["params"]["_meta"] = json!({"progressToken": "q"});
    let mut reader = BufReader::new(post(port, &key, both, &question));
    let mut heard = String::new();
    while !heard.contains("\"progressToken\":\"q\"") {
        assert!(reader.read_line(&mut heard).unwrap() > 0, "{heard}");
    }
    assert!(board.told.load(Ordering::SeqCst));
    drop(reader);
    board.waiting.store(1, Ordering::SeqCst);
    until(|| board.stopped.swap(0, Ordering::SeqCst) == 1);
    board.message.store(true, Ordering::SeqCst);

    // No stream wanted, or no token: one JSON answer and a short wait.
    for (accept, token) in [("application/json", Some(json!(1))), (both, None)] {
        let mut answer = String::new();
        let call = watch(2, token, json!({"seconds": 9000}));
        post(port, &key, accept, &call)
            .read_to_string(&mut answer)
            .unwrap();
        assert!(
            answer.contains("content-type: application/json"),
            "{answer}"
        );
        assert!(!answer.contains("progress"), "{answer}");
    }
    assert_eq!(
        *lock(&board.asked),
        [json!(LONGEST_WAIT), json!(300), json!(300)]
    );

    // Closing the stream is how it is cancelled.
    board.message.store(false, Ordering::SeqCst);
    let stream = post(port, &key, both, &call);
    until(|| board.waiting.load(Ordering::SeqCst) == 4);
    drop(stream);
    until(|| board.stopped.load(Ordering::SeqCst) == 1);
}
