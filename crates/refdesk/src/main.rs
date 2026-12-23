mod convert;
mod dialog;
mod failed;
mod host;
mod ui;

use anyhow::{Context, Result, bail, ensure};
use convert::LeftOut;
use refdesk_core::Assets;
use refdesk_engine::{archive, assets, board::Board, data_dir, lock};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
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
                let board = open_or_create(Path::new(&path))?;
                let revision = board.doc.revision;
                let board = Arc::new(Mutex::new(board));
                let host = host::BoardHost {
                    board: board.clone(),
                    say: Arc::new(Mutex::new(String::new())),
                };
                let stdin = io::BufReader::new(io::stdin());
                let mut stdout = io::stdout();
                let served = refdesk_mcp::serve(&host, stdin, &mut stdout);
                // Every edit already saved itself; this refreshes the stored preview.
                let board = board.lock().unwrap_or_else(|e| e.into_inner());
                if board.doc.revision != revision {
                    board.checkpoint()?;
                }
                served.map_err(anyhow::Error::from)
            }
            _ => bail!("usage: refdesk mcp [--headless BOARD]"),
        },
        Some(op @ ("pack" | "unpack")) => {
            let (Some(src), Some(dst)) = (args.next(), args.next()) else {
                bail!("refdesk {op} SOURCE DESTINATION")
            };
            if op == "pack" {
                let board = open_board_read_only(Path::new(&src))?;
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
                "refdesk                         Open the last board, or Workspace.refdesk
refdesk NAME.refdesk            Open a portable file, a board folder or board.json
refdesk NAME.pur                Convert a PureRef board to NAME.refdesk and open it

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

/// The window. What keeps the board out of it is also said on stderr, in
/// `error.log` and on screen, for someone who started it from an icon and sees
/// no terminal.
fn run_window(path: Option<PathBuf>) -> Result<()> {
    let env = |name: &str| std::env::var_os(name);
    let x11 = prefer_x11(env, x11_answers);
    match board_window(path) {
        Ok((make, title)) => {
            if let Err(e) = native_window(title, x11, make) {
                let message = dialog::window_message(&e);
                // Printed first: the dialog stays until it is dismissed.
                dialog::report(&data_dir(), &message, &anyhow::anyhow!("{e}"));
                if x11 {
                    eprintln!("REFDESK_WAYLAND=1 tries native Wayland instead of X11.");
                }
                dialog::show(&message);
                std::process::exit(1);
            }
        }
        Err((message, error)) => {
            dialog::report(&data_dir(), &message, &error);
            if !(dialog::wanted(env) && explain(x11, &message)) {
                std::process::exit(1);
            }
        }
    }
    Ok(())
}

/// Our own window for why the board cannot be opened. True when another board
/// was opened from it.
fn explain(x11: bool, message: &str) -> bool {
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
    let app = failed::Failed::new(message.to_owned(), pick, open);
    if let Err(e) = native_window("Refdesk".into(), x11, Box::new(|| Box::new(app))) {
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

fn native_window(title: String, x11: bool, make: MakeApp) -> Result<(), eframe::Error> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(title)
        .with_app_id(APP_ID)
        .with_inner_size([1280., 800.])
        // Small enough to sit beside a painting program.
        .with_min_inner_size([360., 240.]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(ICON) {
        viewport = viewport.with_icon(icon);
    }
    let mut options = eframe::NativeOptions {
        viewport,
        event_loop_builder: force_x11(x11),
        ..Default::default()
    };
    if x11 {
        // Nothing slows an XWayland window down to the screen's pace, so while
        // the mouse moves its frames pile up in the driver's queue and dragging
        // trails by up to three of them. Without the queue the newest frame is
        // shown, and the Wayland compositor still keeps it from tearing.
        options.wgpu_options.surface.present_mode = wgpu::PresentMode::AutoNoVsync;
    }
    eframe::run_native(
        "Refdesk",
        options,
        Box::new(move |cc| {
            if x11 {
                limit_frames(&cc.egui_ctx);
            }
            Ok(make())
        }),
    )
}

/// Without vsync a wheel zoom would draw thousands of frames a second. This is
/// above what nearly every screen shows and below what a hand can feel.
fn limit_frames(ctx: &egui::Context) {
    const APART: Duration = Duration::from_millis(4);
    let last = Mutex::new(None::<Instant>);
    ctx.on_begin_pass(
        "limit frames",
        Arc::new(move |_| {
            let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(early) = last.and_then(|t| APART.checked_sub(t.elapsed())) {
                std::thread::sleep(early);
            }
            *last = Some(Instant::now());
        }),
    );
}

/// Whether to take X11 (XWayland) although winit would take Wayland, where it
/// cannot receive dropped files. `REFDESK_WAYLAND=1` keeps native Wayland.
fn prefer_x11(var: impl Fn(&str) -> Option<OsString>, x11_answers: impl FnOnce() -> bool) -> bool {
    let set = |name| var(name).is_some_and(|v| !v.is_empty());
    // With only one of the two there, winit takes that one by itself.
    (set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET"))
        && set("DISPLAY")
        && !set("REFDESK_WAYLAND")
        && x11_answers()
}

/// Whether winit's X11 backend can start. It has to be found out beforehand:
/// the event loop cannot be made a second time after a failure.
#[cfg(target_os = "linux")]
fn x11_answers() -> bool {
    use x11_dl::{xcursor::Xcursor, xinput2::XInput2, xlib::Xlib, xlib_xcb::Xlib_xcb};
    let Ok(xlib) = Xlib::open() else {
        return false;
    };
    // SAFETY: the calls Xlib documents, on the display they return. winit does
    // the same later and needs threads to be set up first.
    let connected = unsafe {
        (xlib.XInitThreads)();
        let display = (xlib.XOpenDisplay)(std::ptr::null());
        if !display.is_null() {
            (xlib.XCloseDisplay)(display);
        }
        !display.is_null()
    };
    // The rest of what winit loads for X11; it panics without the last one.
    connected
        && Xcursor::open().is_ok()
        && Xlib_xcb::open().is_ok()
        && XInput2::open().is_ok()
        && xkbcommon_dl::x11::xkbcommon_x11_option().is_some()
}

#[cfg(not(target_os = "linux"))]
fn x11_answers() -> bool {
    false
}

#[cfg(target_os = "linux")]
fn force_x11(x11: bool) -> Option<eframe::EventLoopBuilderHook> {
    use winit::platform::x11::EventLoopBuilderExtX11;
    x11.then(|| {
        Box::new(
            |builder: &mut winit::event_loop::EventLoopBuilder<eframe::UserEvent>| {
                builder.with_x11();
            },
        ) as eframe::EventLoopBuilderHook
    })
}

#[cfg(not(target_os = "linux"))]
fn force_x11(_: bool) -> Option<eframe::EventLoopBuilderHook> {
    None
}

fn unpack(src: &Path, dst: &Path) -> Result<()> {
    ensure!(!dst.try_exists()?, "{} already exists", dst.display());
    let board = Board::open_read_only(src)?;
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

/// Apply every import and edit without saving; the caller saves once all of
/// them worked.
fn apply_job(board: &mut Board, job: &Job, say: &Arc<Mutex<String>>) -> Result<()> {
    board.defer_saves(true);
    let mut imported = Vec::new();
    let result = (|| {
        for import in &job.imports {
            let items = assets::import(&board.storage, import, None)
                .with_context(|| format!("importing {}", import.display()))?;
            imported.extend(items.iter().cloned());
            board.add_new(items, None)?;
        }
        if let Some(script) = &job.script {
            // Silent on success: --read output must stay machine-readable JSON.
            host::handle(board, say, "", "board_edit", script)?;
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
    let say = Arc::new(Mutex::new(String::new()));
    // A new NAME.refdesk is built privately and only packed into place once
    // every import and edit succeeded, so failures leave nothing behind.
    let mut board = if create {
        let stage = tempfile::tempdir()?;
        let mut fresh = Board::open(stage.path().to_path_buf())?;
        apply_job(&mut fresh, &job, &say)?;
        // Locked only now, so that a failed job leaves no lock file either.
        let lock = lock::project(&path)?;
        archive::create(&path, &fresh)?;
        Board::open_locked(lock)?
    } else if editing {
        let mut board = open_board(&path)?;
        apply_job(&mut board, &job, &say)?;
        board.checkpoint()?;
        board
    } else {
        open_board_read_only(&path)?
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
        let reply = host::handle(&mut board, &say, "", "board_read", &json!({}))?;
        for text in &reply.text {
            println!("{text}");
        }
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
    fn x11_is_taken_on_wayland_only_when_it_answers_and_nobody_says_no() {
        let with = |names: &[&str], answers: bool| {
            let var = |name: &str| names.contains(&name).then(|| "1".into());
            prefer_x11(var, || answers)
        };
        for wayland in ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"] {
            assert!(with(&[wayland, "DISPLAY"], true));
            // A DISPLAY that no server answers leaves winit on Wayland.
            assert!(!with(&[wayland, "DISPLAY"], false));
            assert!(!with(&[wayland, "DISPLAY", "REFDESK_WAYLAND"], true));
        }
        // Nothing to decide, and no server to ask.
        let empty = |name: &str| (name != "DISPLAY").then(OsString::new);
        assert!(!prefer_x11(empty, || panic!("asked")));
        for one in [&["DISPLAY"][..], &["WAYLAND_DISPLAY"], &[]] {
            let var = |name: &str| one.contains(&name).then(|| "1".into());
            assert!(!prefer_x11(var, || panic!("asked")));
        }
    }

    #[test]
    fn frames_are_kept_a_little_apart() {
        let ctx = egui::Context::default();
        limit_frames(&ctx);
        let start = Instant::now();
        for _ in 0..6 {
            ctx.run_ui(Default::default(), |_| {})
                .textures_delta
                .clear();
        }
        assert!(start.elapsed() >= Duration::from_millis(20));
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
