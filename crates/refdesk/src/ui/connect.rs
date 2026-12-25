//! Connecting an AI app with one click. Every app is a row of [`APPS`]: how it is
//! found, and whether it is told by its own command, by a link that it opens or
//! by a file that it installs. Refdesk never writes into the settings of another
//! app. Everything that starts a program or opens something goes through
//! [`Outside`], which tests replace.

use super::BoardApp;
use super::assistants::title;
use super::jobs::Task;
use super::links;
use crate::company::plainly;
use crate::theme;
use base64::{Engine, prelude::BASE64_STANDARD};
use egui::{RichText, Ui};
use refdesk_engine::platform;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    ffi::OsString,
    fs,
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

/// How long a command may take. One that looks may also start what it finds.
const LIMIT: Duration = Duration::from_secs(30);
/// How much of what a command says is read, in bytes.
const HEARD: u64 = 4 << 20;

struct App {
    name: &'static str,
    /// The name it has in `company`, in letters of any size.
    caller: &'static str,
    found: Found,
    how: How,
    /// What is left for the person to do.
    then: &'static str,
}

enum Found {
    /// Its program, on the `PATH` or in one of [`FOLDERS`].
    Program(&'static str),
    /// One of these is there.
    Place(&'static [&'static str]),
}

enum How {
    /// Its own command, which gets `-- PROGRAM mcp` at its end.
    Command {
        look: Look,
        /// What has to go before another Refdesk can be replaced.
        forget: Option<&'static [&'static str]>,
        add: &'static [&'static str],
    },
    /// A link that asks the person in that app, for the path of this program.
    Link(fn(&str) -> String),
    /// A file that asks the person in that app.
    File,
}

/// How to see whether an app has a Refdesk already.
enum Look {
    /// What its command prints.
    Ask(&'static [&'static str]),
    /// Its settings, which are only read: the first of these that has a folder.
    Read(&'static [&'static str]),
}

/// In the order they are shown. Of two with one name the first that is found
/// counts. In a place, `~` is the person's folder, `%NAME%` a variable and `*`
/// any letters.
const APPS: &[App] = &[
    App {
        name: "Claude Desktop",
        caller: "Claude",
        found: Found::Place(&[
            "%LOCALAPPDATA%/AnthropicClaude/claude.exe",
            // From the Store or as an MSIX.
            "%LOCALAPPDATA%/Packages/Claude_pzs8sxrjxfjjc",
            "/Applications/Claude.app",
            "~/Applications/Claude.app",
            "/usr/bin/claude-desktop",
        ]),
        how: How::File,
        then: "In Claude, click Install.",
    },
    App {
        name: "Claude Code",
        caller: "Claude Code",
        found: Found::Program("claude"),
        how: How::Command {
            look: Look::Ask(&["mcp", "get", "refdesk"]),
            // It refuses to add a second one.
            forget: Some(&["mcp", "remove", "--scope", "user", "refdesk"]),
            add: &[
                "mcp",
                "add",
                "--transport",
                "stdio",
                "--scope",
                "user",
                "refdesk",
            ],
        },
        then: "Added. Restart Claude Code.",
    },
    App {
        name: "Codex",
        caller: "Codex",
        found: Found::Program("codex"),
        how: How::Command {
            look: Look::Ask(&["mcp", "get", "refdesk", "--json"]),
            forget: None,
            add: &["mcp", "add", "refdesk"],
        },
        then: "Added. Restart Codex.",
    },
    // Without the command, the app can only be given the message.
    App {
        name: "Codex",
        caller: "Codex",
        found: Found::Place(&[
            "%LOCALAPPDATA%/Packages/OpenAI.Codex_*",
            "/Applications/Codex.app",
            "/Applications/ChatGPT.app",
        ]),
        how: How::Link(codex_link),
        then: "In Codex, send the message.",
    },
    App {
        name: "Cursor",
        caller: "Cursor",
        found: Found::Place(&[
            "%LOCALAPPDATA%/Programs/cursor/Cursor.exe",
            "%ProgramFiles%/cursor/Cursor.exe",
            "/Applications/Cursor.app",
            "~/Applications/Cursor.app",
            "/usr/share/cursor/cursor",
        ]),
        how: How::Link(cursor_link),
        then: "Confirm it in Cursor.",
    },
    App {
        name: "VS Code",
        caller: "VS Code",
        found: Found::Place(&[
            "%LOCALAPPDATA%/Programs/Microsoft VS Code/Code.exe",
            "%ProgramFiles%/Microsoft VS Code/Code.exe",
            "/Applications/Visual Studio Code.app",
            "~/Applications/Visual Studio Code.app",
            "/usr/share/code/code",
            "/opt/visual-studio-code/code",
            "/snap/bin/code",
            "/var/lib/flatpak/app/com.visualstudio.code",
        ]),
        how: How::Link(vs_code_link),
        then: "Confirm it in VS Code.",
    },
    App {
        name: "LM Studio",
        caller: "LM Studio",
        found: Found::Place(&[
            "%LOCALAPPDATA%/Programs/LM Studio/LM Studio.exe",
            "%ProgramFiles%/LM Studio/LM Studio.exe",
            "/Applications/LM Studio.app",
            "~/Applications/LM Studio.app",
        ]),
        how: How::Link(lm_studio_link),
        then: "Confirm it in LM Studio.",
    },
    App {
        name: "OpenCode",
        caller: "OpenCode",
        found: Found::Program("opencode"),
        how: How::Command {
            // `mcp list` leaves out what it has not started yet, and without
            // `--standalone` a server would stay behind.
            look: Look::Ask(&["debug", "config", "--standalone"]),
            forget: None,
            add: &["mcp", "add", "--global", "refdesk"],
        },
        then: "Added. Restart OpenCode.",
    },
    App {
        name: "Pi",
        caller: "Pi",
        found: Found::Program("pi"),
        how: How::Command {
            // `pi mcp list` first starts every server, and waits a minute for one
            // that hangs.
            look: Look::Read(&["%PI_CODING_AGENT_DIR%/mcp.json", "~/.pi/agent/mcp.json"]),
            forget: None,
            add: &["mcp", "add", "refdesk"],
        },
        then: "Added. Type /reload in Pi.",
    },
];

