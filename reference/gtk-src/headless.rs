//! One-shot CLI jobs and persistent stdio sessions. Neither uses the GTK
//! application, the desktop socket or the user's last-open project.
use crate::{archive, board::Board, bridge, platform, project, render};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub fn serve(path: PathBuf) -> Result<()> {
    let mut session = project::Session::open(&path, true)?;
    let board = &mut session.board;
    let revision = board.doc.revision;
    // Each tool saves synchronously before replying. Refresh the overview once
    // on clean EOF; even an abrupt disconnect leaves committed edits on disk.
    let result = bridge::serve(Some(board));
    if board.doc.revision != revision {
        board.checkpoint()?;
    }
    result
}

/// JSON files can travel with their reference images. Stdin uses the current
/// directory. The shared board_edit engine still receives absolute paths.
fn script(path: &str) -> Result<Value> {
    let (mut batch, base): (Value, _) = if path == "-" {
        (serde_json::from_reader(io::stdin().lock())?, Path::new("."))
    } else {
        let file = Path::new(path);
        let bytes = fs::read(file).with_context(|| format!("Reading {path}"))?;
        (serde_json::from_slice(&bytes)?, platform::parent(file))
    };
    if batch.is_array() {
        batch = json!({"ops": batch});
    }
    let ops = batch
        .get_mut("ops")
        .and_then(Value::as_array_mut)
        .context("Expected a JSON board_edit object with ops, or an array of operations")?;
    for op in ops {
        if op["op"] == "image"
            && let Some(name) = op["path"].as_str()
        {
            op["path"] = serde_json::to_value(platform::canonical(&base.join(name))?)?;
        }
    }
    Ok(batch)
}

#[derive(Default)]
struct Job {
    imports: Vec<PathBuf>,
    script: Option<Value>,
    output: Option<PathBuf>,
    read: bool,
}
impl Job {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mut job = Self::default();
        while let Some(flag) = args.next() {
            let mut value = || {
                args.next()
                    .filter(|s| s == "-" || !s.starts_with('-'))
                    .with_context(|| format!("Expected a path after {flag}"))
            };
            match flag.as_str() {
                "--import" => job.imports.push(platform::canonical(Path::new(&value()?))?),
                "--run" if job.script.is_none() => job.script = Some(script(&value()?)?),
                "--render" if job.output.is_none() => job.output = Some(value()?.into()),
                "--read" if !job.read => job.read = true,
                _ => anyhow::bail!("Unknown or repeated option: {flag}. See refdesk --help"),
            }
        }
        if let Some(out) = &job.output {
            if out == Path::new("-") {
                ensure!(!job.read, "--read and --render - both write to stdout");
            } else {
                ensure!(
                    out.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("png")),
                    "--render needs a .png filename or -"
                );
                ensure!(
                    !out.try_exists()?,
                    "Output already exists: {}",
                    out.display()
                );
            }
        }
        Ok(job)
    }
    fn apply(&self, board: &mut Board) -> Result<()> {
        board.defer_saves = true;
        if !self.imports.is_empty() {
            let batch =
                project::Batch::start(board.storage.staging(), self.imports.clone(), [0., 0.], 1.)?;
            let (count, skipped) = batch.wait(board)?;
            eprintln!("{count} imported, {skipped} skipped");
            board.focus(None)?;
        }
        if let Some(args) = &self.script {
            bridge::handle(board, "board_edit", args)?;
        }
        board.defer_saves = false;
        Ok(())
    }
}

pub fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let path = PathBuf::from(
        args.next()
            .filter(|s| !s.starts_with('-'))
            .context("refdesk -b BOARD [--import PATH] [--run FILE] [--render PNG] [--read]")?,
    );
    let job = Job::parse(args)?;
    let editing = !job.imports.is_empty() || job.script.is_some();
    let _lock = editing.then(|| project::lock(&path)).transpose()?;
    let mut board = if editing && !path.try_exists()? {
        // Build a new project privately. Failed imports or scripts must not
        // leave an empty or partially populated project at the destination.
        let stage = tempfile::tempdir()?;
        let mut fresh = Board::open(stage.path().to_owned())?;
        job.apply(&mut fresh)?;
        archive::create(&path, &fresh)?;
        project::open(&path)?
    } else {
        let mut existing = project::open(&path)?;
        if editing {
            job.apply(&mut existing)?;
            existing.checkpoint()?;
        }
        existing
    };
    if let Some(out) = &job.output {
        let png = render::export(&mut board)?;
        if out == Path::new("-") {
            io::stdout().lock().write_all(&png)?;
        } else {
            let mut tmp = platform::temp_beside(out)?;
            tmp.write_all(&png)?;
            tmp.persist_noclobber(out)?;
        }
    }
    if job.read || (!editing && job.output.is_none()) {
        let state = bridge::handle(&mut board, "board_read", &json!({}))?;
        println!("{state}");
    }
    Ok(())
}
