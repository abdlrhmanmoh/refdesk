//! Drawing files that could do harm, PDFs and SVGs. A second process of this
//! program does it, because a hostile file can keep the drawing busy for ever,
//! take all memory or crash it. That process ends itself when a picture takes too
//! much time or memory.
//!
//! It reads the file from its standard input. What it has to say, such as the
//! pictures, comes on its standard output, each part with its length before it.

use crate::memory;
use anyhow::{Context, Result};
use refdesk_core::MAX_IMAGE;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, Write},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
    thread,
    time::Duration,
};

/// The largest file. Scanned books are large.
pub const FILE_LIMIT: u64 = 1 << 30;
/// The longest that one picture may take.
pub const TIME: Duration = Duration::from_secs(if cfg!(test) { 6 } else { 30 });
/// What drawing may take besides the file itself.
const MEMORY: isize = if cfg!(test) { 1 << 28 } else { 3 << 29 };
/// These files can nest deeper than the usual stack.
const STACK: usize = 64 << 20;
/// Before the parts. In tests the harness prints something of its own first.
const START: &[u8] = b"refdesk drawing\n";

/// The process that draws.
pub struct Drawing {
    process: Child,
    parts: mpsc::Receiver<Vec<u8>>,
}

impl Drawing {
    /// Start this program with `args`, for a function of it that calls [`draw`].
    pub fn start(args: [&str; 2], file: &File) -> Result<Self> {
        let mut input = file.try_clone()?;
        input.rewind()?;
        let mut process = program(args)?
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Refdesk could not start itself to draw this file")?;
        let output = process.stdout.take().context("no output")?;
        let (tx, parts) = mpsc::sync_channel(0);
        thread::spawn(move || {
            let mut output = BufReader::new(output);
            let mut line = Vec::new();
            while !line.ends_with(START) {
                line.clear();
                if output.read_until(b'\n', &mut line).unwrap_or(0) == 0 {
                    return;
                }
            }
            while let Ok(part) = read_part(&mut output)
                && tx.send(part).is_ok()
            {}
        });
        Ok(Self { process, parts })
    }

    /// `None` once it has ended or is not wanted any more.
    pub fn next(&mut self, cancel: &AtomicBool) -> Option<Vec<u8>> {
        while !cancel.load(Ordering::SeqCst) {
            match self.parts.recv_timeout(Duration::from_millis(50)) {
                Ok(part) => return Some(part),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        None
    }
}

impl Drop for Drawing {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn read_part(from: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length);
    if u64::from(length) > MAX_IMAGE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut part = vec![0; length as usize];
    from.read_exact(&mut part)?;
    Ok(part)
}

fn write_part(to: &mut impl Write, part: &[u8]) -> io::Result<()> {
    to.write_all(&(part.len() as u32).to_le_bytes())?;
    to.write_all(part)?;
    to.flush()
}

/// This program again.
#[cfg(not(test))]
fn program(args: [&str; 2]) -> Result<Command> {
    // Also there when an update has put another file in its place.
    let own = match cfg!(target_os = "linux") {
        true => "/proc/self/exe".into(),
        false => std::env::current_exe()?,
    };
    let mut command = Command::new(own);
    command.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(command)
}

/// The program is then the test harness, and one of its tests draws.
#[cfg(test)]
fn program(args: [&str; 2]) -> Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command.args(["drawing::tests::draws_for_the_other_tests", "--exact"]);
    command.args(["--ignored", "--nocapture"]);
    command.env("REFDESK_TEST_DRAWS", args.join(" "));
    Ok(command)
}

/// What the second process does. `work` gets the file and sends the parts.
pub fn draw(work: impl FnOnce(Vec<u8>, SyncSender<Vec<u8>>) + Send + 'static) -> Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(b"\n")?;
    out.write_all(START)?;
    let (tx, parts) = mpsc::sync_channel(0);
    let run = move || {
        let mut data = Vec::new();
        let read = io::stdin().lock().take(FILE_LIMIT).read_to_end(&mut data);
        memory::limit(MEMORY);
        if read.is_ok() {
            work(data, tx);
        }
    };
    thread::Builder::new().stack_size(STACK).spawn(run)?;
    // Not in the hands of whoever started this, who may be gone.
    while let Ok(part) = parts.recv_timeout(TIME) {
        write_part(&mut out, &part)?;
    }
    // Without waiting for the thread, which may never end.
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use crate::{pdf, svg};

    /// Not a test: what [`program`](super::program) starts.
    #[test]
    #[ignore = "started by the other tests"]
    fn draws_for_the_other_tests() {
        let args = std::env::var("REFDESK_TEST_DRAWS").unwrap_or_default();
        match args.split_once(' ') {
            Some((pdf::COMMAND, pages)) => pdf::draw(pages).unwrap(),
            Some((svg::COMMAND, _)) => svg::draw().unwrap(),
            _ => {}
        }
    }
}
