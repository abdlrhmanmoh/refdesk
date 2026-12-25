mod company;
mod convert;
mod dialog;
mod drawing;
mod failed;
mod folder;
mod gate;
mod host;
mod left_out;
mod memory;
mod others;
mod pdf;
mod settings;
mod svg;
mod system;
mod theme;
mod ui;

use anyhow::{Context, Result, bail, ensure};
use convert::LeftOut;
use refdesk_core::{Assets, Item};
use refdesk_engine::{archive, archive::Storage, assets, board::Board, data_dir, lock, platform};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Such as "0.4.1 (2c80cb9)", so that any two builds can be told apart.
const VERSION: &str = env!("REFDESK_VERSION");

#[global_allocator]
static MEMORY: memory::Limited = memory::Limited;

fn main() -> Result<()> {
    assets::draw_svgs_with(svg::to_png);
    // Names of files need not be Unicode, and no command is lost in translation.
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    match first.as_ref().map(|a| a.to_string_lossy()).as_deref() {
        None => run_window(None),
        Some(path)
            if Path::new(path).extension().is_some_and(|e| {
                e.eq_ignore_ascii_case("refdesk") || e.eq_ignore_ascii_case("pur")
            }) || Path::new(path).ends_with("board.json") =>
        {
            run_window(first.map(PathBuf::from))
        }
        Some("-b" | "--background" | "--headless") => headless(args),
        Some("mcp") => match args.next().as_ref().map(|a| a.to_string_lossy()).as_deref() {
            None => {
                let socket = live_socket();
                let stdin = io::BufReader::new(io::stdin());
                let mut stdout = io::stdout();
                let off = || {
                    let on = settings::ai(&data_dir()) == Some(true);
                    (!on).then(|| settings::AI_OFF.to_owned())
                };
                refdesk_mcp::forward(&socket, &off, folder::name(), stdin, &mut stdout)
                    .map_err(anyhow::Error::from)
            }
            Some("--headless") => headless_mcp(args),
            _ => bail!(MCP_USAGE),
        },
        Some(op @ ("pack" | "unpack")) => {
            let (Some(src), Some(dst)) = (args.next(), args.next()) else {
                bail!("refdesk {op} SOURCE DESTINATION")
            };
            if op == "pack" {
                let board = open_board_read_only(Path::new(&src))?;
                left_out::report(&board);
                say_unreadable(archive::create(Path::new(&dst), &board)?);
                Ok(())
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
        // Only for Refdesk itself.
        Some("-V" | "--version") => {
            println!("Refdesk {VERSION}");
            Ok(())
        }
        Some(svg::COMMAND) => svg::draw(),
        Some(pdf::COMMAND) => pdf::draw(&text(args.next().unwrap_or_default())?),
        Some("-h" | "--help") => {
            println!(
                "refdesk                         Open the last board, or Workspace.refdesk
refdesk NAME.refdesk            Open a portable file, a board folder or board.json
refdesk NAME.pur                Convert a PureRef board to NAME.refdesk and open it

refdesk -b BOARD [OPTIONS]      Run without a window
  --import FILE                 Add an image or other file (repeatable)
  --run FILE                    Apply one JSON board_edit batch (- for stdin)
  --render PNG                  Export a new full-board PNG (- for stdout)
  --read                        Print the board as JSON (default with no options)

refdesk mcp                     Connect stdio MCP to the desktop
refdesk mcp --headless BOARD    Open or create a project for standalone stdio MCP
  --allow FOLDER                Let it read files there too, not only in the board's folder (repeatable)

refdesk pack DIR NAME.refdesk   Package a directory or compact a file
refdesk unpack FILE DIR         Restore an editable directory
refdesk build NAME.refdesk DIR  Create a project from the files in a folder, without its subfolders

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
            let params: Value = match args.next().map(text).transpose()? {
                Some(s) if s == "-" => serde_json::from_reader(io::stdin())?,
                Some(s) => serde_json::from_str(&s)?,
                None => json!({}),
            };
            let reply = refdesk_mcp::call(&live_socket(), name, params).map_err(|e| {
                // They come in by the same door as the AIs.
                match settings::ai(&data_dir()) {
                    Some(true) => e,
                    _ => e.context(
                        "Commands for the open window need AI assistants switched on, under \
                         Settings in the menu with the board's name",
                    ),
                }
            })?;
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
        Some(_) if first.as_ref().is_some_and(|p| Path::new(p).is_dir()) => {
            run_window(first.map(PathBuf::from))
        }
        _ => bail!("See refdesk --help"),
    }
}

fn text(argument: OsString) -> Result<String> {
    let text = argument.into_string();
    text.map_err(|a| anyhow::anyhow!("{} is not Unicode", a.display()))
}

const MCP_USAGE: &str = "usage: refdesk mcp [--headless BOARD [--allow FOLDER]...]";

fn headless_mcp(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let path = args.next().context(MCP_USAGE)?;
    let mut allow = Vec::new();
    while let Some(flag) = args.next() {
        ensure!(flag == "--allow", MCP_USAGE);
        let folder = args.next().context(MCP_USAGE)?;
        let real = fs::canonicalize(&folder)
            .with_context(|| format!("Cannot open the folder {}", folder.display()))?;
        ensure!(real.is_dir(), "{} is not a folder", folder.display());
        allow.push(real);
    }
    let board = open_or_create(Path::new(&path))?;
    left_out::report(&board);
    let revision = board.doc.revision;
    let board = Arc::new(Mutex::new(board));
    let host = host::BoardHost {
        board: board.clone(),
        company: Arc::default(),
        allow,
    };
    let stdin = io::BufReader::new(io::stdin());
    let mut stdout = io::stdout();
    // To start this at all is a choice, so only a no counts here.
    let host = host::Switched {
        host,
        off: || settings::ai(&data_dir()) == Some(false),
    };
    let served = refdesk_mcp::serve(&host, stdin, &mut stdout);
    // Every edit already saved itself; this refreshes the stored preview.
    let board = board.lock().unwrap_or_else(|e| e.into_inner());
    if board.doc.revision != revision {
        board.checkpoint()?;
    }
    left_out::report_copy(&board);
    served.map_err(anyhow::Error::from)
}

/// Open a project to edit it, creating it first when nothing is there: an empty
/// packed file for a `.refdesk` name, otherwise a folder.
fn open_or_create(path: &Path) -> Result<Board> {
    if path.try_exists()? || is_pur_name(path) {
        return open_board(path);
    }
    if !is_packed_name(path) {
        return Board::open(path.to_path_buf());
    }
    // The lock comes first, so that only one of two creators gets the board.
    let lock = lock::project(path)?;
    if !path.try_exists()? {
        let stage = tempfile::tempdir()?;
        let fresh = Board::open(stage.path().to_path_buf())?;
        // Never overwrites, also not what `pack` may just have put there.
        if let Err(e) = archive::create(path, &fresh)
            && !path.is_file()
        {
            return Err(e).with_context(|| format!("creating {}", path.display()));
        }
    }
    Board::open_locked(lock)
}

fn is_packed_name(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("refdesk"))
}

fn is_pur_name(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pur"))
}

fn live_socket() -> PathBuf {
    data_dir().join("ipc").join("live.sock")
}

/// Open an existing project folder, `.refdesk` file, or PureRef `.pur` board
/// (converted into a new `.refdesk` file beside it) to edit it. Fails when
/// another process has it.
pub fn open_board(path: &Path) -> Result<Board> {
    Ok(open_board_reporting(path)?.0)
}

/// `open_board`, also telling what a PureRef conversion left out.
pub fn open_board_reporting(path: &Path) -> Result<(Board, LeftOut)> {
    ensure!(path.try_exists()?, "No board at {}", path.display());
    if holds_pur(path)? {
        return convert::convert(path);
    }
    Ok((Board::open(path.to_path_buf())?, LeftOut::default()))
}

/// The same for jobs that only look, which also work beside an editor.
fn open_board_read_only(path: &Path) -> Result<Board> {
    if holds_pur(path)? {
        return Ok(convert::convert(path)?.0);
    }
    Board::open_read_only(path)
}

/// Looks no further than the header, as boards can be very large.
fn holds_pur(path: &Path) -> Result<bool> {
    /// The most `refdesk_pur::is_pur` looks at: a length and 20 bytes of version.
    const HEADER: u64 = 24;
    if !path.is_file() {
        return Ok(false);
    }
    if is_pur_name(path) {
        return Ok(true);
    }
    let mut header = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(HEADER).read_to_end(&mut header))
        .with_context(|| format!("reading {}", path.display()))?;
    Ok(refdesk_pur::is_pur(&header))
}

/// Close the console window that Windows opened only for us, because we were
/// started from an icon. One that belongs to a terminal stays. Windows 11 24H2
/// does not open one at all; see `refdesk.exe.manifest`.
#[cfg(windows)]
fn leave_own_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut others = [0; 2];
    // SAFETY: the list has the length that is given.
    unsafe {
        if GetConsoleProcessList(others.as_mut_ptr(), 2) == 1 {
            FreeConsole();
        }
    }
}

/// The window. What keeps the board out of it is also said on stderr, in
/// `error.log` and on screen, for someone who started it from an icon and sees
/// no terminal.
fn run_window(path: Option<PathBuf>) -> Result<()> {
    #[cfg(windows)]
    leave_own_console();
    let env = |name: &str| std::env::var_os(name);
    if already_open(path.as_deref()) {
        return Ok(());
    }
    match board_window(path) {
        Ok((make, title)) => {
            if let Err(e) = native_window(title, make) {
                let message = dialog::window_message(&e);
                // Printed first: the dialog stays until it is dismissed.
                dialog::report(&data_dir(), &message, &anyhow::anyhow!("{e}"));
                dialog::show(&message);
                std::process::exit(1);
            }
        }
        Err((message, error)) => {
            dialog::report(&data_dir(), &message, &error);
            if !(dialog::wanted(env) && explain(&message)) {
                std::process::exit(1);
            }
        }
    }
    Ok(())
}

/// Whether a window has this board, or the last one, and comes forward with it.
fn already_open(path: Option<&Path>) -> bool {
    let home = data_dir();
    let board = match path {
        Some(path) => platform::canonical(path).ok(),
        None => ui::last_board(&home),
    };
    // A folder is known by itself, not by the file in it.
    let root = board.map(|b| match b.ends_with("board.json") {
        true => b.parent().map(Path::to_owned).unwrap_or(b),
        false => b,
    });
    let token = std::env::var("XDG_ACTIVATION_TOKEN").ok();
    // Only the program that was just started may let another one come forward.
    #[cfg(windows)]
    // SAFETY: a plain call. It fails when there is nothing to give away.
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        AllowSetForegroundWindow(ASFW_ANY);
    }
    root.is_some_and(|root| others::tell_all(&home.join("ipc"), &others::Wish::Board(root, token)))
}

