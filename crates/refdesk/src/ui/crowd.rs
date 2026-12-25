//! Many AIs at one board, each through a real `refdesk mcp`, while the person
//! talks to one of them.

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
    /// Wait for the person.
    fn watch(&mut self) {
        self.begin("board_watch", json!({"seconds": 60}));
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
            let ais = w.h.state().company.ais();
            ais.iter().filter(|ai| ai.open).count() == count
        });
    }
    #[track_caller]
    fn click(&mut self, name: &str) {
        self.h.get_by_label(name).click();
        self.h.run();
    }
    /// Write in the box for a message, to whom it says.
    #[track_caller]
    fn write(&mut self, to: &str, words: &str) {
        assert!(self.shows(&format!("To {to}")));
        self.h.event(egui::Event::Text(words.into()));
        self.h.run();
        self.h.key_press(Key::Enter);
        self.h.run();
    }
    fn slash(&mut self) {
        let middle = self.h.state().widget.rect().center();
        self.h.hover_at(middle + vec2(100., -50.));
        self.h.key_press(Key::Slash);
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
fn among_fifteen_ais_each_message_and_each_undo_stays_with_the_one_it_is_for() {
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

    // The person chooses one of the five.
    w.slash();
    w.click("To Pi · game 2");
    w.click("4 others");
    for name in ["Pi · website", "Claude Code · website", "Codex · game"] {
        assert!(w.shows(&format!("{name}, working")));
    }
    w.click("Pi · game, working");
    game.watch();
    w.until("it waits", |w| w.shows("Pi · game is listening"));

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
    // The one that is waiting is the one that the person chose, and gets it.
    w.write("Pi · game", "bluer");
    assert_eq!(game.end()["message"], "bluer");
    pi.watch();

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

    // One closes with something still to be read, while another waits.
    w.slash();
    w.click("To Pi · game");
    w.click("Claude Code · website, working");
    w.write("Claude Code · website", "rounder");
    w.until("it waits", |w| {
        w.shows("Your message waits for Claude Code · website.")
    });
    let claude = claude.close();
    w.until("it is closed", |w| {
        w.shows("Claude Code · website has closed.")
    });
    assert!(!claude.contains("rounder"));
    // What it did can still be taken back.
    let bar = w.h.state().company.summary().text;
    w.click(&bar);
    w.click("Undo: Claude Code · website changed 1 item");
    assert_eq!(w.item(), 1000.);
    game.undo();
    assert_eq!(w.item(), first);
    assert!(w.shows("Claude Code · website has closed."), "also here");
    w.click("Who gets your message?");
    w.click("Codex · game, working");
    assert!(!w.shows("has closed"));
    assert!(w.shows("To Codex · game"));
    assert_eq!(codex.call("board_read", json!({}))["message"], "rounder");

    let [pi, game, codex, game2] = [pi, game, codex, game2].map(App::close);
    w.until_open(0);
    let all = [&left[..], &[pi, game2]].concat();
    for heard in all.iter().chain([&codex, &claude]) {
        assert!(!heard.contains("bluer"));
    }
    for heard in all.iter().chain([&game]) {
        assert!(!heard.contains("rounder"));
    }
}
