//! The Model Context Protocol: messages, tool list and transports.
//!
//! The board side implements [`Host`]. This crate turns MCP messages into calls on it and carries them three ways:
//! [`serve`] (standard input and output, the board in the same process), [`Server`] (inside the window: a private
//! socket and an address on 127.0.0.1) and [`forward`] (`refdesk mcp`, which passes on to the window). [`call`] is
//! the one-shot client of the command line.

mod client;
mod http;
mod protocol;
mod server;
mod stdio;
mod tools;
#[cfg(all(test, unix))]
mod waiting;

#[cfg(not(target_arch = "wasm32"))]
pub use client::call;
pub use server::{PORTS, Server};
#[cfg(not(target_arch = "wasm32"))]
pub use stdio::forward;
pub use stdio::serve;
pub use tools::tools;

use serde_json::Value;
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::Duration,
};

/// The board, as the protocol sees it.
pub trait Host: Send + Sync {
    /// Does one tool call. `tool` is a name from [`tools`], `args` is always an object and is not validated.
    /// An `Err` is shown to the AI as the reason the call failed.
    ///
    /// Calls may block and come from several threads. One agent has only one call running at a time, except that
    /// `board_watch` runs beside the others. A call that waits must return soon after `stop` turns true, and must
    /// not mark anything as seen then, because nobody will read the answer.
    fn call(&self, agent: &Agent, tool: &str, args: Value, stop: &Stop) -> Result<Reply, String>;

    /// Asks the person whatever the call needs their leave for, and waits for the answer, up to [`LONGEST_ASK`] and
    /// until [`Stop::has_left`] at most. It runs before the call has its turn, so that the agent's other calls go on
    /// meanwhile, and an `Err` ends the call.
    fn ask(&self, _: &Agent, _tool: &str, _args: &Value, _: &Stop) -> Result<(), String> {
        Ok(())
    }

    /// The app of an agent that has called is there from now on, or has gone.
    fn here(&self, _: &Agent, _there: bool) {}

    /// The answer to the call with this `stop` did not reach `refdesk mcp`: the call was cancelled or the connection
    /// ended while it was on its way. Only told of the private socket, and an app can drop an answer without a word.
    fn lost(&self, _: &Agent, _: &Stop) {}
}

/// Who is calling.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Agent {
    /// Stays the same for one session of one AI app. Apps that keep no session are told apart by name only.
    pub id: String,
    /// What people see on its comments, such as "Claude Code".
    pub name: String,
    /// The name of the folder it works in, if that says anything. As it came from outside.
    pub folder: Option<String>,
}

/// What a tool answers.
#[derive(Debug, Default, PartialEq)]
pub struct Reply {
    /// Each is one block of text, usually JSON.
    pub text: Vec<String>,
    pub pictures: Vec<Picture>,
}

#[derive(Debug, PartialEq)]
pub struct Picture {
    /// "image/png" or "image/jpeg".
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl Reply {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: vec![text.into()],
            pictures: Vec::new(),
        }
    }
    pub fn json(value: &Value) -> Self {
        Self::text(value.to_string())
    }
    /// Another block of text, for remarks that must not break the JSON before them.
    pub fn and(mut self, text: impl Into<String>) -> Self {
        self.text.push(text.into());
        self
    }
    pub fn picture(mut self, mime: impl Into<String>, bytes: Vec<u8>) -> Self {
        self.pictures.push(Picture {
            mime: mime.into(),
            bytes,
        });
        self
    }
}

/// Turns true when the client went away or cancelled the call. A call that waits sleeps on it, so that it wakes at
/// once for that or for news.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<Signal>);

#[derive(Debug, Default)]
struct Signal {
    set: AtomicBool,
    left: AtomicBool,
    told: AtomicBool,
    /// Kept until the next [`Stop::wait`], so that a wake-up just before it is not lost.
    woken: Mutex<bool>,
    changed: Condvar,
}

impl Stop {
    pub fn is_set(&self) -> bool {
        self.0.set.load(Ordering::Acquire)
    }
    pub fn set(&self) {
        self.0.set.store(true, Ordering::Release);
        self.wake();
    }
    /// Whether it is no use to wait for the person, because the client went away.
    pub fn has_left(&self) -> bool {
        self.is_set() || self.0.left.load(Ordering::Acquire)
    }
    /// The client will say nothing more. What it asked for is still done, unless that takes the person's leave.
    pub(crate) fn leave(&self) {
        self.0.left.store(true, Ordering::Release);
        self.wake();
    }
    /// Whether the client is told that the call still runs, so that it does not give up on it after a minute.
    pub fn is_told(&self) -> bool {
        self.0.told.load(Ordering::Acquire)
    }
    pub(crate) fn tell(&self) {
        self.0.told.store(true, Ordering::Release);
    }
    /// Ends a [`wait`](Self::wait) without stopping the call.
    pub fn wake(&self) {
        *lock(&self.0.woken) = true;
        self.0.changed.notify_all();
    }
    /// Sleeps until [`set`](Self::set) or [`wake`](Self::wake), for `time` at most.
    pub fn wait(&self, time: Duration) {
        let (mut woken, _) = self
            .0
            .changed
            .wait_timeout_while(lock(&self.0.woken), time, |woken| !*woken && !self.is_set())
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *woken = false;
    }
    /// Whether both belong to the same call.
    pub fn is(&self, other: &Stop) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// A new secret for [`Server::listen_http`]: 32 characters from the system's randomness.
pub fn new_key() -> std::io::Result<String> {
    const LETTERS: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(std::io::Error::other)?;
    Ok(bytes
        .iter()
        .map(|b| LETTERS[usize::from(b & 31)] as char)
        .collect())
}

/// The longest a board_watch may wait, in seconds. A client that gave a progress token is sent progress while it
/// waits, and waits this long unless told: an empty wait costs a model turn, so it should outlast a pause at the
/// board. Not longer, because a client that ignores progress and gives up without saying so leaves its wait behind.
pub const LONGEST_WAIT: u64 = 1800;
/// How long it waits when not told, without progress. Common AI apps give up on a tool call after 60 s.
pub const DEFAULT_WAIT: u64 = 50;
/// The longest it may wait without progress.
const LONGEST_UNTOLD: u64 = 300;
/// The longest [`Host::ask`] may take with all its questions, in seconds.
pub const LONGEST_ASK: u64 = 300;

/// How often a waiting call tells its client that it is still running: several times in the 60 s after which
/// common apps give up.
const BEAT: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 15_000 });

/// Calls `tell` with 1, 2, 3 and so on, one each [`BEAT`], until `ended` is hung up or `tell` returns false.
fn beat(ended: &mpsc::Receiver<()>, mut tell: impl FnMut(u64) -> bool) {
    for count in 1.. {
        if ended.recv_timeout(BEAT) != Err(RecvTimeoutError::Timeout) || !tell(count) {
            break;
        }
    }
}

/// The largest message in either direction: enough for a 16 MB picture written as base64.
const MOST: usize = 24 << 20;

/// Locks even after another thread panicked: none of the guarded lists can be left half changed.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