/// Our own window for why the board cannot be opened. True when another board
/// was opened from it.
fn explain(message: &str) -> bool {
    let opened = std::rc::Rc::new(std::cell::Cell::new(false));
    let done = opened.clone();
    let pick = || {
        rfd::FileDialog::new()
            .add_filter("Boards", &["refdesk", "pur"])
            .pick_file()
    };
    let open = move |path: &Path| match board_window(Some(path.to_owned())) {
        Ok((make, title)) => {
            done.set(true);
            Ok((make(), title))
        }
        Err((message, error)) => {
            dialog::report(&data_dir(), &message, &error);
            Err(message)
        }
    };
    let app = failed::Failed::new(message.to_owned(), settings::look(&data_dir()), pick, open);
    if let Err(e) = native_window("Refdesk".into(), Box::new(|| Box::new(app))) {
        // No window of ours either: the system's dialog is what is left.
        eprintln!("Error: {e}");
        dialog::show(message);
    }
    opened.get()
}

/// Makes a window's content. Called once the window is there, as the board
/// window takes over the live socket.
type MakeApp = Box<dyn FnOnce() -> Box<dyn eframe::App>>;

/// The window of the board at `path`, or of the last one, with its title.
/// An error comes with what to tell the person.
fn board_window(path: Option<PathBuf>) -> Result<(MakeApp, String), (String, anyhow::Error)> {
    let home = data_dir();
    let (board, notices) = match path {
        Some(path) => {
            let (board, left_out) =
                open_board_reporting(&path).map_err(|e| (dialog::open_message(&path, &e), e))?;
            let mut notices: Vec<String> = left_out.sentence().into_iter().collect();
            // The next start that names no board comes back to this one.
            if let Err(e) = ui::remember(&home, &board.root) {
                notices.push(format!(
                    "Refdesk could not note that this board was opened last: {e:#}"
                ));
            }
            (board, notices)
        }
        None => ui::startup(&home)?,
    };
    let title = board
        .root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Refdesk".into());
    // Kept until the process ends: as long as the window and its socket.
    std::mem::forget(lock::window(&data_dir()));
    let make: MakeApp = Box::new(move || Box::new(ui::BoardApp::with_notice(board, notices)));
    Ok((make, format!("Refdesk — {title}")))
}

