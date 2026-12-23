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

#[cfg(not(target_arch = "wasm32"))]
pub use client::call;
pub use server::{PORTS, Server};
#[cfg(not(target_arch = "wasm32"))]
pub use stdio::forward;
pub use stdio::serve;
pub use tools::tools;

use serde_json::Value;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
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
}

/// Who is calling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    /// Stays the same for one session of one AI app. Apps that keep no session are told apart by name only.
    pub id: String,
    /// What people see next to a cursor, such as "Claude Code".
    pub name: String,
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

/// Turns true when the client went away or cancelled the call.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    pub fn set(&self) {
        self.0.store(true, Ordering::Release);
    }
    fn is(&self, other: &Stop) -> bool {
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

/// The largest message in either direction: enough for a 16 MB picture written as base64.
const MOST: usize = 24 << 20;

/// Locks even after another thread panicked: none of the guarded lists can be left half changed.
fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
