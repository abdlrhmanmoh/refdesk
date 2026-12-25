//! One HTTP request per connection, ported from the web version's live.rs and mcp.js.

use crate::{
    Agent, MOST, Stop, beat, lock, new_key, protocol,
    server::{BUSY, PATIENCE, Shared, Sock, Until, Watcher, send},
    tools,
};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader, Read},
    net::{Shutdown, TcpStream},
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

const HEADERS: u64 = 32 << 10;
const BATCH: usize = 50;
const SESSIONS: usize = 256;

/// What older clients are remembered by. Newer ones keep no session.
#[derive(Default)]
pub struct Sessions {
    /// Session id and the name the app gave with "initialize", oldest first.
    named: Mutex<VecDeque<(String, String)>>,
    /// Calls a session may still cancel: session, request id, stop.
    running: Mutex<Vec<(String, Value, Stop)>>,
}

impl Sessions {
    fn name(&self, id: &str) -> Option<String> {
        lock(&self.named)
            .iter()
            .find(|s| s.0 == id)
            .map(|s| s.1.clone())
    }
}

struct Head {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
}

impl Head {
    fn get(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|h| h.0 == name)
            .map(|h| h.1.as_str())
    }
}

/// A line without its end, or None if it is longer than `left` or not text.
fn line(r: &mut impl BufRead, left: &mut u64) -> Option<String> {
    let mut line = String::new();
    let n = r.by_ref().take(*left).read_line(&mut line).ok()?;
    *left -= n as u64;
    line.ends_with('\n').then(|| line.trim_end().to_owned())
}

fn head(r: &mut impl BufRead) -> Option<Head> {
    let mut left = HEADERS;
    let first = line(r, &mut left)?;
    let mut words = first.split(' ');
    let (method, path) = (words.next()?.to_owned(), words.next()?.to_owned());
    if !words.next()?.starts_with("HTTP/1.") {
        return None;
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    loop {
        let l = line(r, &mut left)?;
        if l.is_empty() {
            return Some(Head {
                method,
                path,
                headers,
            });
        }
        let (name, value) = l.split_once(':')?;
        if name.is_empty() || name.contains(char::is_whitespace) {
            return None;
        }
        let name = name.to_ascii_lowercase();
        // Two of these could be read one way by us and another way by something in between.
        let single = [
            "host",
            "origin",
            "content-length",
            "transfer-encoding",
            "mcp-session-id",
        ];
        if single.contains(&name.as_str()) && headers.iter().any(|h| h.0 == name) {
            return None;
        }
        headers.push((name, value.trim().to_owned()));
    }
}

/// The body, or the status that says what is wrong with it.
fn body(r: &mut impl BufRead, head: &Head) -> Result<Vec<u8>, u16> {
    let mut body = Vec::new();
    match (head.get("transfer-encoding"), head.get("content-length")) {
        (Some(how), None) if how.eq_ignore_ascii_case("chunked") => {
            let mut left = HEADERS;
            loop {
                let size = line(r, &mut 1024).ok_or(400u16)?;
                let size = size.split(';').next().unwrap_or_default().trim();
                let n = usize::from_str_radix(size, 16).map_err(|_| 400u16)?;
                if n == 0 {
                    // Trailers, up to the empty line.
                    while !line(r, &mut left).ok_or(400u16)?.is_empty() {}
                    break;
                }
                if n > MOST - body.len() {
                    return Err(413);
                }
                if r.by_ref()
                    .take(n as u64)
                    .read_to_end(&mut body)
                    .map_err(|_| 400u16)?
                    < n
                    || line(r, &mut 2).as_deref() != Some("")
                {
                    return Err(400);
                }
            }
        }
        (None, length) => {
            let n: u64 = length.map_or(Ok(0), str::parse).map_err(|_| 400u16)?;
            if n > MOST as u64 {
                return Err(413);
            }
            if r.take(n).read_to_end(&mut body).map_err(|_| 400u16)? < n as usize {
                return Err(400);
            }
        }
        _ => return Err(400),
    }
    Ok(body)
}

fn answer(stream: &mut TcpStream, status: u16, body: Option<&Value>, more: &str) -> io::Result<()> {
    let word = match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let body = body.map_or_else(String::new, Value::to_string);
    let kind = if body.is_empty() {
        ""
    } else {
        "content-type: application/json\r\n"
    };
    let head = format!(
        "HTTP/1.1 {status} {word}\r\n{kind}content-length: {}\r\ncache-control: no-store\r\nx-content-type-options: nosniff\r\nconnection: close\r\n{more}\r\n",
        body.len()
    );
    send(stream, &[head.as_bytes(), body.as_bytes()].concat())
}

/// Starts a stream of events, which ends when the connection does.
const EVENTS: &[u8] = b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-store\r\nx-content-type-options: nosniff\r\nx-accel-buffering: no\r\nconnection: close\r\n\r\n";

fn event(stream: &mut TcpStream, message: &Value) -> io::Result<()> {
    send(
        stream,
        format!("event: message\ndata: {message}\n\n").as_bytes(),
    )
}

/// Answers with a stream: progress while `call` waits, then its reply.
fn telling(
    stream: &mut TcpStream,
    token: &Value,
    stop: &Stop,
    call: impl FnOnce() -> Option<Value>,
) -> io::Result<()> {
    let mut beats = stream.try_clone()?;
    send(stream, EVENTS)?;
    let reply = thread::scope(|scope| {
        let (done, ended) = mpsc::channel::<()>();
        scope.spawn(move || {
            beat(&ended, |count| {
                if stop.is_set() {
                    return false;
                }
                let sent = event(&mut beats, &protocol::progress(token, count, true));
                if sent.is_err() {
                    // The client is gone.
                    stop.set();
                }
                sent.is_ok()
            })
        });
        let reply = call();
        drop(done);
        reply
    });
    reply.map_or(Ok(()), |reply| event(stream, &reply))
}

/// Answers before the request was read to its end. Closing right away would reset the connection and lose the
/// answer, so what is still coming is read and thrown away for a moment.
fn refuse(stream: &mut TcpStream, status: u16, message: &str) -> io::Result<()> {
    let body = protocol::error(Value::Null, -32000, message, None);
    answer(stream, status, Some(&body), "")?;
    stream.close(Shutdown::Write);
    let mut rest = Until(stream, Instant::now() + Duration::from_secs(1)).take(2 * MOST as u64);
    io::copy(&mut rest, &mut io::sink())?;
    Ok(())
}

pub fn busy(mut stream: TcpStream) -> io::Result<()> {
    refuse(&mut stream, 503, BUSY)
}

/// Takes as long whatever the first wrong byte is, so the key cannot be guessed one letter at a time.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && std::hint::black_box(a.iter().zip(b).fold(0, |d, (a, b)| d | (a ^ b))) == 0
}

