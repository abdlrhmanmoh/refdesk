//! The server inside the window: a private Unix socket for `refdesk mcp` and the command line, and an HTTP address
//! on 127.0.0.1. One thread per connection; there are only ever a few.

use crate::{Agent, Host, MOST, Stop, client, http, lock, protocol, tools};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    ops::RangeInclusive,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

/// The ports AI apps are told about, tried in order.
pub const PORTS: RangeInclusive<u16> = 4747..=4756;
/// Calls handled at once by each way in, so that a flood over HTTP leaves the socket usable, and as many more that are
/// told that there is no room.
const CONNECTIONS: usize = 64;
/// Apps that say that they are there. Those that nobody ended take no room from calls.
#[cfg(not(target_arch = "wasm32"))]
const THERE: usize = 128;
/// What a call is told that found no room.
pub const BUSY: &str =
    "Refdesk is doing too many things at once, so nothing was changed. Try again in a moment.";
/// How long a client may take to send its request or to accept the answer.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// Runs tool calls for every way in.
#[derive(Default)]
pub struct Calls {
    /// One lock per agent, held while it changes or reads the board.
    turns: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    running: Mutex<Vec<Stop>>,
    closed: AtomicBool,
}

impl Calls {
    /// Returns a CallToolResult.
    pub fn run(
        &self,
        host: &dyn Host,
        agent: &Agent,
        tool: &str,
        args: Value,
        stop: &Stop,
    ) -> Value {
        lock(&self.running).push(stop.clone());
        let asked = if self.closed.load(Ordering::SeqCst) {
            Err("Stopped".into())
        } else {
            guarded(|| host.ask(agent, tool, &args, stop))
        };
        // Watching runs beside the rest, or an agent could not change anything while it waits for the person.
        let turn = (tool != "board_watch").then(|| {
            lock(&self.turns)
                .entry(agent.id.clone())
                .or_default()
                .clone()
        });
        let done = asked.and_then(|()| {
            let _turn = turn.as_deref().map(lock);
            if stop.is_set() || self.closed.load(Ordering::SeqCst) {
                Err("Stopped".into())
            } else {
                guarded(|| host.call(agent, tool, args, stop))
            }
        });
        drop(turn);
        lock(&self.turns).retain(|_, turn| Arc::strong_count(turn) > 1);
        lock(&self.running).retain(|s| !s.is(stop));
        protocol::result(done)
    }
}

/// A bug in the board costs one call.
fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| {
        Err("Refdesk ran into a problem doing this. Check the board before trying again.".into())
    })
}

pub struct Shared {
    pub host: Arc<dyn Host>,
    pub calls: Calls,
    pub http: http::Sessions,
    /// The connections of apps that say that they are there.
    #[cfg(not(target_arch = "wasm32"))]
    here: Mutex<Vec<(usize, UnixStream)>>,
    #[cfg(not(target_arch = "wasm32"))]
    numbers: AtomicUsize,
}

/// The window's end. Dropping it closes both ways in and stops the calls in progress.
pub struct Server {
    shared: Arc<Shared>,
    socket: Option<(PathBuf, thread::JoinHandle<()>)>,
    http: Option<(u16, thread::JoinHandle<()>)>,
}

impl Server {
    pub fn new(host: Arc<dyn Host>) -> Self {
        let shared = Arc::new(Shared {
            host,
            calls: Calls::default(),
            http: http::Sessions::default(),
            #[cfg(not(target_arch = "wasm32"))]
            here: Mutex::default(),
            #[cfg(not(target_arch = "wasm32"))]
            numbers: AtomicUsize::new(0),
        });
        Self {
            shared,
            socket: None,
            http: None,
        }
    }

