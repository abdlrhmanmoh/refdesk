//! MCP over standard input and output, one message per line: either on a board in this process, or passed on to
//! the window.

use crate::{Agent, Host, MOST, Stop, client, lock, new_key, protocol, server::Calls, tools};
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

/// Serves a board in this process until `input` ends. Calls already made are finished and answered first, so the
/// caller can save and leave when this returns. A waiting board_watch is stopped.
pub fn serve(host: &dyn Host, input: impl BufRead, output: impl Write + Send) -> io::Result<()> {
    let calls = Calls::default();
    lines(
        input,
        output,
        tools::instructions(true),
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
        &|agent, tool, args, stop| {
            let request = client::request(agent, tool, args);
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
}

struct Session<'a, W> {
    output: Mutex<W>,
    instructions: &'a str,
    run: &'a Run<'a>,
    /// Calls that can still be cancelled: request id, stop, and whether it only waits.
    running: Mutex<Vec<(Value, Stop, bool)>>,
}

impl<W: Write> Session<'_, W> {
    fn answer(&self, message: Value, agent: &Agent, stop: &Stop) -> Option<Value> {
        protocol::handle(message, self.instructions, |tool, args| {
            (self.run)(agent, tool, args, stop)
        })
    }

    fn write(&self, reply: &Value) {
        let mut line = reply.to_string();
        line.push('\n');
        let mut output = lock(&self.output);
        if output
            .write_all(line.as_bytes())
            .and_then(|()| output.flush())
            .is_err()
        {
            // Nobody is reading any more.
            lock(&self.running).iter().for_each(|r| r.1.set());
        }
    }

    fn finish(&self, job: Job) {
        let reply = match job.message {
            Value::Array(many) => {
                let all: Vec<Value> = many
                    .into_iter()
                    .filter_map(|m| self.answer(m, &job.agent, &job.stop))
                    .collect();
                (!all.is_empty()).then_some(Value::Array(all))
            }
            message => self.answer(message, &job.agent, &job.stop),
        };
        // A cancelled call was taken off the list, and gets no answer.
        let mut running = lock(&self.running);
        let Some(at) = running.iter().position(|r| r.1.is(&job.stop)) else {
            return;
        };
        running.swap_remove(at);
        drop(running);
        if let Some(reply) = reply {
            self.write(&reply);
        }
    }
}

fn lines<W: Write + Send>(
    mut input: impl BufRead,
    output: W,
    instructions: &str,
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
    thread::scope(|scope| {
        // Calls are done one after another in the order they came, except for waiting.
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
                    let hit = &r.0 == cancelled;
                    if hit {
                        r.1.set();
                    }
                    !hit
                });
                continue;
            }
            let call = message["method"] == "tools/call";
            if !(call || message.as_array().is_some_and(|many| !many.is_empty())) {
                if let Some(reply) = session.answer(message, &agent, &Stop::default()) {
                    session.write(&reply);
                }
                continue;
            }
            let waits = call && message["params"]["name"] == "board_watch";
            let id = message.get("id").cloned().unwrap_or(json!(null));
            let stop = Stop::default();
            lock(&session.running).push((id, stop.clone(), waits));
            let job = Job {
                message,
                agent: agent.clone(),
                stop,
            };
            if waits {
                scope.spawn(move || session.finish(job));
            } else if queue.send(job).is_err() {
                break Ok(());
            }
        };
        lock(&session.running)
            .iter()
            .filter(|r| r.2)
            .for_each(|r| r.1.set());
        drop(queue);
        read
    })
}
