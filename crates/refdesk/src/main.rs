mod host;
mod ui;

use anyhow::{Context, Result, bail, ensure};
use refdesk_core::Assets;
use refdesk_engine::{archive, board::Board, data_dir};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => run_window(None),
        Some(path)
            if Path::new(path).extension().is_some_and(|e| {
                e.eq_ignore_ascii_case("refdesk") || e.eq_ignore_ascii_case("pur")
            }) || Path::new(path).ends_with("board.json") =>
        {
            run_window(Some(PathBuf::from(path)))
        }
        Some("-b" | "--background" | "--headless") => headless(args),
        Some("mcp") => match (args.next().as_deref(), args.next(), args.next()) {
            (None, None, None) => {
                let socket = live_socket();
                let stdin = io::BufReader::new(io::stdin());
                let mut stdout = io::stdout();
                refdesk_mcp::forward(&socket, None, stdin, &mut stdout).map_err(anyhow::Error::from)
            }
            (Some("--headless"), Some(path), None) => {
                let board = open_board(Path::new(&path))?;
                let host = host::BoardHost {
                    board: Arc::new(Mutex::new(board)),
                    say: Arc::new(Mutex::new(String::new())),
                };
                let stdin = io::BufReader::new(io::stdin());
                let mut stdout = io::stdout();
                refdesk_mcp::serve(&host, stdin, &mut stdout).map_err(anyhow::Error::from)
            }
            _ => bail!("usage: refdesk mcp [--headless BOARD]"),
        },
        Some(op @ ("pack" | "unpack")) => {
            let (Some(src), Some(dst)) = (args.next(), args.next()) else {
                bail!("refdesk {op} SOURCE DESTINATION")
            };
            if op == "pack" {
                let board = open_board(Path::new(&src))?;
                archive::create(Path::new(&dst), &board)
            } else {
                unpack(Path::new(&src), Path::new(&dst))
            }
        }
        Some("build") => {
            let (Some(out), Some(folder)) = (args.next(), args.next()) else {
                bail!("usage: refdesk build NAME.refdesk IMAGE_FOLDER")
            };
            build(Path::new(&out), Path::new(&folder))
        }
        Some("-h" | "--help") => {
            println!(
                "refdesk                         Open the shared window
refdesk NAME.refdesk            Open a portable file, a board folder or board.json
refdesk NAME.pur                Convert a PureRef board to NAME.refdesk (folder) and open it

refdesk -b BOARD [OPTIONS]      Run without a window
  --import PATH                 Add an image or folder (repeatable)
  --run FILE                    Apply one JSON board_edit batch (- for stdin)
  --render PNG                  Export a new full-board PNG (- for stdout)
  --read                        Print the board as JSON (default with no options)

refdesk mcp                     Connect stdio MCP to the desktop
refdesk mcp --headless BOARD    Open or create a project for standalone stdio MCP

refdesk pack DIR NAME.refdesk   Package a directory or compact a file
refdesk unpack FILE DIR         Restore an editable directory
refdesk build NAME.refdesk DIR  Create a project from an image tree

Desktop commands (require an open window):
refdesk board_read [JSON]       Inspect the live board
refdesk board_view [JSON]       Write PNG to stdout
refdesk board_edit JSON         Apply an undoable batch
refdesk board_focus [JSON]      Frame selection or fit all
refdesk board_history JSON      Undo or redo"
            );
            Ok(())
        }
        Some(name) if name.starts_with("board_") => {
            let params: Value = match args.next() {
                Some(s) if s == "-" => serde_json::from_reader(io::stdin())?,
                Some(s) => serde_json::from_str(&s)?,
                None => json!({}),
            };
            let reply = refdesk_mcp::call(&live_socket(), name, params)
                .with_context(|| "Open Refdesk first: run refdesk on your desktop")?;
            // Like the GTK CLI: a view answers with raw PNG bytes on stdout.
            if let Some(pic) = reply.pictures.first() {
                io::stdout().lock().write_all(&pic.bytes)?;
            } else {
                for text in &reply.text {
                    println!("{text}");
                }
            }
            Ok(())
        }
        Some(path) if Path::new(path).is_dir() => run_window(Some(PathBuf::from(path))),
        _ => bail!("See refdesk --help"),
    }
}

fn live_socket() -> PathBuf {
    data_dir().join("ipc").join("live.sock")
}

/// Open a project folder, a `.refdesk` file, or a PureRef `.pur` board
/// (converted into a new folder project beside it).
pub fn open_board(path: &Path) -> Result<Board> {
    let is_pur = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pur"));
    if path.is_file() && (is_pur || refdesk_pur::is_pur(&fs::read(path)?)) {
        return convert_pur(path);
    }
    Board::open(path.to_path_buf())
}

fn convert_pur(path: &Path) -> Result<Board> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let pur = refdesk_pur::read(&bytes)?;
    let dest = path.with_extension("refdesk");
    ensure!(!dest.try_exists()?, "{} already exists", dest.display());
    let mut board = Board::open(dest.clone())?;
    let mut items = Vec::new();
    let mut assets_by_key: HashMap<i64, String> = HashMap::new();
    for entry in &pur.entries {
        match entry {
            refdesk_pur::Entry::Image(image) => {
                if !assets_by_key.contains_key(&image.key) {
                    let imported = refdesk_engine::assets::import_bytes(
                        &board.storage,
                        &image.name,
                        &image.data,
                        None,
                    )
                    .with_context(|| format!("importing pur picture {}", image.name))?;
                    let key = imported
                        .first()
                        .and_then(|it| it.asset())
                        .map(|(_, k)| k.to_string())
                        .context("imported picture has no asset")?;
                    assets_by_key.insert(image.key, key);
                }
                let key = &assets_by_key[&image.key];
                let pixels = image_dimensions(&image.data).unwrap_or([1, 1]);
                items.push(refdesk_pur::to_item(image, key, pixels));
            }
            refdesk_pur::Entry::Note(note) => {
                items.push(refdesk_pur::note_item(note, |text, size| {
                    let layout = refdesk_text::layout(text, 400.);
                    let scale = size / 18.;
                    [f64::from(layout.w) * scale, f64::from(layout.h) * scale]
                }));
            }
        }
    }
    if !items.is_empty() {
        for item in &mut items {
            item.id = board.alloc();
        }
        *board.doc.items_mut() = items;
        board.save()?;
    }
    eprintln!(
        "converted {} entries ({} linked pictures left out)",
        pur.entries.len(),
        pur.skipped.linked
    );
    Ok(board)
}