/// Where programs are besides the `PATH`, which is short for a window that was
/// started from an icon.
const FOLDERS: &[&str] = &[
    "~/.local/bin",
    "~/bin",
    "~/.opencode/bin",
    "~/.pi/agent/bin",
    "~/.claude/local",
    "~/.bun/bin",
    "~/.volta/bin",
    "~/.npm-global/bin",
    "~/.local/share/pnpm",
    "~/.nvm/versions/node/*/bin",
    "/opt/homebrew/bin",
    "/home/linuxbrew/.linuxbrew/bin",
    "/usr/local/bin",
    "/usr/bin",
    "/snap/bin",
    "%APPDATA%/npm",
    "%LOCALAPPDATA%/pnpm",
    "%LOCALAPPDATA%/Microsoft/WinGet/Links",
    "%LOCALAPPDATA%/Programs/OpenAI/Codex/bin",
    "~/scoop/shims",
];

/// What the person starts this Refdesk with, for an AI app to start too.
fn program() -> String {
    // Inside an AppImage the program itself is in a folder that goes away.
    let image = env::var_os("APPIMAGE").map(PathBuf::from);
    let program = image.or_else(|| env::current_exe().ok());
    platform::shown(&program.unwrap_or_else(|| "refdesk".into()))
}

/// What an AI needs to know to connect itself.
fn message(program: &str) -> String {
    format!(
        "Connect yourself to Refdesk, the reference board app on this computer, so you can see \
         and edit my open board.\n\
         Add it to your own MCP settings, for all my projects, as a local (stdio) server named \
         \"refdesk\". The command is \"{program}\" and its only argument is \"mcp\".\n\
         Keep my other servers and settings as they are, and change nothing else on my \
         computer.\n\
         Then tell me in simple words whether I need to restart or reload you, and what I can \
         ask you first."
    )
}

fn entry(program: &str) -> Value {
    json!({"command": program, "args": ["mcp"]})
}

fn encoded(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte.into());
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// <https://learn.chatgpt.com/docs/reference/commands.md>
fn codex_link(program: &str) -> String {
    format!("codex://new?prompt={}", encoded(&message(program)))
}

/// <https://cursor.com/docs/mcp/install-links>
fn cursor_link(program: &str) -> String {
    let config = encoded(&BASE64_STANDARD.encode(entry(program).to_string()));
    format!("cursor://anysphere.cursor-deeplink/mcp/install?name=refdesk&config={config}")
}

/// <https://code.visualstudio.com/api/extension-guides/ai/mcp>
fn vs_code_link(program: &str) -> String {
    let mut entry = entry(program);
    entry["name"] = "refdesk".into();
    format!("vscode:mcp/install?{}", encoded(&entry.to_string()))
}

/// <https://lmstudio.ai/docs/app/mcp/deeplink>
fn lm_studio_link(program: &str) -> String {
    let config = encoded(&BASE64_STANDARD.encode(entry(program).to_string()));
    format!("lmstudio://add_mcp?name=refdesk&config={config}")
}

/// The manifest of <https://github.com/modelcontextprotocol/mcpb>.
fn manifest(program: &str) -> Value {
    json!({
        "manifest_version": "0.3",
        "name": "refdesk",
        "display_name": "Refdesk",
        "version": crate::VERSION,
        "description": "See and edit your open Refdesk board",
        "author": {"name": "Refdesk"},
        "server": {
            "type": "binary",
            // Has to be there. What is started is the installed program.
            "entry_point": "refdesk",
            "mcp_config": entry(program),
        },
    })
}

/// Write the file that Claude Desktop installs. Alone in its folder, so that the
/// person sees which one it is.
fn write_bundle(file: &Path, program: &str) -> anyhow::Result<()> {
    let folder = file.parent().unwrap_or(file);
    fs::create_dir_all(folder)?;
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    let mut zip = zip::ZipWriter::new(&mut new);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("manifest.json", stored)?;
    zip.write_all(&serde_json::to_vec_pretty(&manifest(program))?)?;
    zip.finish()?;
    new.persist(file)?;
    Ok(())
}

/// What a computer has of what the table asks for.
#[derive(Clone)]
struct Computer {
    var: Arc<dyn Fn(&str) -> Option<OsString> + Send + Sync>,
    /// What `/` is.
    root: PathBuf,
    windows: bool,
}

impl Computer {
    fn this() -> Self {
        Self {
            // A test finds nothing of whoever runs it.
            var: Arc::new(|name| env::var_os(name).filter(|_| !cfg!(test))),
            root: match cfg!(test) {
                true => "/nowhere".into(),
                false => "/".into(),
            },
            windows: cfg!(windows),
        }
    }

    fn folder(&self, var: &str) -> Option<PathBuf> {
        (self.var)(var)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    }

    fn home(&self) -> Option<PathBuf> {
        self.folder(if self.windows { "USERPROFILE" } else { "HOME" })
    }

    /// The paths that a place of the table stands for. They need not be there.
    fn paths(&self, place: &str) -> Vec<PathBuf> {
        let (start, rest) = place.split_once('/').unwrap_or((place, ""));
        let start = match start {
            "" => Some(self.root.clone()),
            "~" => self.home(),
            var => self.folder(var.trim_matches('%')),
        };
        let mut paths: Vec<PathBuf> = start.into_iter().collect();
        for part in rest.split('/') {
            paths = match part.split_once('*') {
                None => paths.iter().map(|p| p.join(part)).collect(),
                Some((before, after)) => paths
                    .iter()
                    .filter_map(|p| fs::read_dir(p).ok())
                    .flatten()
                    .flatten()
                    .filter(|e| {
                        let name = e.file_name();
                        let name = name.to_string_lossy();
                        name.strip_prefix(before)
                            .is_some_and(|rest| rest.ends_with(after))
                    })
                    .map(|e| e.path())
                    .collect(),
            };
        }
        paths
    }

