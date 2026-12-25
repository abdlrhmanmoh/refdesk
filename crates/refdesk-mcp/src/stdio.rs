//! MCP over standard input and output, one message per line: either on a board in this process, or passed on to
//! the window.

use crate::{Agent, Host, MOST, Stop, beat, client, lock, new_key, protocol, server::Calls, tools};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    path::Path,
    sync::{Mutex, mpsc},
    thread,
};

/// Serves a board in this process until `input` ends. Calls already made are finished and answered first, so the
/// caller can save and leave when this returns.
pub fn serve(host: &dyn Host, input: impl BufRead, output: impl Write + Send) -> io::Result<()> {
    let calls = Calls::default();
    lines(
        input,
        output,
        tools::instructions(true),
        None,
        false,
        &|agent, tool, args, stop| calls.run(host, agent, tool, args, stop),
    )
}

/// `refdesk mcp`: passes tool calls on to the window listening on `socket`, and answers everything else itself, so
/// that AI apps connect while the window is closed. `closed` may know a better reason than that the window is not open,
/// and `folder` is the name of the folder that the app works in, for the person to tell it from others.
#[cfg(not(target_arch = "wasm32"))]
pub fn forward(
    socket: &Path,
    closed: &(dyn Fn() -> Option<String> + Sync),
    folder: Option<String>,
    input: impl BufRead,
    output: impl Write + Send,
) -> io::Result<()> {
    let presence = client::Presence::default();
    lines(
        input,
        output,
        tools::instructions(false),
        folder,
        true,
        &|agent, tool, args, stop| {
            // Only an app that uses Refdesk is at the board, not every one that could. Told now, as this call may wait
            // for the person.
            presence.tell(socket, agent);
            let request = client::request(agent, tool, args, stop.is_told());
            let done = client::exchange(socket, &request, client::patience(tool), stop);
            done.unwrap_or_else(|e| {
                let better = matches!(e, client::Failure::Closed).then(closed);
                protocol::failed(better.flatten().unwrap_or_else(|| e.advice().to_owned()))
            })
        },
    )
}

type Run<'a> = dyn Fn(&Agent, &str, Value, &Stop) -> Value + Sync + 'a;

/// A message that does a tool call, or several at once.
struct Job {
    message: Value,
    agent: Agent,
    stop: Stop,
    /// Whether the client's version has words in progress.
    words: bool,
}

/// A call that can still be cancelled.
struct Running {
    id: Value,
    stop: Stop,
}

struct Session<'a, W> {
    output: Mutex<W>,
    instructions: &'a str,
    run: &'a Run<'a>,
    running: Mutex<Vec<Running>>,
}

impl<W: Write + Send> Session<'_, W> {
    fn answer(&self, message: Value, agent: &Agent, stop: &Stop) -> Option<Value> {
        protocol::handle(message, self.instructions, |tool, args| {
            (self.run)(agent, tool, args, stop)
        })
    }

    fn write(&self, message: &Value) {
        self.put(&mut lock(&self.output), message);
    }

    /// The caller holds the output, and not the list of running calls.
    fn put(&self, output: &mut W, message: &Value) -> bool {
        let mut line = message.to_string();
        line.push('\n');
        let put = output
            .write_all(line.as_bytes())
            .and_then(|()| output.flush());
        if put.is_err() {
            // Nobody is reading any more.
            lock(&self.running).iter().for_each(|r| r.stop.set());
        }
        put.is_ok()
    }

    /// [`answer`](Self::answer), with progress sent until it is there.
    fn answer_telling(&self, message: Value, token: Value, job: &Job) -> Option<Value> {
        thread::scope(|scope| {
            let (done, ended) = mpsc::channel::<()>();
            scope.spawn(move || {
                beat(&ended, |count| {
                    // With the output held, the answer cannot get ahead of this.
                    let mut output = lock(&self.output);
                    let live = lock(&self.running)
                        .iter()
                        .any(|r| r.stop.is(&job.stop) && !job.stop.is_set());
                    live && self.put(&mut output, &protocol::progress(&token, count, job.words))
                })
            });
            let reply = self.answer(message, &job.agent, &job.stop);
            drop(done);
            reply
        })
    }

    fn finish(&self, mut job: Job) {
        let reply = match job.message.take() {
            Value::Array(many) => {
                let all: Vec<Value> = many
                    .into_iter()
                    .filter_map(|m| self.answer(m, &job.agent, &job.stop))
                    .collect();
                (!all.is_empty()).then_some(Value::Array(all))
            }
            message => match protocol::waits(&message).cloned() {
                Some(token) => {
                    job.stop.tell();
                    self.answer_telling(message, token, &job)
                }
                None => self.answer(message, &job.agent, &job.stop),
            },
        };
        // A cancelled call was taken off the list, and gets no answer.
        let mut running = lock(&self.running);
        let Some(at) = running.iter().position(|r| r.stop.is(&job.stop)) else {
            return;
        };
        running.swap_remove(at);
        drop(running);
        if let Some(reply) = reply {
            self.write(&reply);
        }
    }
}

