//! MCP over standard input and output, one message per line: either on a board in this process, or passed on to
//! the window.

use crate::{
    Agent, Host, MOST, Reply, Stop, beat, client, lock, new_key, protocol, server::Calls, tools,
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    path::Path,
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

/// How long a window that was just asked to open may take.
const OPENING: Duration = Duration::from_secs(25);
/// A board_watch this old when another call comes was not sent together with it.
pub(crate) const SETTLED: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 10_000 });

/// Serves a board in this process until `input` ends. Calls already made are finished and answered first, so the
/// caller can save and leave when this returns. A waiting board_watch is stopped.
pub fn serve(host: &dyn Host, input: impl BufRead, output: impl Write + Send) -> io::Result<()> {
    let calls = Calls::default();
    lines(
        input,
        output,
        tools::instructions(true),
        false,
        &|agent, tool, args, stop| calls.run(host, agent, tool, args, stop),
    )
}

/// `refdesk mcp`: passes tool calls on to the window listening on `socket`, and answers everything else itself, so
/// that AI apps connect while the window is closed. `open` may start the window when a call finds none.
#[cfg(not(target_arch = "wasm32"))]
pub fn forward(
    socket: &Path,
    open: Option<&(dyn Fn() + Sync)>,
    input: impl BufRead,
    output: impl Write + Send,
) -> io::Result<()> {
    let opened: Mutex<Option<Instant>> = Mutex::new(None);
    lines(
        input,
        output,
        tools::instructions(false),
        true,
        &|agent, tool, args, stop| {
            let request = client::request(agent, tool, args, stop.is_told());
            let exchange = || client::exchange(socket, &request, client::patience(tool), stop);
            let mut done = exchange();
            if let (Err(client::Failure::Closed), Some(open)) = (&done, open) {
                {
                    // Several calls may find it closed at once; one window is enough.
                    let mut last = lock(&opened);
                    if last.is_none_or(|t| t.elapsed() > 2 * OPENING) {
                        open();
                        *last = Some(Instant::now());
                    }
                }
                let until = Instant::now() + OPENING;
                while matches!(done, Err(client::Failure::Closed))
                    && Instant::now() < until
                    && !stop.is_set()
                {
                    thread::sleep(Duration::from_millis(100));
                    done = exchange();
                }
            }
            done.unwrap_or_else(|e| protocol::failed(e.advice()))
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
    /// When it began, if it only waits.
    waits: Option<Instant>,
    /// Ended because another call came, so it is still owed an answer.
    replaced: bool,
}

struct Session<'a, W> {
    output: Mutex<W>,
    instructions: &'a str,
    run: &'a Run<'a>,
    running: Mutex<Vec<Running>>,
}

impl<W: Write + Send> Session<'_, W> {
    fn answer(&self, message: Value, agent: &Agent, stop: &Stop, told: bool) -> Option<Value> {
        protocol::handle(message, self.instructions, told, |tool, args| {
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
            let reply = self.answer(message, &job.agent, &job.stop, true);
            drop(done);
            reply
        })
    }

    fn finish(&self, mut job: Job) {
        let reply = match job.message.take() {
            Value::Array(many) => {
                let all: Vec<Value> = many
                    .into_iter()
                    .filter_map(|m| self.answer(m, &job.agent, &job.stop, false))
                    .collect();
                (!all.is_empty()).then_some(Value::Array(all))
            }
            message => match protocol::waits(&message).cloned() {
                Some(token) => {
                    job.stop.tell();
                    self.answer_telling(message, token, &job)
                }
                None => self.answer(message, &job.agent, &job.stop, false),
            },
        };
        // A cancelled call was taken off the list, and gets no answer.
        let mut running = lock(&self.running);
        let Some(at) = running.iter().position(|r| r.stop.is(&job.stop)) else {
            return;
        };
        let replaced = running.swap_remove(at).replaced;
        drop(running);
        if let Some(mut reply) = reply {
            // Ending it broke the connection to the window, which is no fault to report.
            if replaced && reply["result"]["isError"] == true {
                let mut stopped =
                    protocol::result(Ok(Reply::json(&json!({"asked": false, "stopped": true}))));
                reply["result"]["content"] = stopped["content"].take();
                if let Some(result) = reply["result"].as_object_mut() {
                    result.remove("isError");
                }
            }
            self.write(&reply);
        }
    }
}

/// `person`: there is one to ask, so a call may wait for them.
fn lines<W: Write + Send>(
    mut input: impl BufRead,
    output: W,
    instructions: &str,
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
                if let Some(reply) = session.answer(message, &agent, &Stop::default(), false) {
                    session.write(&reply);
                }
                continue;
            }
            let waits = call && message["params"]["name"] == "board_watch";
            let id = message.get("id").cloned().unwrap_or(json!(null));
            let stop = Stop::default();
            let mut running = lock(&session.running);
            // An app may give up on a wait without saying so, and that wait would take the next message. A new call
            // long after shows it has moved on; what the person says then is kept for whoever asks.
            for old in running.iter_mut() {
                if call && old.waits.is_some_and(|since| since.elapsed() >= SETTLED) {
                    old.replaced = true;
                    old.stop.set();
                }
            }
            running.push(Running {
                id,
                stop: stop.clone(),
                waits: waits.then(Instant::now),
                replaced: false,
            });
            drop(running);
            let job = Job {
                message,
                agent: agent.clone(),
                stop,
                words,
            };
            let aside = waits || person && call && protocol::names_files(&job.message);
            if aside {
                scope.spawn(move || session.finish(job));
            } else if queue.send(job).is_err() {
                break Ok(());
            }
        };
        for r in lock(&session.running).iter() {
            match r.waits {
                Some(_) => r.stop.set(),
                None => r.stop.leave(),
            }
        }
        drop(queue);
        read
    })
}
