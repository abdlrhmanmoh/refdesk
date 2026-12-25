//! The other end of the window's socket.

use crate::{
    Agent, Picture, Reply, Stop, lock,
    server::{Sock, send},
};
use anyhow::{Context, Result, anyhow, bail};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read},
    net::Shutdown,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(windows)]
use uds_windows::UnixStream;

const ANSWER: Duration = Duration::from_secs(120);

/// How long to wait for the answer. A board_watch may itself wait [`LONGEST_WAIT`](crate::LONGEST_WAIT), and a call
/// that names files may wait [`LONGEST_ASK`](crate::LONGEST_ASK) for the person.
pub fn patience(tool: &str) -> Duration {
    ANSWER
        + Duration::from_secs(match tool {
            "board_watch" => crate::LONGEST_WAIT,
            "board_edit" | "board_add_image" => crate::LONGEST_ASK,
            _ => 0,
        })
}
/// Pictures of the board come back as text.
const LARGEST_ANSWER: usize = 64 << 20;

#[derive(Debug)]
pub enum Failure {
    /// Nobody is listening, so nothing was sent and it is safe to try again.
    Closed,
    /// The call was sent, or partly: it may have been done.
    Lost,
    Silent,
}

impl Failure {
    pub fn advice(&self) -> &'static str {
        match self {
            Self::Closed => "Refdesk is not open. Ask the person to open Refdesk, then try again.",
            Self::Lost => {
                "The connection to Refdesk was lost before it answered. A change may have been made: check with board_read."
            }
            Self::Silent => {
                "The board did not answer. Ask the person to bring Refdesk to the front."
            }
        }
    }
}

pub fn read_line(r: &mut impl Read, most: usize) -> io::Result<Vec<u8>> {
    let mut line = Vec::new();
    BufReader::new(r.take(most as u64 + 1)).read_until(b'\n', &mut line)?;
    if line.pop() == Some(b'\n') {
        Ok(line)
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

/// `told`: the client hears that the call still runs, so the person may take their time.
pub fn request(agent: &Agent, tool: &str, args: Value, told: bool) -> Vec<u8> {
    let mut line = json!({"agent": {"id": agent.id, "name": agent.name}, "tool": tool});
    if let Some(folder) = &agent.folder {
        line["agent"]["folder"] = json!(folder);
    }
    line["args"] = args;
    if told {
        line["told"] = json!(true);
    }
    let mut line = line.to_string().into_bytes();
    line.push(b'\n');
    line
}

/// Sends one call and waits for its CallToolResult. Closing the connection is how a call is cancelled.
#[cfg(not(target_arch = "wasm32"))]
pub fn exchange(
    socket: &Path,
    request: &[u8],
    patience: Duration,
    stop: &Stop,
) -> Result<Value, Failure> {
    let mut stream = UnixStream::connect(socket).map_err(|_| Failure::Closed)?;
    // One that has no room answers without waiting for all of it, so look for an answer either way.
    let sent = send(&mut stream, request);
    // Short reads, to notice a cancellation.
    stream
        .read_within(Duration::from_millis(100))
        .map_err(|_| Failure::Lost)?;
    let until = Instant::now() + patience;
    let mut more = stream.another().map_err(|_| Failure::Lost)?;
    let mut reader = BufReader::new(stream.take(LARGEST_ANSWER as u64));
    let mut line = Vec::new();
    loop {
        match reader.read_until(b'\n', &mut line) {
            Ok(_) if line.ends_with(b"\n") => break,
            Ok(_) => return Err(Failure::Lost),
            Err(_) if sent.is_err() => return Err(Failure::Lost),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return Err(Failure::Lost),
        }
        if stop.is_set() {
            return Err(Failure::Lost);
        }
        if stop.has_left() {
            // Again each time, as the first may be read together with the call. The window may also have just
            // answered and closed, so an error means nothing.
            let _ = send(&mut more, b"\n");
        }
        if Instant::now() > until {
            return Err(Failure::Silent);
        }
    }
    serde_json::from_slice(&line).map_err(|_| Failure::Lost)
}

/// What a connection asks for that only says that the app is there, for as long as it lasts.
pub(crate) const HERE: &str = "here";

/// Tells the window that an app is there, from its first call to an open window until this is dropped.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub(crate) struct Presence(Arc<Mutex<Link>>);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Link {
    begun: bool,
    stream: Option<UnixStream>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Presence {
    /// Once more also after the window was closed and another one opened.
    pub fn tell(&self, socket: &Path, agent: &Agent) {
        if std::mem::replace(&mut lock(&self.0).begun, true) {
            return;
        }
        let (link, socket, agent) = (self.0.clone(), socket.to_owned(), agent.clone());
        std::thread::spawn(move || {
            let stay = || -> io::Result<()> {
                let mut stream = UnixStream::connect(&socket)?;
                send(&mut stream, &request(&agent, HERE, json!({}), false))?;
                lock(&link).stream = Some(stream.another()?);
                // Nothing comes but the end. A window of an older version answers, and ends it at once.
                io::copy(&mut stream, &mut io::sink()).map(drop)
            };
            let _ = stay();
            *lock(&link) = Link::default();
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Presence {
    fn drop(&mut self) {
        if let Some(stream) = lock(&self.0).stream.take() {
            stream.close(Shutdown::Both);
        }
    }
}

/// Does one tool call on the open window, for the command line. A failed call is an error with the window's words.
#[cfg(not(target_arch = "wasm32"))]
pub fn call(socket: &Path, tool: &str, args: Value) -> Result<Reply> {
    let agent = Agent {
        id: "cli".into(),
        name: "Terminal".into(),
        folder: None,
    };
    // Someone at a terminal waits as long as it takes.
    let line = request(&agent, tool, args, true);
    let result =
        exchange(socket, &line, patience(tool), &Stop::default()).map_err(|e| match e {
            Failure::Closed => anyhow!("Open Refdesk first: run refdesk on your desktop"),
            e => anyhow!(e.advice()),
        })?;
    let mut reply = Reply::default();
    for block in result["content"].as_array().context("Not an answer")? {
        if let Some(text) = block["text"].as_str() {
            reply.text.push(text.to_owned());
        } else if let (Some(data), Some(mime)) =
            (block["data"].as_str(), block["mimeType"].as_str())
        {
            reply.pictures.push(Picture {
                mime: mime.to_owned(),
                bytes: B64.decode(data)?,
            });
        }
    }
    if result["isError"] == true {
        bail!("{}", reply.text.join("\n"));
    }
    Ok(reply)
}