    /// Listens for [`forward`](crate::forward) and [`call`](crate::call). The folder of `path` is made and
    /// closed to other people, so give the socket a folder of its own. Fails if another window is listening there.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn listen_socket(&mut self, path: &Path) -> Result<()> {
        ensure!(self.socket.is_none(), "Already listening on a socket");
        let dir = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .context("The socket needs a folder of its own")?;
        private_dir(dir).with_context(|| format!("Closing {} to others", dir.display()))?;
        ensure!(
            UnixStream::connect(path).is_err(),
            "Another Refdesk is already listening on {}",
            path.display()
        );
        let _ = std::fs::remove_file(path);
        let listener =
            UnixListener::bind(path).with_context(|| format!("Listening on {}", path.display()))?;
        let shared = self.shared.clone();
        let file = path.to_owned();
        let thread = thread::spawn(move || {
            accept(
                &shared,
                || listener.accept().map(|(stream, _)| stream),
                serve_socket,
                refuse,
            );
            // While the listener still lives, so that this can never be the file of a window that came after.
            let _ = std::fs::remove_file(file);
        });
        self.socket = Some((path.to_owned(), thread));
        Ok(())
    }

    /// Listens on 127.0.0.1 at the first free port of `ports` (usually [`PORTS`]) and returns it. The address for
    /// AI apps is `http://127.0.0.1:PORT/mcp/KEY`, with `key` from [`new_key`](crate::new_key).
    pub fn listen_http(&mut self, key: &str, ports: RangeInclusive<u16>) -> Result<u16> {
        ensure!(self.http.is_none(), "Already listening on a port");
        ensure!(
            (20..=64).contains(&key.len())
                && key
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
            "Bad key"
        );
        let mut ports = ports.map(|p| TcpListener::bind((Ipv4Addr::LOCALHOST, p)));
        let Some(listener) = ports.find_map(io::Result::ok) else {
            bail!(
                "Another program is using the addresses Refdesk needs. Close it, then open Refdesk again."
            )
        };
        let port = listener.local_addr()?.port();
        let (shared, path) = (self.shared.clone(), format!("/mcp/{key}"));
        let thread = thread::spawn(move || {
            accept(
                &shared,
                || listener.accept().map(|(stream, _)| stream),
                move |shared, stream: TcpStream, _| http::serve(shared, stream, port, &path),
                http::busy,
            )
        });
        self.http = Some((port, thread));
        Ok(port)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // In this order, so that a call starting now sees one or the other.
        self.shared.calls.closed.store(true, Ordering::SeqCst);
        lock(&self.shared.calls.running).iter().for_each(Stop::set);
        #[cfg(not(target_arch = "wasm32"))]
        for (_, stream) in lock(&self.shared.here).drain(..) {
            stream.close(Shutdown::Both);
        }
        // A connection of our own wakes each accept loop, so that its port or socket is free when this returns.
        // It may fail because the loop took an earlier connection and has already ended, so wait either way.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((path, thread)) = self.socket.take() {
            let _ = UnixStream::connect(&path);
            finish(&thread);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = self.socket.take();
        if let Some((port, thread)) = self.http.take() {
            let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, port));
            finish(&thread);
        }
    }
}