/// The desktop entry's name: Wayland takes the icon and window rules from it,
/// and on X11 it is the window class.
const APP_ID: &str = "io.refdesk.Refdesk";
const ICON: &[u8] = include_bytes!("../../../assets/io.refdesk.Refdesk.png");

fn native_window(title: String, make: MakeApp) -> Result<(), eframe::Error> {
    let look = settings::look(&data_dir());
    if look.colors.is_none() {
        system::ask();
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(title)
        .with_app_id(APP_ID)
        .with_inner_size([1280., 800.])
        // Small enough to sit beside a painting program.
        .with_min_inner_size([360., 240.]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(ICON) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let start = move |cc: &eframe::CreationContext<'_>| {
        // Before the first frame, so that it is not drawn in another look.
        look.apply(&cc.egui_ctx);
        Ok(make())
    };
    eframe::run_native("Refdesk", options, Box::new(start))
}

fn unpack(src: &Path, dst: &Path) -> Result<()> {
    ensure!(!dst.try_exists()?, "{} already exists", dst.display());
    let board = Board::open_read_only(src)?;
    left_out::report(&board);
    fs::create_dir_all(dst.join("images"))?;
    let mut lost = HashSet::new();
    for (kind, key) in archive::files_of_board(&board.doc) {
        let Ok(bytes) = board.storage.bytes(kind, &key) else {
            lost.insert(key);
            continue;
        };
        let out = dst.join(kind.folder()).join(&key);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&out, bytes)?;
    }
    let mut doc = board.doc.clone();
    let lost = doc.leave_out(&lost);
    fs::write(dst.join("board.json"), serde_json::to_vec_pretty(&doc)?)?;
    say_unreadable(lost);
    Ok(())
}