fn image_dimensions(bytes: &[u8]) -> Option<[u32; 2]> {
    let reader = image::ImageReader::new(io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.into_dimensions().ok().map(|(w, h)| [w, h])
}

fn run_window(path: Option<PathBuf>) -> Result<()> {
    let path = match path {
        Some(p) => p,
        None => data_dir().join("shared"),
    };
    let board = open_board(&path)?;
    let title = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Refdesk".into());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("Refdesk — {title}"))
            .with_inner_size([1280., 800.]),
        ..Default::default()
    };
    eframe::run_native(
        "Refdesk",
        options,
        Box::new(move |_cc| Ok(Box::new(ui::BoardApp::new(board)))),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

fn unpack(src: &Path, dst: &Path) -> Result<()> {
    ensure!(!dst.try_exists()?, "{} already exists", dst.display());
    let board = Board::open(src.to_path_buf())?;
    fs::create_dir_all(dst.join("images"))?;
    for (kind, key) in archive::files_of(board.doc.items.iter()) {
        let bytes = board.storage.bytes(kind, &key)?;
        let out = dst.join(kind.folder()).join(&key);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&out, bytes)?;
    }
    fs::write(
        dst.join("board.json"),
        serde_json::to_vec_pretty(&board.doc)?,
    )?;
    Ok(())
}

fn build(out: &Path, folder: &Path) -> Result<()> {
    let stage = tempfile::tempdir()?;
    let mut board = Board::open(stage.path().to_path_buf())?;
    let mut files: Vec<PathBuf> = fs::read_dir(folder)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    for file in files {
        let items = refdesk_engine::assets::import(&board.storage, &file, None)?;
        board.add_new(items, None)?;
    }
    archive::create(out, &board)
}

struct Job {
    imports: Vec<PathBuf>,
    script: Option<Value>,
    output: Option<PathBuf>,
    read: bool,
}

fn script_value(path: &str) -> Result<Value> {
    let (mut batch, base): (Value, PathBuf) = if path == "-" {
        (serde_json::from_reader(io::stdin())?, PathBuf::from("."))
    } else {
        let file = Path::new(path);
        let bytes = fs::read(file).with_context(|| format!("Reading {path}"))?;
        (
            serde_json::from_slice(&bytes)?,
            file.parent().map(Path::to_path_buf).unwrap_or_default(),
        )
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
            op["path"] = serde_json::to_value(
                base.join(name)
                    .canonicalize()
                    .with_context(|| format!("reading {name}"))?,
            )?;
        }
    }
    Ok(batch)
}

fn headless(mut args: impl Iterator<Item = String>) -> Result<()> {
    let path = PathBuf::from(
        args.next()
            .filter(|s| !s.starts_with('-'))
            .context("refdesk -b BOARD [--import PATH] [--run FILE] [--render PNG] [--read]")?,
    );
    let mut job = Job {
        imports: vec![],
        script: None,
        output: None,
        read: false,
    };
    while let Some(flag) = args.next() {
        let value = |args: &mut dyn Iterator<Item = String>| {
            args.next()
                .filter(|s| s == "-" || !s.starts_with('-'))
                .with_context(|| format!("Expected a path after {flag}"))
        };
        match flag.as_str() {
            "--import" => job.imports.push(value(&mut args)?.into()),
            "--run" if job.script.is_none() => job.script = Some(script_value(&value(&mut args)?)?),
            "--render" if job.output.is_none() => job.output = Some(value(&mut args)?.into()),
            "--read" if !job.read => job.read = true,
            _ => bail!("Unknown or repeated option: {flag}. See refdesk --help"),
        }
    }
    let editing = !job.imports.is_empty() || job.script.is_some();
    let mut board = open_board(&path)?;
    let say = Arc::new(Mutex::new(String::new()));

    for import in &job.imports {
        let items = refdesk_engine::assets::import(&board.storage, import, None)
            .with_context(|| format!("importing {}", import.display()))?;
        board.add_new(items, None)?;
    }
    if let Some(script) = &job.script {
        let reply = host::handle(&mut board, &say, "", "board_edit", script)?;
        for text in &reply.text {
            println!("{text}");
        }
    }
    if editing {
        board.save()?;
    }
    if let Some(out) = &job.output {
        let png = refdesk_render::export(
            &board.doc,
            &board.storage,
            &refdesk_render::ExportOptions {
                only: None,
                jpeg: false,
                transparent: false,
            },
        )?;
        if out == Path::new("-") {
            io::stdout().lock().write_all(&png)?;
        } else {
            ensure!(
                out.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("png")),
                "--render needs a .png filename or -"
            );
            fs::write(out, png)?;
        }
    }
    if job.read || (!editing && job.output.is_none()) {
        let reply = host::handle(&mut board, &say, "", "board_read", &json!({}))?;
        for text in &reply.text {
            println!("{text}");
        }
    }
    Ok(())
}