/// Not a join: should the wake-up ever go astray, the window must still be able to quit.
fn finish(thread: &thread::JoinHandle<()>) {
    for _ in 0..1000 {
        if thread.is_finished() {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    // On Windows the caller's folder is in the user's own application data, which others cannot open.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// The room that a connection takes, until this is dropped.
struct Room(Arc<AtomicUsize>);
impl Room {
    fn take(taken: &Arc<AtomicUsize>, most: usize) -> Option<Self> {
        let room = Self(taken.clone());
        (taken.fetch_add(1, Ordering::AcqRel) < most).then_some(room)
    }
}
impl Drop for Room {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// `refuse` has at most a second to say that there is no room.
fn accept<S: Sock>(
    shared: &Arc<Shared>,
    mut next: impl FnMut() -> io::Result<S>,
    serve: impl Fn(&Shared, S, Room) -> io::Result<()> + Send + Sync + 'static,
    refuse: fn(S) -> io::Result<()>,
) {
    let serve = Arc::new(serve);
    let (open, refused) = (Arc::default(), Arc::default());
    loop {
        let stream = next();
        if shared.calls.closed.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else {
            // Such as too many open files: wait instead of spinning.
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        // A thread that cannot start drops the connection and gives back its room.
        if let Some(room) = Room::take(&open, CONNECTIONS) {
            let (mine, serve) = (shared.clone(), serve.clone());
            let _ = thread::Builder::new().spawn(move || serve(&mine, stream, room));
        } else if let Some(room) = Room::take(&refused, CONNECTIONS) {
            let _ = thread::Builder::new().spawn(move || {
                let _room = room;
                refuse(stream)
            });
        }
    }
}

/// What the two kinds of stream have in common.
pub trait Sock: Read + Write + Send + Sized + 'static {
    fn another(&self) -> io::Result<Self>;
    fn read_within(&self, time: Duration) -> io::Result<()>;
    fn write_within(&self, time: Duration) -> io::Result<()>;
    fn close(&self, how: Shutdown);
}
macro_rules! sock {
    ($stream:ty) => {
        impl Sock for $stream {
            fn another(&self) -> io::Result<Self> {
                self.try_clone()
            }
            fn read_within(&self, time: Duration) -> io::Result<()> {
                self.set_read_timeout(Some(time))
            }
            fn write_within(&self, time: Duration) -> io::Result<()> {
                self.set_write_timeout(Some(time))
            }
            fn close(&self, how: Shutdown) {
                let _ = self.shutdown(how);
            }
        }
    };
}
sock!(TcpStream);
#[cfg(not(target_arch = "wasm32"))]
sock!(UnixStream);

/// Reads that must all be over by one moment: a timeout per read would let a client send a byte now and then.
pub struct Until<'a, S>(pub &'a mut S, pub Instant);
impl<S: Sock> Read for Until<'_, S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.1.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.0.read_within(left)?;
        self.0.read(buf)
    }
}

pub fn send(stream: &mut impl Sock, mut bytes: &[u8]) -> io::Result<()> {
    let until = Instant::now() + PATIENCE;
    while !bytes.is_empty() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        stream.write_within(left)?;
        match stream.write(bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Sets `stop` if the client closes its end while a call runs. Nothing more is expected from it; `more` is called if
/// something comes.
pub struct Watcher<S: Sock> {
    stream: S,
    done: Arc<AtomicBool>,
}
impl<S: Sock> Watcher<S> {
    pub fn new(stream: &S, stop: &Stop, more: fn(&Stop)) -> io::Result<Self> {
        let (stream, mut reader) = (stream.another()?, stream.another()?);
        let done = Arc::new(AtomicBool::new(false));
        let (stop, finished) = (stop.clone(), done.clone());
        reader.read_within(Duration::from_millis(500))?;
        thread::Builder::new().spawn(move || {
            let mut extra = [0; 256];
            while !finished.load(Ordering::Acquire) {
                match reader.read(&mut extra) {
                    Ok(n) if n > 0 => more(&stop),
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock
                                | io::ErrorKind::TimedOut
                                | io::ErrorKind::Interrupted
                        ) => {}
                    _ => {
                        if !finished.load(Ordering::Acquire) {
                            stop.set();
                        }
                        break;
                    }
                }
            }
        })?;
        Ok(Self { stream, done })
    }
}
impl<S: Sock> Drop for Watcher<S> {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        // Wakes the reader. The answer has been written by now.
        self.stream.close(Shutdown::Both);
    }
}

/// The app of `agent` is there until the connection ends.
#[cfg(not(target_arch = "wasm32"))]
fn stay(shared: &Shared, mut stream: UnixStream, agent: &Agent) -> io::Result<()> {
    stream.set_read_timeout(None)?;
    let number = shared.numbers.fetch_add(1, Ordering::Relaxed);
    let mine = stream.try_clone()?;
    {
        let mut here = lock(&shared.here);
        if here.len() >= THERE {
            // It says so again with its next call.
            return Ok(());
        }
        here.push((number, mine));
    }
    if !shared.calls.closed.load(Ordering::SeqCst) {
        shared.host.here(agent, true);
        // Nothing comes but the end.
        let _ = io::copy(&mut stream, &mut io::sink());
        shared.host.here(agent, false);
    }
    lock(&shared.here).retain(|(n, _)| *n != number);
    Ok(())
}

/// Says that a call was not read. What still comes of it is thrown away for a moment, or the client would only see its
/// connection break and think that the call may have been done.
#[cfg(not(target_arch = "wasm32"))]
fn refuse(mut stream: UnixStream) -> io::Result<()> {
    let mut out = serde_json::to_vec(&protocol::failed(BUSY))?;
    out.push(b'\n');
    send(&mut stream, &out)?;
    stream.close(Shutdown::Write);
    let until = Instant::now() + Duration::from_secs(1);
    io::copy(
        &mut Until(&mut stream, until).take(MOST as u64),
        &mut io::sink(),
    )
    .map(drop)
}

/// One line with the call, one line with the CallToolResult, then the connection closes. Anything after the call says
/// that the AI app has gone and only the answer is still wanted.
#[cfg(not(target_arch = "wasm32"))]
fn serve_socket(shared: &Shared, mut stream: UnixStream, room: Room) -> io::Result<()> {
    let line = client::read_line(&mut Until(&mut stream, Instant::now() + PATIENCE), MOST)?;
    let mut ask: Value = serde_json::from_slice(&line)?;
    let args = match ask["args"].take() {
        args @ Value::Object(_) => args,
        _ => json!({}),
    };
    let field = |v: &Value, most: usize| -> String {
        v.as_str().unwrap_or_default().chars().take(most).collect()
    };
    let agent = Agent {
        id: field(&ask["agent"]["id"], 64),
        name: protocol::tidy(&field(&ask["agent"]["name"], 60)),
        folder: Some(field(&ask["agent"]["folder"], 60)).filter(|folder| !folder.is_empty()),
    };
    let tool = field(&ask["tool"], 64);
    if tool == client::HERE {
        drop(room);
        return stay(shared, stream, &agent);
    }
    let stop = Stop::default();
    if ask["told"] == true {
        stop.tell();
    }
    let _watcher = Watcher::new(&stream, &stop, Stop::leave)?;
    let result = if tools::known(&tool) {
        shared.calls.run(&*shared.host, &agent, &tool, args, &stop)
    } else {
        protocol::failed(format!("Unknown tool: {tool}"))
    };
    let mut out = serde_json::to_vec(&result)?;
    out.push(b'\n');
    // Looked at before sending: a client that has its answer closes its end too.
    let gone = stop.is_set();
    let sent = send(&mut stream, &out);
    if gone || sent.is_err() {
        shared.host.lost(&agent, &stop);
    }
    sent
}