fn say_unreadable(lost: usize) {
    if let Some(line) = left_out::unreadable(lost) {
        eprintln!("{line}");
    }
}

fn build(out: &Path, folder: &Path) -> Result<()> {
    let stage = tempfile::tempdir()?;
    let mut board = Board::open(stage.path().to_path_buf())?;
    let (folders, mut files): (Vec<PathBuf>, Vec<PathBuf>) = fs::read_dir(folder)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() || p.is_dir())
        .partition(|p| p.is_dir());
    files.sort();
    for file in files {
        board.add_new(import(&board.storage, &file)?, None)?;
    }
    archive::create(out, &board)?;
    match folders.len() {
        0 => {}
        1 => eprintln!("Left out 1 subfolder: build takes only the files directly in a folder."),
        n => eprintln!("Left out {n} subfolders: build takes only the files directly in a folder."),
    }
    Ok(())
}

/// Items for a file of any kind, saying which pages of a PDF are missing.
fn import(storage: &Storage, path: &Path) -> Result<Vec<Item>> {
    let pages = pdf::import_any(storage, path, None, &assets::open_any, pdf::MOST)?;
    if let Some(failed) = pages.failed {
        eprintln!("{failed}");
    }
    Ok(pages.items)
}

struct Job {
    imports: Vec<PathBuf>,
    script: Option<Value>,
    output: Option<PathBuf>,
    read: bool,
}

/// Apply every import and edit without saving; the caller saves once all of
/// them worked.
fn apply_job(board: &mut Board, job: &Job, company: &company::Company) -> Result<()> {
    board.defer_saves(true);
    let mut imported = Vec::new();
    let result = (|| {
        for import in &job.imports {
            let items = self::import(&board.storage, import)
                .with_context(|| format!("importing {}", import.display()))?;
            imported.extend(items.iter().cloned());
            board.add_new(items, None)?;
        }
        if let Some(script) = &job.script {
            // Silent on success: --read output must stay machine-readable JSON.
            host::handle(board, company, "", "board_edit", script)?;
        }
        Ok(())
    })();
    if result.is_err() {
        // A folder project keeps files in place, so take the new ones back.
        assets::discard(&board.storage, &imported);
    }
    board.defer_saves(false);
    result
}