    /// Where programs are looked for, in this order.
    fn folders(&self) -> Vec<PathBuf> {
        let path = (self.var)("PATH").unwrap_or_default();
        let usual = FOLDERS.iter().flat_map(|place| self.paths(place));
        let mut folders: Vec<PathBuf> = Vec::new();
        for folder in env::split_paths(&path).chain(usual) {
            // What is there on Windows opens apps of the Store. An older Claude
            // Desktop calls itself claude.exe there.
            let store = self.windows && folder.ends_with("Microsoft/WindowsApps");
            if folder.is_absolute() && !store && !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        folders
    }

    fn program(&self, name: &str) -> Option<PathBuf> {
        let names = match self.windows {
            // npm also puts a script for other shells there, without an ending.
            true => vec![format!("{name}.exe"), format!("{name}.cmd")],
            false => vec![name.to_owned()],
        };
        let mut files = self.folders().into_iter().flat_map(|folder| {
            names
                .iter()
                .map(move |n| folder.join(n))
                .collect::<Vec<_>>()
        });
        files.find(|file| can_run(file))
    }

    /// The apps that are here, and their programs.
    fn find(&self) -> Vec<Here> {
        let mut here: Vec<Here> = Vec::new();
        for app in APPS {
            if here.iter().any(|h| h.app.name == app.name) {
                continue;
            }
            let program = match &app.found {
                Found::Program(name) => match self.program(name) {
                    Some(program) => Some(program),
                    None => continue,
                },
                Found::Place(places) => {
                    let mut paths = places.iter().flat_map(|place| self.paths(place));
                    if !paths.any(|path| path.exists()) {
                        continue;
                    }
                    None
                }
            };
            here.push(Here { app, program });
        }
        here
    }
}

fn can_run(file: &Path) -> bool {
    let Ok(about) = fs::metadata(file) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        about.is_file() && about.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    about.is_file()
}

/// An app that is on this computer.
#[derive(Clone)]
struct Here {
    app: &'static App,
    program: Option<PathBuf>,
}

/// What Refdesk wants of the system.
enum Errand {
    Run {
        program: PathBuf,
        args: Vec<String>,
        /// The `PATH` it gets.
        path: OsString,
        /// The folder it starts in.
        at: PathBuf,
    },
    /// Have the system open a link, a file or a folder.
    Open(String),
}

struct Answer {
    ok: bool,
    said: String,
    complained: String,
}

/// Runs an errand, on a worker. An error is why it could not even be tried or was
/// given up.
type Outside = Arc<dyn Fn(Errand) -> Result<Answer, String> + Send + Sync>;

fn outside(errand: Errand) -> Result<Answer, String> {
    assert!(!cfg!(test), "tests must not start or open anything");
    match errand {
        Errand::Run {
            program,
            args,
            path,
            at,
        } => run(&program, &args, &path, &at, LIMIT),
        Errand::Open(what) => Ok(Answer {
            ok: links::open(&what),
            said: String::new(),
            complained: String::new(),
        }),
    }
}

/// Start a program without a shell and wait for its end, but not for longer than
/// `limit`.
///
/// On Windows npm installs `.cmd` files, which only `cmd.exe` can run. The
/// standard library starts that for them and quotes every argument for it, or
/// refuses one that cannot be quoted safely.
fn run(
    program: &Path,
    args: &[String],
    path: &OsString,
    at: &Path,
    limit: Duration,
) -> Result<Answer, String> {
    // Files and not pipes: what the program leaves running would hold those open.
    let files = || io::Result::Ok((tempfile::tempfile()?, tempfile::tempfile()?));
    let (mut said, mut complained) = files().map_err(|e| e.to_string())?;
    let mut command = Command::new(program);
    command
        .args(args)
        .env("PATH", path)
        .env("NO_COLOR", "1")
        .current_dir(at)
        .stdin(Stdio::null())
        .stdout(said.try_clone().map_err(|e| e.to_string())?)
        .stderr(complained.try_clone().map_err(|e| e.to_string())?);
    #[cfg(unix)]
    links::apart(&mut command);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let end = Instant::now() + limit;
    let ended = loop {
        match child.try_wait() {
            Ok(Some(ended)) => break ended,
            Ok(None) if Instant::now() < end => thread::sleep(Duration::from_millis(20)),
            _ => {
                end_all(&mut child);
                return Err("No answer in time.".into());
            }
        }
    };
    let heard = |file: &mut fs::File| {
        let mut bytes = Vec::new();
        let _ = file.rewind();
        let _ = file.take(HEARD).read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    };
    Ok(Answer {
        ok: ended.success(),
        said: heard(&mut said),
        complained: heard(&mut complained),
    })
}

/// End a program and what it started: npm's are a script that starts another.
fn end_all(child: &mut Child) {
    #[cfg(unix)]
    if let Some(group) = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let system = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let _ = Command::new(Path::new(&system).join(r"System32\taskkill.exe"))
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The Refdesk that an app has already.
#[derive(Debug, PartialEq)]
enum There {
    None,
    Ours,
    Another,
}

/// What an app printed about its Refdesk, or what its settings have.
fn there(answer: &Answer, program: &str) -> Result<There, String> {
    // Some print more, and end with an error for a server that did not start.
    if let Ok(all) = serde_json::from_str::<Value>(&answer.said) {
        let with_args = format!("{program} mcp");
        return Ok(if has(&all, &|text| text == program || text == with_args) {
            There::Ours
        } else if has(&all, &|text| text == "refdesk") {
            There::Another
        } else {
            There::None
        });
    }
    let all = [&*answer.said, &*answer.complained].join("\n");
    let shown = format!(" {program}");
    if all.lines().any(|line| line.trim_end().ends_with(&shown)) {
        Ok(There::Ours)
    } else if all.to_lowercase().contains("no mcp server") {
        Ok(There::None)
    } else if answer.ok {
        Ok(There::Another)
    } else {
        Err(why(answer))
    }
}

/// Whether `is` holds for any text in it, names of fields too.
fn has(value: &Value, is: &dyn Fn(&str) -> bool) -> bool {
    match value {
        Value::String(text) => is(text),
        Value::Array(all) => all.iter().any(|v| has(v, is)),
        Value::Object(all) => all.iter().any(|(name, v)| is(name) || has(v, is)),
        _ => false,
    }
}

/// Why it failed, in one line.
fn why(answer: &Answer) -> String {
    let mut lines = answer.complained.lines().chain(answer.said.lines());
    match lines.find(|line| !line.trim().is_empty()) {
        Some(line) => line.trim().chars().take(300).collect(),
        None => "It did not work, and it did not say why.".into(),
    }
}

/// How connecting an app went.
#[derive(Debug, PartialEq)]
enum End {
    /// All that Refdesk can do is done.
    Done,
    /// It has another Refdesk, and the person did not say to replace it.
    Another,
    Failed(String),
}

/// Connects one app, on a worker.
struct Job {
    here: Here,
    /// This Refdesk.
    refdesk: String,
    replace: bool,
    bundle: Option<PathBuf>,
    computer: Computer,
    outside: Outside,
}

impl Job {
    fn work(&self) -> End {
        let done = match &self.here.app.how {
            How::Command { look, forget, add } => return self.command(look, *forget, add),
            How::Link(link) => self.open(link(&self.refdesk)),
            How::File => match &self.bundle {
                Some(file) => write_bundle(file, &self.refdesk)
                    .map_err(|e| format!("{e:#}"))
                    .and_then(|()| self.open(platform::shown(file))),
                None => Err("There is no folder for the file.".into()),
            },
        };
        match done {
            Ok(()) => End::Done,
            Err(why) => End::Failed(why),
        }
    }

    fn open(&self, what: String) -> Result<(), String> {
        match (self.outside)(Errand::Open(what))?.ok {
            true => Ok(()),
            false => Err(format!("{} did not open.", self.here.app.name)),
        }
    }

    fn command(&self, look: &Look, forget: Option<&[&str]>, add: &[&str]) -> End {
        let there = match look {
            Look::Ask(args) => self
                .run(args, &[])
                .and_then(|said| there(&said, &self.refdesk)),
            Look::Read(places) => Ok(self.read(places)),
        };
        match there {
            Ok(There::Ours) => return End::Done,
            Ok(There::Another) if !self.replace => return End::Another,
            Ok(There::Another) => {
                if let Some(args) = forget
                    && let Err(why) = self.run(args, &[])
                {
                    return End::Failed(why);
                }
                // If it refused, adding does too and says why.
            }
            Ok(There::None) => {}
            Err(why) => return End::Failed(why),
        }
        match self.run(add, &["--", &self.refdesk, "mcp"]) {
            Ok(answer) if answer.ok => End::Done,
            Ok(answer) => End::Failed(why(&answer)),
            Err(why) => End::Failed(why),
        }
    }

    fn read(&self, places: &[&str]) -> There {
        let file = places.iter().flat_map(|p| self.computer.paths(p)).next();
        let Some(said) = file.and_then(|file| fs::read_to_string(file).ok()) else {
            return There::None;
        };
        // Its command refuses settings that it cannot read, and says so.
        match serde_json::from_str::<Value>(&said) {
            Ok(_) => {
                let answer = Answer {
                    ok: true,
                    said,
                    complained: String::new(),
                };
                there(&answer, &self.refdesk).unwrap_or(There::Another)
            }
            Err(_) => There::None,
        }
    }

    fn run(&self, args: &[&str], more: &[&str]) -> Result<Answer, String> {
        let program = self.here.program.clone().unwrap_or_default();
        // Programs of npm need `node`, which often is beside them.
        let beside = program.parent().map(Path::to_owned);
        let folders = beside.into_iter().chain(self.computer.folders());
        let path = env::join_paths(folders).map_err(|e| e.to_string())?;
        (self.outside)(Errand::Run {
            program,
            args: args.iter().chain(more).map(|&a| a.to_owned()).collect(),
            path,
            // Not where Refdesk was started, which may be a project with settings
            // of its own.
            at: self.computer.home().unwrap_or_else(env::temp_dir),
        })
    }
}

/// How far connecting an app is.
enum Step {
    Working(Task<End>),
    Ended(End),
}

/// The part of the dialog that connects an AI.
pub(super) struct Connect {
    computer: Computer,
    outside: Outside,
    looking: Option<Task<Vec<Here>>>,
    /// Those on this computer, once that is known.
    here: Option<Vec<Here>>,
    steps: HashMap<&'static str, Step>,
    /// What was copied last.
    pub(super) copied: Option<&'static str>,
}

impl Default for Connect {
    fn default() -> Self {
        Self {
            computer: Computer::this(),
            outside: Arc::new(outside),
            looking: None,
            here: None,
            steps: HashMap::new(),
            copied: None,
        }
    }
}

impl Connect {
    /// The dialog was closed. What is still at work goes on.
    pub(super) fn closed(&mut self) {
        self.looking = None;
        self.here = None;
        self.copied = None;
        self.steps
            .retain(|_, step| matches!(step, Step::Working(_)));
    }

    fn poll(&mut self) {
        if let Some(found) = self.looking.as_ref().and_then(Task::poll) {
            self.looking = None;
            self.here = Some(found.unwrap_or_default());
        }
        for step in self.steps.values_mut() {
            if let Step::Working(task) = step
                && let Some(end) = task.poll()
            {
                let end = end.unwrap_or_else(|| End::Failed("It did not work.".into()));
                *step = Step::Ended(end);
            }
        }
    }
}

/// What the person pressed in the row of an app.
enum Pressed {
    Connect { replace: bool },
    Keep,
    ShowFile,
}

impl BoardApp {
    pub(super) fn connecting(&mut self, ui: &mut Ui) {
        self.connect.poll();
        if self.connect.here.is_none() && self.connect.looking.is_none() {
            let computer = self.connect.computer.clone();
            self.connect.looking = Some(Task::start(&self.wake, move || computer.find()));
        }
        title(ui, "Connect an AI");
        let here = self.connect.here.clone().unwrap_or_default();
        let ais = self.company.ais();
        for app in &here {
            let caller = app.app.caller;
            let called = ais.iter().any(|ai| ai.name.eq_ignore_ascii_case(caller));
            if let Some(pressed) = self.app_row(ui, app.app, called) {
                self.pressed_for(app, pressed);
                ui.ctx().request_repaint();
            }
        }
        if !here.is_empty() {
            ui.add_space(6.);
            ui.label(RichText::new("Another app").strong());
        }
        ui.label("Paste this message into your AI app. It sets itself up.");
        let program = program();
        let json = json!({"mcpServers": {"refdesk": entry(&program)}});
        let ways = [
            ("Copy message", message(&program)),
            ("Copy JSON", format!("{json:#}")),
        ];
        ui.horizontal_wrapped(|ui| {
            for (name, text) in ways {
                if ui.button(name).clicked() {
                    ui.ctx().copy_text(text);
                    self.connect.copied = Some(name);
                }
                if self.connect.copied == Some(name) {
                    ui.colored_label(theme::colors(ui.ctx()).good, "Copied");
                }
            }
        });
    }

    fn app_row(&self, ui: &mut Ui, app: &App, called: bool) -> Option<Pressed> {
        let mut pressed = None;
        let colors = theme::colors(ui.ctx());
        let step = self.connect.steps.get(app.name).filter(|_| !called);
        let command = matches!(app.how, How::Command { .. });
        ui.horizontal(|ui| {
            ui.label(app.name);
            let end = egui::Layout::right_to_left(egui::Align::Center);
            ui.with_layout(end, |ui| {
                if called {
                    ui.colored_label(colors.good, "Connected");
                    return;
                }
                let working = command && matches!(step, Some(Step::Working(_)));
                let text = if working { "Connecting…" } else { "Connect" };
                let button = ui.add_enabled(!working, egui::Button::new(text));
                if button
                    .accessible_name(format!("Connect {}", app.name))
                    .clicked()
                {
                    pressed = Some(Pressed::Connect { replace: false });
                }
            });
        });
        match step {
            None => {}
            Some(Step::Working(_)) if command => {}
            Some(Step::Ended(End::Another)) => {
                let name = app.name;
                ui.label(format!("{name} already has another Refdesk. Replace it?"));
                ui.horizontal(|ui| {
                    if ui.button("Replace").clicked() {
                        pressed = Some(Pressed::Connect { replace: true });
                    }
                    if ui.button("Keep").clicked() {
                        pressed = Some(Pressed::Keep);
                    }
                });
            }
            Some(Step::Ended(End::Failed(why))) => {
                let why = RichText::new(plainly(why)).color(colors.error);
                ui.add(egui::Label::new(why).truncate());
            }
            // The app may be open before whatever opened it ends.
            Some(Step::Working(_) | Step::Ended(End::Done)) => {
                ui.weak(app.then);
            }
        }
        // Also for when nothing opened.
        if step.is_some() && matches!(app.how, How::File) && ui.small_button("Show file").clicked()
        {
            pressed = Some(Pressed::ShowFile);
        }
        pressed
    }

    fn pressed_for(&mut self, here: &Here, pressed: Pressed) {
        let connect = &mut self.connect;
        let bundle = self
            .files
            .home
            .as_ref()
            .map(|home| home.join("claude").join("refdesk.mcpb"));
        let replace = match pressed {
            Pressed::Connect { replace } => replace,
            Pressed::Keep => {
                connect.steps.remove(here.app.name);
                return;
            }
            Pressed::ShowFile => {
                let folder = bundle.as_deref().and_then(Path::parent);
                let folder = folder.map(platform::shown).unwrap_or_default();
                let outside = connect.outside.clone();
                // The person sees for themselves whether it opened.
                drop(Task::start(&self.wake, move || {
                    outside(Errand::Open(folder))
                }));
                return;
            }
        };
        let job = Job {
            here: here.clone(),
            refdesk: program(),
            replace,
            bundle,
            computer: connect.computer.clone(),
            outside: connect.outside.clone(),
        };
        let task = Task::start(&self.wake, move || job.work());
        connect.steps.insert(here.app.name, Step::Working(task));
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        lock,
        tests::{app, board},
        toolbar::Help,
    };
    use super::*;
    use egui::vec2;
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_mcp::{Agent, Host, Stop};
    use std::sync::Mutex;

    /// Everything that a shell, a link or JSON could stumble over.
    const ODD: &str = "/opt/Ali's \"مرجع\" & 100%/ref desk";

    /// A computer in a folder, with nothing on it.
    struct Made {
        dir: tempfile::TempDir,
        vars: HashMap<&'static str, OsString>,
        windows: bool,
    }

    impl Made {
        fn new(windows: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().join("home/me");
            fs::create_dir_all(&home).unwrap();
            let vars = match windows {
                true => vec![
                    ("USERPROFILE", home.clone()),
                    ("LOCALAPPDATA", home.join("Local")),
                    ("APPDATA", home.join("Roaming")),
                    ("ProgramFiles", dir.path().join("Program Files")),
                ],
                false => vec![("HOME", home)],
            };
            let vars = vars.into_iter().map(|(name, at)| (name, at.into()));
            Self {
                vars: vars.collect(),
                dir,
                windows,
            }
        }
        /// Put a program there.
        fn put(&self, at: &str) -> PathBuf {
            let file = self.dir.path().join(at);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, "").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
            }
            file
        }
        fn path(&mut self, folders: &[&str]) {
            let folders = folders.iter().map(|f| self.dir.path().join(f));
            let path = env::join_paths(folders).unwrap();
            self.vars.insert("PATH", path);
        }
        fn computer(&self) -> Computer {
            let vars = self.vars.clone();
            Computer {
                var: Arc::new(move |name| vars.get(name).cloned()),
                root: self.dir.path().to_owned(),
                windows: self.windows,
            }
        }
        fn names(&self) -> Vec<&'static str> {
            let here = self.computer().find();
            here.iter().map(|h| h.app.name).collect()
        }
    }

    #[test]
    fn apps_are_found_on_the_path_and_where_they_usually_are() {
        let mut made = Made::new(false);
        assert!(made.names().is_empty());
        let usual = made.put("home/me/.local/bin/claude");
        made.put("home/me/.nvm/versions/node/v24.1.0/bin/codex");
        made.put("usr/share/code/code");
        // Not a program, and not an app.
        fs::create_dir_all(made.dir.path().join("usr/bin/pi")).unwrap();
        fs::write(made.dir.path().join("usr/bin/opencode"), "").unwrap();
        #[cfg(unix)]
        assert_eq!(made.names(), ["Claude Code", "Codex", "VS Code"]);

        let found = |made: &Made| made.computer().program("claude");
        assert_eq!(found(&made), Some(usual));
        let first = made.put("mine/claude");
        made.path(&["mine", "usr/bin"]);
        assert_eq!(found(&made), Some(first), "the PATH counts first");
        // The folder that Refdesk was started in is not to be trusted.
        made.vars.insert("PATH", "mine:.:".into());
        assert!(found(&made).unwrap().starts_with(made.dir.path()));
    }

    #[test]
    fn apps_are_found_on_windows() {
        let mut made = Made::new(true);
        made.put("home/me/Local/Packages/Claude_pzs8sxrjxfjjc/AppData/x");
        made.put("home/me/Local/Programs/cursor/Cursor.exe");
        made.put("Program Files/Microsoft VS Code/Code.exe");
        made.put("home/me/Local/Programs/LM Studio/LM Studio.exe");
        // An old Claude Desktop, which would open.
        made.put("home/me/Local/Microsoft/WindowsApps/claude.exe");
        made.path(&["home/me/Local/Microsoft/WindowsApps"]);
        let desktops = ["Claude Desktop", "Cursor", "VS Code", "LM Studio"];
        assert_eq!(made.names(), desktops);

        made.put("home/me/Local/Packages/OpenAI.Codex_2p2nqsd0c76g0/x");
        let codex = |made: &Made| {
            let here = made.computer().find();
            here.into_iter().find(|h| h.app.name == "Codex").unwrap()
        };
        assert!(matches!(codex(&made).app.how, How::Link(_)));
        // With its command there is nothing left to send.
        made.put("home/me/Roaming/npm/codex");
        assert!(matches!(codex(&made).app.how, How::Link(_)));
        let npm = made.put("home/me/Roaming/npm/codex.cmd");
        assert!(matches!(codex(&made).app.how, How::Command { .. }));
        assert_eq!(codex(&made).program, Some(npm));
    }

    fn row(name: &str, link: bool) -> &'static App {
        let is = |a: &&App| a.name == name && matches!(a.how, How::Link(_)) == link;
        APPS.iter().find(is).unwrap()
    }

    fn undone(text: &str) -> String {
        let mut bytes = text.bytes();
        let mut out = Vec::new();
        while let Some(byte) = bytes.next() {
            out.push(match byte {
                b'%' => {
                    let two = [bytes.next().unwrap(), bytes.next().unwrap()];
                    u8::from_str_radix(str::from_utf8(&two).unwrap(), 16).unwrap()
                }
                plain => plain,
            });
        }
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn the_links_are_as_the_apps_want_them() {
        let link = |name| match row(name, true).how {
            How::Link(link) => link(ODD),
            _ => unreachable!(),
        };
        let entry = json!({"command": ODD, "args": ["mcp"]});
        for (name, start) in [
            (
                "Cursor",
                "cursor://anysphere.cursor-deeplink/mcp/install?name=refdesk&config=",
            ),
            ("LM Studio", "lmstudio://add_mcp?name=refdesk&config="),
        ] {
            let link = link(name);
            let config = undone(link.strip_prefix(start).unwrap());
            let config = BASE64_STANDARD.decode(config).unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&config).unwrap(), entry);
        }
        let code = link("VS Code");
        let code = undone(code.strip_prefix("vscode:mcp/install?").unwrap());
        let named = json!({"name": "refdesk", "command": ODD, "args": ["mcp"]});
        assert_eq!(serde_json::from_str::<Value>(&code).unwrap(), named);
        let codex = link("Codex");
        let prompt = undone(codex.strip_prefix("codex://new?prompt=").unwrap());
        assert_eq!(prompt, message(ODD));
        assert!(prompt.contains(&format!("\"{ODD}\"")));
        // Windows opens nothing longer than 2083.
        assert!(codex.len() < 2000, "{}", codex.len());
        for name in ["Cursor", "LM Studio", "VS Code", "Codex"] {
            let safe = |c: char| c.is_ascii_graphic() && !"\"'<>\\^`{|} ".contains(c);
            assert!(link(name).chars().all(safe), "{name}");
        }
    }

    #[test]
    fn the_file_for_claude_has_only_a_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("صور/claude/refdesk.mcpb");
        for program in ["/old/refdesk", ODD] {
            write_bundle(&file, program).unwrap();
            let mut zip = zip::ZipArchive::new(fs::File::open(&file).unwrap()).unwrap();
            assert_eq!(zip.len(), 1);
            let manifest: Value =
                serde_json::from_reader(zip.by_name("manifest.json").unwrap()).unwrap();
            // Its schema for version 0.3 allows no other fields than its own.
            assert_eq!(
                manifest,
                json!({
                    "manifest_version": "0.3",
                    "name": "refdesk",
                    "display_name": "Refdesk",
                    "version": crate::VERSION,
                    "description": "See and edit your open Refdesk board",
                    "author": {"name": "Refdesk"},
                    "server": {
                        "type": "binary",
                        "entry_point": "refdesk",
                        "mcp_config": {"command": program, "args": ["mcp"]},
                    },
                })
            );
        }
        let folder = fs::read_dir(file.parent().unwrap()).unwrap();
        assert_eq!(folder.count(), 1, "nothing else is left there");
    }

    fn said(ok: bool, said: &str, complained: &str) -> Answer {
        Answer {
            ok,
            said: said.into(),
            complained: complained.into(),
        }
    }

    #[test]
    fn what_an_app_says_of_its_refdesk_is_understood() {
        let is = |answer: Answer, program| there(&answer, program);
        let codex = |command| {
            let transport = json!({"type": "stdio", "command": command, "args": ["mcp"]});
            let all = json!({"name": "refdesk", "enabled": true, "transport": transport});
            said(true, &format!("{all:#}"), "")
        };
        assert_eq!(is(codex(ODD), ODD), Ok(There::Ours));
        assert_eq!(is(codex("/old/refdesk"), ODD), Ok(There::Another));
        let none = "Error: No MCP server named 'refdesk' found.";
        assert_eq!(is(said(false, "", none), ODD), Ok(There::None));
        let broken = "Error: config.toml:3: expected `=`\nmore";
        let why = is(said(false, "", broken), ODD).unwrap_err();
        assert_eq!(why, "Error: config.toml:3: expected `=`");

        let claude = |command| {
            let text = format!(
                "refdesk:\n  Scope: User config\n  Status: ✘ Failed to connect\n  Type: stdio\n  \
                 Command: {command}\n  Args: mcp\n"
            );
            said(true, &text, "")
        };
        assert_eq!(is(claude(ODD), ODD), Ok(There::Ours));
        assert_eq!(is(claude("/old/refdesk"), "/refdesk"), Ok(There::Another));

        // As OpenCode 2.6.4 prints it.
        let open_code = |servers| {
            let info = json!({"mcp": {"servers": servers}});
            let at = "/home/me/.config/opencode/opencode.json";
            let all = json!([{"type": "document", "path": at, "info": info}]);
            said(true, &all.to_string(), "")
        };
        let server = |command: &str| json!({"type": "local", "command": [command, "mcp"]});
        for (servers, expected) in [
            (json!({}), There::None),
            (json!({"other": server("/x")}), There::None),
            (json!({"refdesk": server("/x")}), There::Another),
            (json!({"refdesk": server(ODD)}), There::Ours),
        ] {
            assert_eq!(is(open_code(servers), ODD), Ok(expected));
        }
    }

    /// Writes down what it is asked, and answers from a list.
    #[derive(Clone, Default)]
    struct Fake {
        asked: Arc<Mutex<Vec<Vec<String>>>>,
        answers: Arc<Mutex<Vec<Result<Answer, String>>>>,
    }

    impl Fake {
        fn will(&self, answers: impl IntoIterator<Item = Result<Answer, String>>) {
            lock(&self.answers).extend(answers);
        }
        fn asked(&self) -> Vec<Vec<String>> {
            std::mem::take(&mut lock(&self.asked))
        }
        fn outside(&self) -> Outside {
            let fake = self.clone();
            Arc::new(move |errand| {
                lock(&fake.asked).push(match errand {
                    Errand::Run {
                        program, mut args, ..
                    } => {
                        let name = program.file_name().unwrap();
                        args.insert(0, name.to_string_lossy().into());
                        args
                    }
                    Errand::Open(what) => vec![what],
                });
                let mut answers = lock(&fake.answers);
                match answers.is_empty() {
                    true => Ok(said(true, "", "")),
                    false => answers.remove(0),
                }
            })
        }
    }

    #[test]
    fn each_command_is_run_with_the_path_as_it_is() {
        let made = Made::new(false);
        let none = || Ok(said(false, "", "No MCP server named refdesk"));
        let other = || Ok(said(true, r#"{"name": "refdesk", "command": "/x"}"#, ""));
        let words = |text: &str| text.split(' ').map(str::to_owned).collect::<Vec<_>>();
        for (name, program, look, forget, add) in [
            (
                "Claude Code",
                "claude",
                "claude mcp get refdesk",
                Some("claude mcp remove --scope user refdesk"),
                "claude mcp add --transport stdio --scope user refdesk --",
            ),
            (
                "Codex",
                "codex",
                "codex mcp get refdesk --json",
                None,
                "codex mcp add refdesk --",
            ),
            (
                "OpenCode",
                "opencode",
                "opencode debug config --standalone",
                None,
                "opencode mcp add --global refdesk --",
            ),
        ] {
            let fake = Fake::default();
            let mut job = Job {
                here: Here {
                    app: row(name, false),
                    program: Some(format!("/bin/{program}").into()),
                },
                refdesk: ODD.into(),
                replace: false,
                bundle: None,
                computer: made.computer(),
                outside: fake.outside(),
            };
            let look = words(look);
            let mut add = words(add);
            add.extend([ODD.to_owned(), "mcp".into()]);
            fake.will([none()]);
            assert_eq!(job.work(), End::Done, "{name}");
            assert_eq!(fake.asked(), [look.clone(), add.clone()]);
            // Nothing is changed before the person says so.
            fake.will([other()]);
            assert_eq!(job.work(), End::Another, "{name}");
            assert_eq!(fake.asked(), std::slice::from_ref(&look));
            job.replace = true;
            fake.will([other()]);
            assert_eq!(job.work(), End::Done, "{name}");
            let all = [Some(look), forget.map(words), Some(add)];
            assert_eq!(fake.asked(), all.into_iter().flatten().collect::<Vec<_>>());
            // Nor when it could not look.
            fake.will([Err("No answer in time.".into())]);
            assert_eq!(job.work(), End::Failed("No answer in time.".into()));
            assert_eq!(fake.asked().len(), 1);
        }
    }

    #[test]
    fn the_settings_of_pi_are_only_read() {
        let mut made = Made::new(false);
        let fake = Fake::default();
        let work = |made: &Made| {
            let job = Job {
                here: Here {
                    app: row("Pi", false),
                    program: Some("/bin/pi".into()),
                },
                refdesk: ODD.into(),
                replace: false,
                bundle: None,
                computer: made.computer(),
                outside: fake.outside(),
            };
            job.work()
        };
        let add = ["pi", "mcp", "add", "refdesk", "--", ODD, "mcp"];
        assert_eq!(work(&made), End::Done);
        assert_eq!(fake.asked(), [add]);
        let file = made.put("home/me/.pi/agent/mcp.json");
        let has = |file: &Path, command: &str| {
            let all = json!({"mcpServers": {"refdesk": {"command": command, "args": ["mcp"]}}});
            fs::write(file, all.to_string()).unwrap();
        };
        has(&file, ODD);
        assert_eq!(work(&made), End::Done);
        assert!(fake.asked().is_empty(), "it is there");
        has(&file, "/old/refdesk");
        assert_eq!(work(&made), End::Another);
        assert!(fake.asked().is_empty());
        // Pi itself says what is wrong with these.
        fs::write(&file, "{refdesk").unwrap();
        fake.will([Ok(said(false, "", "Could not update mcp.json"))]);
        assert_eq!(work(&made), End::Failed("Could not update mcp.json".into()));
        assert_eq!(fake.asked(), [add]);
        // Settings that were moved.
        let moved = made.put("moved/mcp.json");
        has(&moved, ODD);
        let folder = moved.parent().unwrap().into();
        made.vars.insert("PI_CODING_AGENT_DIR", folder);
        assert_eq!(work(&made), End::Done);
        assert!(fake.asked().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_program_gets_its_arguments_as_they_are_and_no_input() {
        let run = |script: &str, more: &[&str], limit| {
            let args = ["-c", script, "sh"].into_iter().chain(more.iter().copied());
            let args: Vec<String> = args.map(str::to_owned).collect();
            let path = env::var_os("PATH").unwrap();
            super::run(Path::new("/bin/sh"), &args, &path, Path::new("/"), limit)
        };
        let long = Duration::from_secs(20);
        let answer = run("cat; pwd; printf '%s|' \"$@\"", &[ODD, "$(id)", ""], long).unwrap();
        assert!(answer.ok);
        assert_eq!(answer.said, format!("/\n{ODD}|$(id)||"));
        let answer = run("echo; echo; echo no such thing >&2; exit 3", &[], long).unwrap();
        assert!(!answer.ok);
        assert_eq!(why(&answer), "no such thing");

        // One that hangs is ended with what it started.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("late");
        let late = "(sleep 2; touch \"$1\") & wait";
        let start = Instant::now();
        let short = Duration::from_millis(200);
        let end = run(late, &[file.to_str().unwrap()], short);
        assert_eq!(end.err().as_deref(), Some("No answer in time."));
        assert!(start.elapsed() < Duration::from_secs(2));
        // What goes on after its end is not waited for.
        let start = Instant::now();
        assert!(run("sleep 2 & echo done", &[], long).unwrap().ok);
        assert!(start.elapsed() < Duration::from_secs(2));
        thread::sleep(Duration::from_millis(2500));
        assert!(!file.exists());

        let missing = Path::new("/nowhere/codex");
        let path = OsString::new();
        assert!(super::run(missing, &[], &path, Path::new("/"), long).is_err());
    }

    /// The dialog on a made computer.
    struct Window {
        h: Harness<'static, BoardApp>,
        fake: Fake,
        made: Made,
        _dir: tempfile::TempDir,
    }

    impl Window {
        fn new(programs: &[&str], size: egui::Vec2, scale: f32) -> Self {
            let made = Made::new(false);
            for program in programs {
                made.put(program);
            }
            let (board, dir) = board();
            let mut h = app(board, &dir.path().join("live.sock"));
            h.set_size(size);
            h.set_pixels_per_point(scale);
            let fake = Fake::default();
            let state = h.state_mut();
            state.connect.computer = made.computer();
            state.connect.outside = fake.outside();
            state.files.home = Some(made.dir.path().join("data"));
            state.help = Some(Help::Assistants);
            let mut w = Self {
                h,
                fake,
                made,
                _dir: dir,
            };
            w.until("looked", |w| w.h.state().connect.here.is_some());
            w.h.run();
            w
        }
        fn shows(&self, part: &str) -> bool {
            self.h.query_all_by_label_contains(part).next().is_some()
        }
        fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
            let limit = Instant::now() + Duration::from_secs(20);
            while !done(self) {
                assert!(Instant::now() < limit, "never happened: {what}");
                thread::sleep(Duration::from_millis(1));
                self.h.step();
            }
        }
        fn click(&mut self, name: &str) {
            self.h.get_by_label(name).click();
            self.h.run();
            let working = |step: &Step| matches!(step, Step::Working(_));
            self.until("an end", |w| {
                !w.h.state().connect.steps.values().any(working)
            });
            self.h.run();
        }
        fn call(&mut self, ai: &str) {
            let agent = Agent {
                id: ai.into(),
                name: ai.into(),
                folder: None,
            };
            let host = self.h.state().host.clone();
            host.call(&agent, "board_read", json!({}), &Stop::default())
                .unwrap();
            self.h.run();
        }
    }

    const WIDE: egui::Vec2 = vec2(1280., 760.);
    const CODEX: &str = "home/me/.local/bin/codex";

    #[test]
    fn without_any_app_there_is_only_the_message() {
        let mut w = Window::new(&[], WIDE, 1.);
        assert!(!w.shows("Another app") && !w.shows("Connect Codex"));
        let json = json!({"mcpServers": {"refdesk": entry(&program())}});
        for (name, text) in [
            ("Copy message", message(&program())),
            ("Copy JSON", format!("{json:#}")),
        ] {
            w.h.get_by_label(name).click();
            w.h.step();
            let commands = &w.h.output().platform_output.commands;
            let copied = |c: &egui::OutputCommand| matches!(c, egui::OutputCommand::CopyText(t) if *t == text);
            assert!(commands.iter().any(copied), "{name}: {commands:?}");
            w.h.run();
            assert!(w.shows("Copied"));
        }
        assert!(w.fake.asked().is_empty());
    }

    #[test]
    fn an_app_is_connected_once_it_has_called() {
        let mut w = Window::new(&[CODEX], WIDE, 1.);
        assert!(w.shows("Another app") && !w.shows("Connect Claude Code"));
        w.fake
            .will([Ok(said(false, "", "No MCP server named 'refdesk' found."))]);
        w.click("Connect Codex");
        assert_eq!(w.fake.asked().len(), 2);
        assert!(w.shows("Added. Restart Codex.") && !w.shows("Connected"));
        // Another AI is not this one.
        w.call("Claude Code");
        assert!(!w.shows("Connected") && w.shows("Connect Codex"));
        w.call("Codex");
        assert!(w.shows("Connected") && !w.shows("Connect Codex"));
        assert!(!w.shows("Restart Codex"));
    }

    #[test]
    fn another_refdesk_is_replaced_only_when_the_person_says_so() {
        let mut w = Window::new(&[CODEX], WIDE, 1.);
        let other = || Ok(said(true, r#"{"name": "refdesk", "command": "/x"}"#, ""));
        const QUESTION: &str = "Codex already has another Refdesk. Replace it?";
        w.fake.will([other()]);
        w.click("Connect Codex");
        assert!(w.shows(QUESTION));
        w.click("Keep");
        assert!(!w.shows(QUESTION));
        assert_eq!(w.fake.asked().len(), 1, "it only looked");
        w.fake.will([other()]);
        w.click("Connect Codex");
        w.fake.will([other()]);
        w.click("Replace");
        assert!(w.shows("Added. Restart Codex.") && !w.shows(QUESTION));
        assert_eq!(w.fake.asked().last().unwrap()[..3], ["codex", "mcp", "add"]);
    }

    #[test]
    fn what_goes_wrong_is_said_in_one_line() {
        let programs = [CODEX, "usr/share/code/code", "usr/bin/claude-desktop"];
        let mut w = Window::new(&programs, WIDE, 1.);
        w.fake
            .will([Ok(said(false, "", "Error: config.toml is damaged\nline 3"))]);
        w.click("Connect Codex");
        assert!(w.shows("config.toml is damaged") && !w.shows("line 3"));
        assert!(w.shows("Copy message"));
        w.fake.will([Ok(said(false, "", ""))]);
        w.click("Connect VS Code");
        assert!(w.shows("VS Code did not open."));
        assert!(!w.shows("Show file"));

        w.fake.will([Ok(said(false, "", ""))]);
        w.click("Connect Claude Desktop");
        assert!(w.shows("Claude Desktop did not open.") && w.shows("Show file"));
        w.click("Connect Claude Desktop");
        assert!(w.shows("In Claude, click Install."));
        let bundle = w.made.dir.path().join("data/claude/refdesk.mcpb");
        assert!(bundle.is_file());
        assert_eq!(w.fake.asked().pop().unwrap(), [platform::shown(&bundle)]);
        w.click("Show file");
        let folder = platform::shown(bundle.parent().unwrap());
        w.until("shown", |w| !lock(&w.fake.asked).is_empty());
        assert_eq!(w.fake.asked(), [[folder]]);

        // Closed and opened again, it is as new.
        w.click("Close");
        w.h.state_mut().help = Some(Help::Assistants);
        w.until("looked", |w| w.h.state().connect.here.is_some());
        w.h.run();
        assert!(w.shows("Connect Codex") && !w.shows("damaged"));
    }

    const ALL: [&str; 6] = [
        "usr/bin/claude-desktop",
        "home/me/.local/bin/claude",
        CODEX,
        "usr/share/code/code",
        "home/me/.opencode/bin/opencode",
        "home/me/.pi/agent/bin/pi",
    ];

    /// Also with the longest texts, nothing is cut at the sides.
    #[test]
    fn the_dialog_fits_a_narrow_window_and_large_controls() {
        for (size, scale) in [(vec2(360., 640.), 1.), (vec2(640., 380.), 2.)] {
            let mut w = Window::new(&ALL, size, scale);
            let long = format!("Error: {}", "a long story ".repeat(30));
            w.fake.will([Ok(said(false, "", &long))]);
            w.click("Connect Codex");
            w.fake.will([Ok(said(true, "  Command: /old/refdesk", ""))]);
            w.click("Connect Claude Code");
            w.click("Connect Claude Desktop");
            for name in [
                "Connect Claude Desktop",
                "In Claude, click Install.",
                "Show file",
                "Claude Code already has another Refdesk. Replace it?",
                "Keep",
                "Connect Codex",
                "Error: a long story",
                "Connect Pi",
                "Copy message",
                "Copy JSON",
            ] {
                let part = w.h.get_by_label_contains(name).rect();
                assert!(
                    part.left() >= 0. && part.right() <= size.x,
                    "{name} at {part} in {size}"
                );
            }
            let line = w.h.get_by_label_contains("Error: a long story").rect();
            assert!(line.height() < 30., "one line: {line}");
        }
    }
}
