//! A board made of counters, and small clients for each way in.
#![allow(dead_code)]

use refdesk_mcp::{Agent, Host, Reply, Server, Stop, new_key};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

pub const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\n\x00\xffnot really";

#[derive(Default)]
pub struct Fake {
    pub revision: Mutex<u64>,
    /// Every call made: who, what, with which arguments.
    pub log: Mutex<Vec<(Agent, String, Value)>>,
    busy: Mutex<HashSet<String>>,
    /// Set if one agent ever had two calls inside at once.
    pub overlapped: Mutex<bool>,
    pub watching: Mutex<usize>,
    /// Calls that ended because their stop turned true.
    pub stopped: Mutex<usize>,
    /// Whose app came, and whose went.
    pub here: Mutex<Vec<(String, bool)>>,
    /// Whose answer did not arrive.
    pub lost: Mutex<Vec<String>>,
}

impl Fake {
    fn watch(&self, args: &Value, stop: &Stop) -> Reply {
        let from = *self.revision.lock().unwrap();
        let until = Instant::now() + Duration::from_secs(args["seconds"].as_u64().unwrap_or(25));
        *self.watching.lock().unwrap() += 1;
        let said = loop {
            let now = *self.revision.lock().unwrap();
            if now != from {
                break format!("changed to {now}");
            }
            if stop.is_set() {
                *self.stopped.lock().unwrap() += 1;
                break "stopped".into();
            }
            if Instant::now() > until {
                break "nothing".into();
            }
            thread::sleep(Duration::from_millis(2));
        };
        *self.watching.lock().unwrap() -= 1;
        Reply::text(said)
    }
}

impl Host for Fake {
    fn here(&self, agent: &Agent, there: bool) {
        self.here.lock().unwrap().push((agent.id.clone(), there));
    }

    fn lost(&self, agent: &Agent, _: &Stop) {
        self.lost.lock().unwrap().push(agent.id.clone());
    }

    fn call(&self, agent: &Agent, tool: &str, args: Value, stop: &Stop) -> Result<Reply, String> {
        self.log
            .lock()
            .unwrap()
            .push((agent.clone(), tool.into(), args.clone()));
        if tool == "board_watch" {
            return Ok(self.watch(&args, stop));
        }
        if !self.busy.lock().unwrap().insert(agent.id.clone()) {
            *self.overlapped.lock().unwrap() = true;
        }
        let until = Instant::now() + Duration::from_millis(args["sleep"].as_u64().unwrap_or(0));
        while Instant::now() < until && !stop.is_set() {
            thread::sleep(Duration::from_millis(2));
        }
        if stop.is_set() {
            *self.stopped.lock().unwrap() += 1;
        }
        self.busy.lock().unwrap().remove(&agent.id);
        match tool {
            "board_edit" => {
                let mut revision = self.revision.lock().unwrap();
                *revision += 1;
                Ok(Reply::json(&json!({"ids": [*revision]})))
            }
            "board_view" => Ok(Reply::json(&json!({"region": [0, 0, 10, 10]}))
                .picture("image/png", PICTURE.to_vec())
                .and("also this")),
            "board_say" if args["text"] == "panic" => panic!("a bug in the board"),
            "board_history" => Err("nothing to do".into()),
            _ => Ok(Reply::text(format!("did {tool}"))),
        }
    }
}

/// Waits for another thread to get somewhere.
pub fn until(what: impl Fn() -> bool) {
    let limit = Instant::now() + Duration::from_secs(10);
    while !what() {
        assert!(Instant::now() < limit, "waited too long");
        thread::sleep(Duration::from_millis(2));
    }
}

pub struct Window {
    pub host: Arc<Fake>,
    pub server: Server,
    pub key: String,
    pub port: u16,
    pub socket: PathBuf,
    pub dir: tempfile::TempDir,
}

impl Window {
    pub fn open() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("ipc/live.sock");
        let host = Arc::new(Fake::default());
        let mut server = Server::new(host.clone());
        server.listen_socket(&socket).unwrap();
        let key = new_key().unwrap();
        // Port 0: any free one, never the ports of a real Refdesk.
        let port = server.listen_http(&key, 0..=0).unwrap();
        Self {
            host,
            server,
            key,
            port,
            socket,
            dir,
        }
    }

    /// Sends raw bytes and reads until the server closes.
    pub fn raw(&self, request: &[u8]) -> (u16, String, String) {
        let mut stream = self.connect();
        // The server may answer and close before everything is sent.
        let _ = stream.write_all(request);
        response(stream)
    }

    pub fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        stream
    }

    pub fn request(&self, method: &str, path: &str, headers: &str, body: &str) -> Vec<u8> {
        let host = if headers.starts_with("host:") {
            String::new()
        } else {
            format!("host: 127.0.0.1:{}\r\n", self.port)
        };
        format!(
            "{method} {path} HTTP/1.1\r\n{host}{headers}content-length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    pub fn path(&self) -> String {
        format!("/mcp/{}", self.key)
    }

    /// POSTs a message to the right address. Returns status, headers and the body as JSON.
    pub fn post(&self, headers: &str, message: &Value) -> (u16, String, Value) {
        let (status, head, body) =
            self.raw(&self.request("POST", &self.path(), headers, &message.to_string()));
        let body = if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&body).unwrap()
        };
        (status, head, body)
    }
}

pub fn response(mut stream: TcpStream) -> (u16, String, String) {
    let mut all = Vec::new();
    let _ = stream.read_to_end(&mut all);
    let all = String::from_utf8(all).unwrap();
    let Some((head, body)) = all.split_once("\r\n\r\n") else {
        return (0, String::new(), all);
    };
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, head.to_owned(), body.to_owned())
}

pub fn rpc(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

pub fn tool(id: u64, name: &str, args: Value) -> Value {
    rpc(id, "tools/call", json!({"name": name, "arguments": args}))
}

/// The first text block of a tool's answer.
pub fn text(reply: &Value) -> &str {
    reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text in {reply}"))
}
