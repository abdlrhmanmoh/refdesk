//! Many AIs at one board, each through a real `refdesk mcp`, while the person
//! answers the comments of one of them.

use super::tests::{app, board};
use super::*;
use egui::{Key, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, PipeWriter, Write, pipe},
    sync::mpsc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// In an answer, and not in what every app is told at the start.
const TOLD: &str = r#"\"person_wrote\""#;
const PATIENCE: Duration = Duration::from_secs(20);

/// An AI app with a `refdesk mcp` of its own.
struct App {
    to: PipeWriter,
    from: mpsc::Receiver<String>,
    running: JoinHandle<()>,
    /// Everything it was ever told.
    heard: String,
}

impl App {
    fn open(socket: &Path, name: &str, folder: &str) -> Self {
        let (input, to) = pipe().unwrap();
        let (output, out) = pipe().unwrap();
        let (socket, folder) = (socket.to_owned(), Some(folder.to_owned()));
        let running = thread::spawn(move || {
            let input = BufReader::new(input);
            refdesk_mcp::forward(&socket, &|| None, folder, input, out).unwrap();
        });
        let (heard, from) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let _ = heard.send(line.unwrap());
            }
        });
        let mut app = Self {
            to,
            from,
            running,
            heard: String::new(),
        };
        app.say("initialize", json!({"clientInfo": {"name": name}}));
        app.hear();
        app
    }
    fn say(&mut self, method: &str, params: Value) {
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        writeln!(self.to, "{message}").unwrap();
    }
    #[track_caller]
    fn hear(&mut self) -> Value {
        let line = self.from.recv_timeout(PATIENCE).unwrap();
        self.heard += &line;
        serde_json::from_str(&line).unwrap()
    }
    /// Begin a call, to be ended with [`end`](Self::end).
    fn begin(&mut self, tool: &str, args: Value) {
        self.say("tools/call", json!({"name": tool, "arguments": args}));
    }
    #[track_caller]
    fn end(&mut self) -> Value {
        let reply = self.hear();
        assert_ne!(reply["result"]["isError"], true, "{reply}");
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    #[track_caller]
    fn call(&mut self, tool: &str, args: Value) -> Value {
        self.begin(tool, args);
        self.end()
    }
    /// Move the first item to `x`.
    #[track_caller]
    fn shift(&mut self, x: i32) {
        let op = json!({"op": "transform", "id": 1, "x": x});
        self.call("board_edit", json!({"ops": [op]}));
    }
    #[track_caller]
    fn undo(&mut self) -> Value {
        self.call("board_history", json!({"direction": "undo"}))
    }
    /// End it, and return what it was told.
    fn close(self) -> String {
        drop(self.to);
        self.running.join().unwrap();
        self.heard + &self.from.iter().collect::<String>()
    }
}

/// The folder comes first, so that it goes last: the server waits for its
/// socket when the window closes.
struct Window {
    h: Harness<'static, BoardApp>,
    socket: PathBuf,
    _dir: tempfile::TempDir,
}

impl Window {
    fn new() -> Self {
        let (board, dir) = board();
        let socket = dir.path().join("ipc/live.sock");
        let mut h = app(board, &socket);
        h.set_size(vec2(1280., 760.));
        h.run();
        Self {
            h,
            socket,
            _dir: dir,
        }
    }
    fn shows(&self, part: &str) -> bool {
        self.h.query_all_by_label_contains(part).next().is_some()
    }
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let limit = Instant::now() + PATIENCE;
        while !done(self) {
            assert!(Instant::now() < limit, "never happened: {what}");
            thread::sleep(Duration::from_millis(1));
            self.h.step();
        }
        self.h.run();
    }
    fn until_open(&mut self, count: usize) {
        self.until("so many", |w| {
            let company = &w.h.state().company;
            let ais = company.ais();
            ais.iter().filter(|ai| company.is_here(&ai.id)).count() == count
        });
    }
    #[track_caller]
    fn click(&mut self, name: &str) {
        self.h.get_by_label(name).click();
        self.h.run();
    }
    /// Answer a comment, at its mark.
    #[track_caller]
    fn answer(&mut self, comment: u64, words: &str) {
        self.h.state_mut().show_comment(comment);
        self.h.run();
        self.h.get_by_label("Answer").focus();
        self.h.run();
        self.h.event(egui::Event::Text(words.into()));
        self.h.run();
        self.h.key_press(Key::Enter);
        self.h.run();
    }
    fn item(&self) -> f64 {
        lock(&self.h.state().board).get(1).unwrap().bounds[0]
    }
    fn count(&self) -> usize {
        lock(&self.h.state().board).doc.items.len()
    }
}