/// `person`: there is one to ask, so a call may wait for them.
fn lines<W: Write + Send>(
    mut input: impl BufRead,
    output: W,
    instructions: &str,
    folder: Option<String>,
    person: bool,
    run: &Run,
) -> io::Result<()> {
    let session = Session {
        output: Mutex::new(output),
        instructions,
        run,
        running: Mutex::new(Vec::new()),
    };
    let session = &session;
    let mut agent = Agent {
        id: new_key()?,
        name: "AI".into(),
        folder,
    };
    let mut words = true;
    thread::scope(|scope| {
        // Calls are done one after another in the order they came. Those that may wait for the person run beside them,
        // or one question would hold up all that comes after it.
        let (queue, jobs) = mpsc::channel::<Job>();
        scope.spawn(move || jobs.into_iter().for_each(|job| session.finish(job)));
        let mut line = Vec::new();
        let read = loop {
            line.clear();
            match (&mut input)
                .take(MOST as u64 + 1)
                .read_until(b'\n', &mut line)
            {
                Ok(0) => break Ok(()),
                Ok(_) => {}
                Err(e) => break Err(e),
            }
            if line.len() > MOST && !line.ends_with(b"\n") {
                if let Err(e) = input.skip_until(b'\n') {
                    break Err(e);
                }
                session.write(&protocol::error(
                    Value::Null,
                    -32600,
                    "The message is too large",
                    None,
                ));
                continue;
            }
            if line.trim_ascii().is_empty() {
                continue;
            }
            let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                session.write(&protocol::error(
                    Value::Null,
                    -32700,
                    "This is not JSON",
                    None,
                ));
                continue;
            };
            if let Some(name) = protocol::name_of(&message) {
                agent.name = protocol::tidy(&name);
            }
            if message["method"] == "notifications/cancelled" {
                let cancelled = &message["params"]["requestId"];
                lock(&session.running).retain(|r| {
                    let hit = &r.id == cancelled;
                    if hit {
                        r.stop.set();
                    }
                    !hit
                });
                continue;
            }
            if message["method"] == "initialize" {
                words = message["params"]["protocolVersion"] != "2024-11-05";
            }
            let call = message["method"] == "tools/call";
            if !(call || message.as_array().is_some_and(|many| !many.is_empty())) {
                if let Some(reply) = session.answer(message, &agent, &Stop::default()) {
                    session.write(&reply);
                }
                continue;
            }
            let id = message.get("id").cloned().unwrap_or(json!(null));
            let stop = Stop::default();
            lock(&session.running).push(Running {
                id,
                stop: stop.clone(),
            });
            let job = Job {
                message,
                agent: agent.clone(),
                stop,
                words,
            };
            let aside = person && call && protocol::names_files(&job.message);
            if aside {
                scope.spawn(move || session.finish(job));
            } else if queue.send(job).is_err() {
                break Ok(());
            }
        };
        lock(&session.running).iter().for_each(|r| r.stop.leave());
        drop(queue);
        read
    })
}