/// Header values that are not plain ASCII come as `=?base64?...?=`.
fn plain(value: &str) -> Option<String> {
    let Some(packed) = value
        .strip_prefix("=?base64?")
        .and_then(|v| v.strip_suffix("?="))
    else {
        return Some(value.to_owned());
    };
    String::from_utf8(B64.decode(packed).ok()?).ok()
}

/// The first word of a user agent, when it names an app and not the library it is built with.
fn from_agent(agent: &str) -> Option<&str> {
    let name = agent.split_once('/')?.0;
    let word = name
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-');
    if !word || !(3..=31).contains(&name.len()) || !name.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let low = name.to_ascii_lowercase();
    let library = [
        "node",
        "undici",
        "okhttp",
        "axios",
        "java",
        "go-http-client",
        "mozilla",
    ];
    (!library.contains(&low.as_str()) && !low.starts_with("python")).then_some(name)
}

pub fn serve(shared: &Shared, mut stream: TcpStream, port: u16, path: &str) -> io::Result<()> {
    let mut reader = BufReader::new(Until(&mut stream, Instant::now() + PATIENCE));
    let Some(head) = head(&mut reader) else {
        drop(reader);
        return refuse(&mut stream, 400, "The request could not be read");
    };
    // Only this computer's own names, and never a website in a browser.
    let mine = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    let local = head
        .get("host")
        .is_some_and(|h| mine.iter().any(|m| m == h))
        && head
            .get("origin")
            .is_none_or(|o| mine.iter().any(|m| o.strip_prefix("http://") == Some(m)));
    if !local {
        drop(reader);
        return refuse(&mut stream, 403, "Not allowed from here");
    }
    let asked = head.path.split('?').next().unwrap_or_default();
    if !same(asked.as_bytes(), path.as_bytes()) {
        drop(reader);
        return refuse(
            &mut stream,
            404,
            "This address is not in use. Copy a new one from Refdesk.",
        );
    }
    let sessions = &shared.http;
    let session = head.get("mcp-session-id");
    if head.method == "DELETE" {
        drop(reader);
        lock(&sessions.named).retain(|s| Some(s.0.as_str()) != session);
        return answer(&mut stream, 200, None, "");
    }
    if head.method != "POST" {
        drop(reader);
        let body = protocol::error(Value::Null, -32000, "Send MCP messages with POST", None);
        return answer(&mut stream, 405, Some(&body), "allow: POST\r\n");
    }
    if head
        .get("expect")
        .is_some_and(|e| e.eq_ignore_ascii_case("100-continue"))
    {
        send(reader.get_mut().0, b"HTTP/1.1 100 Continue\r\n\r\n")?;
    }
    let body = body(&mut reader, &head);
    drop(reader);
    let text = match body {
        Ok(text) => text,
        Err(413) => return refuse(&mut stream, 413, "The message is too large"),
        Err(status) => return refuse(&mut stream, status, "The request could not be read"),
    };
    let Ok(message) = serde_json::from_slice::<Value>(&text) else {
        let body = protocol::error(Value::Null, -32700, "This is not JSON", None);
        return answer(&mut stream, 400, Some(&body), "");
    };
    drop(text);

    let known = session.and_then(|id| sessions.name(id).map(|name| (id, name)));
    let stop = Stop::default();
    let _watcher = Watcher::new(&stream, &stop, |_| {})?;
    let one = |message: Value, told: bool| -> Option<Value> {
        let name = protocol::name_of(&message)
            .or_else(|| {
                known
                    .as_ref()
                    .map(|k| k.1.clone())
                    .filter(|n| !n.is_empty())
            })
            .or_else(|| {
                head.get("user-agent")
                    .and_then(from_agent)
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        let name = protocol::tidy(&name);
        let session = known.as_ref().map(|k| k.0);
        let agent = Agent {
            id: session.map_or_else(|| name.clone(), str::to_owned),
            name,
            folder: None,
        };
        let request = message["id"].clone();
        // Only within a session: two apps without one may well use the same request ids.
        if let Some(session) = session {
            if message["method"] == "notifications/cancelled" {
                let cancelled = &message["params"]["requestId"];
                let running = lock(&sessions.running);
                let found = running
                    .iter()
                    .filter(|r| r.0 == session && &r.1 == cancelled);
                found.for_each(|r| r.2.set());
            } else if message["method"] == "tools/call" {
                lock(&sessions.running).push((session.to_owned(), request, stop.clone()));
            }
        }
        protocol::handle(message, tools::instructions(false), told, |tool, args| {
            shared.calls.run(&*shared.host, &agent, tool, args, &stop)
        })
    };
    let done = || lock(&sessions.running).retain(|r| !r.2.is(&stop));

    // Apps from early 2025 may send several messages at once.
    let message = match message {
        Value::Array(many) => {
            let all: Vec<Value> = many
                .into_iter()
                .take(BATCH)
                .filter_map(|m| one(m, false))
                .collect();
            done();
            return if all.is_empty() {
                answer(&mut stream, 202, None, "")
            } else {
                answer(&mut stream, 200, Some(&Value::Array(all)), "")
            };
        }
        message => message,
    };
    // Newer apps repeat parts of the message in headers, so that proxies can trust them.
    let new = protocol::modern(&message);
    if let (Some(version), Some(id)) = (new, message.get("id")) {
        let call = message["method"] == "tools/call";
        let want = [
            ("mcp-protocol-version", Some(version)),
            ("mcp-method", message.get("method")),
            ("mcp-name", message["params"].get("name")),
        ];
        for (header, value) in &want[..if call { 3 } else { 2 }] {
            let got = head.get(header).and_then(plain);
            if got.is_none() || got.as_deref() != value.and_then(Value::as_str) {
                let why = format!("Header mismatch: {header} must match the message");
                let body = protocol::error(id.clone(), -32020, &why, None);
                return answer(&mut stream, 400, Some(&body), "");
            }
        }
    }
    let new = new.is_some();
    let takes_events = head
        .get("accept")
        .is_some_and(|a| a.contains("text/event-stream"));
    if let Some(token) = protocol::waits(&message).filter(|_| takes_events) {
        let token = token.clone();
        stop.tell();
        let sent = telling(&mut stream, &token, &stop, || one(message, true));
        done();
        return sent;
    }
    let greeting = protocol::name_of(&message);
    let reply = one(message, false);
    done();
    let Some(reply) = reply else {
        return answer(&mut stream, 202, None, "");
    };
    let status = match reply["error"]["code"].as_i64() {
        Some(-32600 | -32022) => 400,
        Some(-32601) if new => 404,
        _ => 200,
    };
    let mut more = String::new();
    if reply["result"]["protocolVersion"].is_string()
        && let Ok(id) = new_key()
    {
        more = format!("mcp-session-id: {id}\r\n");
        let mut named = lock(&sessions.named);
        if named.len() >= SESSIONS {
            named.pop_front();
        }
        named.push_back((id, greeting.unwrap_or_default()));
    }
    answer(&mut stream, status, Some(&reply), &more)
}