#[test]
fn among_fifteen_ais_each_answer_and_each_undo_stays_with_the_one_it_is_for() {
    let mut w = Window::new();
    let mut stay = Vec::new();
    for (n, (name, folder)) in [
        ("pi", "website"),
        ("pi", "game"),
        ("claude-code", "website"),
        ("codex-mcp-client", "game"),
        ("pi", "game"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut app = App::open(&w.socket, name, folder);
        app.call("board_read", json!({}));
        w.until_open(n + 1);
        stay.push(app);
    }
    let [mut pi, mut game, mut claude, mut codex, mut game2] =
        <[App; 5]>::try_from(stay).ok().unwrap();

    // Two of them ask the person something.
    let ask = |app: &mut App| {
        let op = json!({"op": "comment", "id": 1, "text": "Like this?"});
        let id = app.call("board_edit", json!({"ops": [op]}))["ids"][0].clone();
        id.as_u64().unwrap()
    };
    let (of_game, of_claude) = (ask(&mut game), ask(&mut claude));
    w.h.state_mut().help = Some(Help::Assistants);
    w.h.run();
    for name in ["Pi · website", "Pi · game 2", "Codex · game"] {
        assert!(w.shows(name));
    }
    w.click("Close");

    // Ten come, and all work at once.
    let ten: Vec<App> = thread::scope(|scope| {
        let socket = &w.socket;
        let come = |n: i32| {
            scope.spawn(move || {
                let mut app = App::open(socket, "pi", "visit");
                app.call("board_read", json!({}));
                let op = json!({"op": "note", "x": n * 200, "y": 900, "text": "a"});
                app.call("board_edit", json!({"ops": [op]}));
                app
            })
        };
        let ten: Vec<_> = (0..10).map(come).collect();
        ten.into_iter().map(|app| app.join().unwrap()).collect()
    });
    w.until_open(15);
    assert_eq!(w.count(), 13);
    w.answer(of_game, "bluer");
    let told = format!("Comment {of_game}: bluer");
    assert_eq!(
        codex.call("board_view", json!({}))["person_wrote"],
        Value::Null
    );
    assert_eq!(game.call("board_view", json!({}))["person_wrote"], *told);
    assert_eq!(game.call("board_read", json!({}))["person_wrote"], *told);

    // Each takes back its own, and they leave.
    let left: Vec<String> = thread::scope(|scope| {
        let leave = |mut app: App| {
            scope.spawn(move || {
                assert!(app.undo().get("left").is_none());
                app.close()
            })
        };
        let ten: Vec<_> = ten.into_iter().map(leave).collect();
        ten.into_iter().map(|app| app.join().unwrap()).collect()
    });
    w.until_open(5);
    assert_eq!(w.count(), 3);

    // All move the same item. Undone from the last to the first, each finds it as
    // it had left it; out of turn it is left alone.
    let first = w.item();
    for (n, app) in [&mut game, &mut claude, &mut codex, &mut game2]
        .into_iter()
        .enumerate()
    {
        app.shift(1000 + n as i32);
    }
    game2.undo();
    codex.undo();
    assert_eq!(w.item(), 1001.);

    // One closes with something still to be read, and no other is told.
    w.answer(of_claude, "rounder");
    let claude = claude.close();
    w.until_open(4);
    assert!(!claude.contains("rounder"));
    for app in [&mut pi, &mut game, &mut codex] {
        let heard = app.call("board_view", json!({}));
        assert_eq!(heard["person_wrote"], Value::Null);
    }
    // What it did can still be taken back.
    let bar = w.h.state().company.summary().text;
    w.click(&bar);
    w.click("Undo: Claude Code · website changed 1 item");
    assert_eq!(w.item(), 1000.);
    game.undo();
    assert_eq!(w.item(), first);
    // It is still on the board for any that is asked to do the comments.
    let read = codex.call("board_read", json!({"limit": 0}));
    assert_eq!(read["person_wrote"], Value::Null);
    assert_eq!(read["comments"][1]["thread"][1]["text"], "rounder");

    let [pi, game, codex, game2] = [pi, game, codex, game2].map(App::close);
    w.until_open(0);
    for heard in left.iter().chain([&pi, &codex, &claude, &game2]) {
        assert!(!heard.contains(TOLD));
    }
    assert!(game.contains(TOLD));
}