fn script_value(path: &Path) -> Result<Value> {
    let (mut batch, base): (Value, PathBuf) = if path == Path::new("-") {
        (serde_json::from_reader(io::stdin())?, PathBuf::from("."))
    } else {
        let bytes = fs::read(path).with_context(|| format!("Reading {}", path.display()))?;
        (
            serde_json::from_slice(&bytes)?,
            path.parent().map(Path::to_path_buf).unwrap_or_default(),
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
        if matches!(op["op"].as_str(), Some("image" | "video" | "model"))
            && let Some(name) = op["path"].as_str()
        {
            op["path"] = serde_json::to_value(
                refdesk_engine::platform::canonical(&base.join(name))
                    .with_context(|| format!("reading {name}"))?,
            )?;
        }
    }
    Ok(batch)
}

fn headless(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let is_flag = |s: &OsString| s.to_string_lossy().starts_with('-');
    let path = PathBuf::from(
        args.next()
            .filter(|s| !is_flag(s))
            .context("refdesk -b BOARD [--import FILE] [--run FILE] [--render PNG] [--read]")?,
    );
    let mut job = Job {
        imports: vec![],
        script: None,
        output: None,
        read: false,
    };
    while let Some(flag) = args.next() {
        let flag = flag.to_string_lossy();
        let value = |args: &mut dyn Iterator<Item = OsString>| {
            args.next()
                .filter(|s| s == "-" || !is_flag(s))
                .map(PathBuf::from)
                .with_context(|| format!("Expected a path after {flag}"))
        };
        match &*flag {
            "--import" => job.imports.push(value(&mut args)?),
            "--run" if job.script.is_none() => job.script = Some(script_value(&value(&mut args)?)?),
            "--render" if job.output.is_none() => job.output = Some(value(&mut args)?),
            "--read" if !job.read => job.read = true,
            _ => bail!("Unknown or repeated option: {flag}. See refdesk --help"),
        }
    }
    let editing = !job.imports.is_empty() || job.script.is_some();
    // Refuse a bad --render before anything is changed.
    if job.output.as_deref() == Some(Path::new("-")) {
        ensure!(!job.read, "--read and --render - both write to stdout");
    } else if let Some(out) = &job.output {
        ensure!(
            out.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("png")),
            "--render needs a .png filename or -"
        );
        ensure!(!out.try_exists()?, "{} already exists", out.display());
    }
    let create = !path.try_exists()?;
    if create {
        ensure!(editing, "No board at {}", path.display());
        ensure!(is_packed_name(&path), "New boards need a .refdesk filename");
    }
    let company = company::Company::default();
    // A new NAME.refdesk is built privately and only packed into place once
    // every import and edit succeeded, so failures leave nothing behind.
    let board = if create {
        let stage = tempfile::tempdir()?;
        let mut fresh = Board::open(stage.path().to_path_buf())?;
        apply_job(&mut fresh, &job, &company)?;
        // Locked only now, so that a failed job leaves no lock file either.
        let lock = lock::project(&path)?;
        archive::create(&path, &fresh)?;
        Board::open_locked(lock)?
    } else if editing {
        let mut board = open_board(&path)?;
        left_out::report(&board);
        apply_job(&mut board, &job, &company)?;
        board.checkpoint()?;
        left_out::report_copy(&board);
        board
    } else {
        let board = open_board_read_only(&path)?;
        left_out::report(&board);
        board
    };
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
            fs::File::create_new(out)
                .and_then(|mut file| file.write_all(&png))
                .with_context(|| format!("writing {}", out.display()))?;
        }
    }
    if job.read || (!editing && job.output.is_none()) {
        // All of it: the short pages of `board_read` are for AIs, who pay for each word.
        println!("{}", board.state(0, usize::MAX, None));
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Bytes this thread has read so far.
    fn bytes_read() -> u64 {
        let io = fs::read_to_string("/proc/thread-self/io").unwrap();
        io.lines()
            .find_map(|l| l.strip_prefix("rchar: "))
            .unwrap()
            .parse()
            .unwrap()
    }

    #[test]
    fn the_window_icon_decodes() {
        let icon = eframe::icon_data::from_png_bytes(ICON).unwrap();
        assert_eq!([icon.width, icon.height], [128, 128]);
    }

    #[test]
    fn looking_for_a_pureref_header_reads_only_the_header() {
        let dir = tempfile::tempdir().unwrap();
        let pur = include_bytes!("../../refdesk-pur/tests/fixtures/v1.pur");
        for (name, start, is) in [
            ("big.refdesk", &b"PK\x03\x04"[..], false),
            ("big", pur, true),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, start).unwrap();
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_len(16 << 20)
                .unwrap();
            let before = bytes_read();
            assert_eq!(holds_pur(&path).unwrap(), is, "{name}");
            let read = bytes_read() - before;
            assert!(read < 4096, "{name}: {read} bytes read");
        }
    }
}
