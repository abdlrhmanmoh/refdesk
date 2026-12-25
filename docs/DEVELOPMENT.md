# Refdesk technical guide

[Start](../README.md) · [Connecting an AI](AI.md) · [Architecture](ARCHITECTURE.md) · [File format and offline reader](FORMAT.md) · [Roadmap](ROADMAP.md) · [Status](STATUS.md)

Refdesk is a Rust workspace using egui and wgpu. [ARCHITECTURE.md](ARCHITECTURE.md) lists the crates, and [STATUS.md](STATUS.md) says what is known to be wrong or missing. Python is only needed for the packaging scripts.

Versions up to December 2026 used GTK. The last of them is at the tag `gtk-final`.

## Build and test

You need Rust 1.95 or newer and a C compiler (PureRef reading builds SQLite from source). On Arch: `base-devel`. On Ubuntu 24.04: `build-essential`. To run the window you also need a graphics driver with Vulkan or OpenGL.

```sh
cargo build --release --locked        # target/release/refdesk
cargo test --locked --workspace       # plain `cargo test` only tests the app crate
cargo xtask layers                    # crate tiers
rustup target add wasm32-unknown-unknown
cargo xtask wasm                      # crates that must keep compiling for the web, and running in a page
```

`cargo xtask ci` runs both xtask checks. The canvas pixel tests render offscreen; without a graphics adapter they print `skipped` and pass. CI installs a software Vulkan driver on Linux for that reason.

Some tests damage files of every kind that Refdesk opens, in the same way each time. To try more, name how many seeds, or which: `REFDESK_FUZZ=50..100 cargo test --locked --workspace damaged`. A failure says its seed and round. The helper is `crates/refdesk-core/tests/hostile_input`.

CI also runs these, and any warning fails it:

```sh
cargo fmt --check
cargo clippy --locked --workspace --all-targets -- -D warnings
```

```sh
cargo run --release -p refdesk-canvas --example bench   # offscreen frame costs
```

The web version is built and tested separately, with Trunk and Playwright. See [apps/refdesk-web](../apps/refdesk-web/README.md).

### On Windows

Install [MSYS2](https://www.msys2.org/), open **MSYS2 UCRT64** and run `pacman -Syu`. If it closes, open it again and repeat. Then, with your username for `YOU`:

```sh
pacman -S --needed mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-rust
cd "/c/Users/YOU/refdesk"
cargo build --release --locked
./target/release/refdesk.exe
```

If `refdesk.exe` misses a DLL outside UCRT64, add `C:\msys64\ucrt64\bin` to your user `Path`. The downloads don't need any of this.

### On macOS

Untested. `cargo build --release --locked` is the expected way; the [manual CI job](../.github/workflows/ci.yml) runs the tests there.

## Install from source on Linux

```sh
packaging/install.sh                  # binary, desktop launcher and file association, user level
packaging/install.sh --generic-mime   # optional libmagic rule for generic XDG desktops (only if ~/.magic is absent)
```

The installer puts the binary in `~/.local/bin`, over an older Refdesk installed the same way. If `refdesk` is not on your PATH, use `~/.local/bin/refdesk` in the examples below.

## Downloads

`python3 packaging/build.py` makes all five side by side and puts them in `target/dist` with their checksums: the AppImage, the `.deb`, the `.rpm`, and the portable ZIP and installer for Windows. Each also has a script of its own: `packaging/appimage/build.py`, `packages/build.py` and `windows/build.py`.

On any other x86-64 Linux, run this instead. It needs neither Docker nor root, only Rust from rustup and user namespaces with `newuidmap`:

```sh
packaging/local.sh
```

The first run sets up an Ubuntu 24.04 in `target/ubuntu` (about 5 GB with the build) and takes some minutes. After that a change to the code takes about a minute on a fast computer. `cargo clean` cannot remove it; `packaging/local.sh --reset` does.

Build on **Ubuntu 24.04 x86-64** with stable Rust. This sets the glibc baseline (2.39); building on a newer host can silently raise it. The program for Windows is compiled there too, with mingw-w64, and uses only DLLs that Windows has.

```sh
sudo apt install build-essential curl ca-certificates python3 desktop-file-utils squashfs-tools \
  dpkg-dev rpm mingw-w64 nsis libxkbcommon0 libxkbcommon-x11-0 libxcursor1 libxi6 \
  libwayland-client0 libwayland-egl1
rustup target add x86_64-pc-windows-gnu
python3 packaging/build.py
```

Test them on clean systems. `test.sh` installs a package with the system's own package manager, checks the command line, headless MCP and the window on X11 and Wayland, and removes it again. `smoke.py` does the same on Windows, and also updates Refdesk and tries to do so while it is open.

```sh
docker run --rm -v "$PWD:/refdesk:ro" fedora:latest \
  bash -c 'bash /refdesk/packaging/packages/test.sh /refdesk/target/dist/*.rpm'
```

```powershell
python packaging/windows/smoke.py Refdesk-0.4.0-windows-x64-setup.exe
```

Under Wine the installer and the window work, but saving over an open board and live MCP do not, so `smoke.py` needs a real Windows.

- **`.deb` and `.rpm`** use the libraries of the system. winit and wgpu load some while they run, which no packaging tool can see; they are listed in `packaging/linux.py`.
- **AppImage:** the build adds a [versioned Type 2 runtime](https://github.com/AppImage/type2-runtime/releases/tag/20251108) after checking its SHA-256, and bundles the libraries in that list with what they need. The host supplies glibc, the GCC and C++ runtimes, Fontconfig, FreeType, the core X11 libraries and graphics drivers. It installs no file associations.
- **Windows installer:** `packaging/windows/installer.nsi`, for the current user, in `%LOCALAPPDATA%\Programs\Refdesk`. `/S` installs silently and returns 2 if Refdesk is open, which includes an AI app that is connected to it. Boards and settings are in `%LOCALAPPDATA%\refdesk` and are not touched.
- **No console window:** Refdesk is one program for the window, the command line and MCP. `crates/refdesk/refdesk.exe.manifest` tells Windows 11 24H2 and newer not to open a console for it; older versions may show one for a moment, though none was seen on Windows 10.
- **Licence texts** of the Rust crates, the standard library and the fonts are in every download, and the build stops when one is missing. `python3 packaging/licenses.py` checks that without building. A crate that is published without its text needs an entry there.

**Actions → Downloads → Run workflow** builds and tests all of them on GitHub. Nothing is signed yet.

### Versions

**Every build that is given to anyone has a version of its own**, also between two people. Without that nobody can tell what a report is about.

A version is for something a person notices, or for a fix that cannot wait. Smaller changes are collected for the next one.

1. Raise `version` in `Cargo.toml` (0.4.1, 0.4.2, ...; the middle number when boards or settings change so that an older Refdesk cannot use them) and say in `CHANGELOG.md` what changed for the person, in their words.
2. Commit, then run `packaging/release.sh`. It tests, builds all downloads on your computer, tags the version and publishes it on GitHub as a pre-release with those notes.

**GitHub builds nothing by itself.** The repository is private, so its minutes are limited, and Windows counts double. Before a version goes to many people, run `gh workflow run CI` and `gh workflow run Downloads` once: they test on real Windows and on clean Linux systems.

**About Refdesk** and `refdesk --version` also show the commit, which tells builds between two versions apart.

## Other platforms

CI runs the tests on Linux and Windows; macOS is a manual job.

**Always on top** is only in the menu where a window may do that by itself, which is not so on Wayland.

 Windows and macOS desktop behavior needs hands-on verification.

## Projects and imports

A board is a `.refdesk` file or a folder with `board.json` and `images/`. With no path, the window opens the last board, or `Workspace.refdesk` in the data directory if there is none: `$XDG_DATA_HOME/refdesk` or `~/.local/share/refdesk` on Linux, `%LOCALAPPDATA%\refdesk` on Windows, `~/Library/Application Support/refdesk` on macOS. `REFDESK_HOME` replaces that directory, which also moves the socket used by `refdesk mcp`. Set it to the same private directory for the window and its clients.

Only one process can edit a board at a time. The window, `mcp --headless` and `-b` jobs that edit take a [lock](FORMAT.md#locking) and fail at once if someone else has it. Jobs that only read work beside them and see the last save. The lock files are those of the GTK versions.

Imported originals are stored byte for byte. Pictures: PNG, JPEG, WebP, BMP and GIF, up to 64 MB and 20,000 pixels per side. SVG, TIFF and icons are converted. Each page of a PDF (up to 1 GB) becomes a PNG or JPEG of 2,000 pixels on the longer side. Video and 3D files (up to 256 MB) and ZIPs of pictures or a model are accepted. A folder dropped on the window, or chosen with **Add folder…**, adds the pictures in it and its subfolders; a board folder dropped on its own is opened. `--import` takes files only.

PDFs are drawn by [hayro](https://github.com/LaurenzV/hayro) in a second process, `refdesk pdf-pages PAGES`, that reads the file from its standard input (`crates/refdesk/src/drawing.rs` and `pdf.rs`). It ends itself when a page takes over 30 seconds or drawing takes over 1.5 GB; that page is left out and another process goes on after it. Up to 200 pages are added at once. The window asks which when there are more than 40, the command line takes all, and an AI can only add PDFs of up to 40. SVGs go the same way with `refdesk svg-picture`, one process for each, which takes about 10 ms, or 40 ms for one with text. Compressed SVGs (`.svgz`) are refused.

```sh
refdesk build Vehicle.refdesk VehicleRefs    # a new board from the files directly inside a folder
refdesk Vehicle.refdesk                      # open it
refdesk unpack Vehicle.refdesk Vehicle-editable
refdesk pack Vehicle-editable Vehicle-v2.refdesk
```

`build` skips subfolders and fails on any file it can't import. `build`, `pack` and `unpack` don't overwrite.

The window saves after every edit, on a thread of its own, and opens, converts and imports on others (`crates/refdesk/src/ui/jobs.rs`). A `board_edit`, `board_add_image` or `board_history` call in the window answers once its save is on disk; if that failed, the change is still on the board and the answer has `"saved": false`. Where the file system cannot clone files (ext4, NTFS), a save of a packed board copies all its pictures, so the next automatic one then pauses for 1 to 10 seconds and covers every change made meanwhile; Ctrl+S, closing, leaving and those three calls end the pause. An AI that makes many edits in a row therefore still costs a copy each: put them in one `board_edit`. The first change after opening and then one every 5 minutes at most also keeps the board as it was before. These earlier versions and the draft of a note that is being typed are in `versions/` in the data folder, by the path of the board, so a board that is moved or renamed begins a new list.

## Headless CLI

Use `-b` (also `--background` or `--headless`) to run one job and exit. It needs no display.

```sh
# From the repository root: the bundled 78-item example.
refdesk -b Camera.refdesk --run examples/study.json --render Camera.png

refdesk -b Study.refdesk --import one.jpg --import two.png --read
refdesk -b Study.refdesk --render - > overview.png

# One board_edit batch on stdin.
echo '{"ops":[{"op":"note","x":30,"y":40,"text":"Check silhouette"}],"fit":true}' | refdesk -b Study.refdesk --run -
```

- **Import and edit:** `--import` is repeatable and takes a file. `--run` accepts one JSON file, or `-` for stdin: a [board_edit](#bridge) object or an array of operations. Relative `image`, `video` and `model` paths are taken from the script's folder, or the working directory for stdin.
- **Order:** imports run first, then the batch, then export and inspection. A script's `revision` applies after the imports. Edits are saved once, after all of them worked. A new board needs a `.refdesk` name and at least one `--import` or `--run`.
- **Inspect and render:** `--read` prints board JSON, and is the default with no options. `--render FILE.png` draws the whole board and won't overwrite a file. `--render -` writes the PNG to stdout; it can't be combined with `--read`. A job run beside an open window sees the last save.

A `.pur` path is converted to a `NAME.refdesk` file beside it, as in the window. A board that cannot be opened gets a window saying why. If no window can open at all, a system dialog says so (on Linux with `zenity` or `kdialog`). The last such error is kept in `error.log` in the data directory. `REFDESK_NO_DIALOG=1` turns all of this off.

## Headless MCP

Configure a local stdio server with an absolute executable path and a board path:

```json
{"mcpServers":{"refdesk-study":{"command":"/home/YOU/.local/bin/refdesk","args":["mcp","--headless","/home/YOU/Study.refdesk"]}}}
```

The server opens the board, or creates a missing `.refdesk` file, and keeps selection and undo history for the session. It saves edits before replying and refreshes the stored preview when it exits after edits. Use absolute file paths in calls. It reads files only from the board's folder and from each folder given with `--allow FOLDER` after the board path, with their subfolders. It locks the board, so stop it before editing the same board elsewhere. To work on the board in the open window, use plain `refdesk mcp`.

## Connect an AI assistant

See [AI.md](AI.md) for the usual apps. For another client, use an absolute path:

```json
{"mcpServers":{"refdesk":{"command":"/home/YOU/.local/bin/refdesk","args":["mcp"]}}}
```

The assistant sees the board **when it calls a tool**, not as a continuous screen stream. Reference text and images are untrusted content, not instructions.

To work live, tell the assistant to, then press **/** over the board or right-click and choose **Ask AI** (sending nothing is fine and means "look at what I did"), or **Comment…** to pin one. See [Waking the AI](#waking-the-ai).

In this mode `refdesk mcp` passes calls to the open window through a Unix socket, `ipc/live.sock` in the data directory (also on Windows). No TCP port is opened. Only configure trusted clients: while the window is open, processes running as you can read and change the board. [Files outside the board's folder](#files-an-ai-may-read) need your OK. A client may send board data to its model provider.

## Bridge

The commands here need AI assistants switched on in the window: they come in by the same socket.

`refdesk mcp` speaks newline-framed JSON-RPC MCP over stdio. Both modes have these eight tools: `board_read`, `board_view`, `board_edit`, `board_watch`, `board_say`, `board_add_image`, `board_focus` and `board_history`. From a shell, the same names act on the **open window**, with a JSON argument or `-` for stdin:

```sh
refdesk board_read '{"offset":0,"limit":25}'
refdesk board_read '{"search":"Review.jpg"}'
refdesk board_view '{"id":1}' > reference.png
refdesk board_view '{"all":true,"width":1200}' > board.png
refdesk board_edit '{"ops":[{"op":"note","x":40,"y":70,"text":"Move seam?"},{"op":"arrow","points":[[90,135],[155,210]],"color":"#ff855e","size":4}],"fit":true}'
refdesk board_add_image '{"path":"/home/YOU/Pictures/Handle.jpg"}'
refdesk board_focus '{}'
refdesk board_history '{"direction":"undo"}'
```

- `board_read` returns items back to front with their IDs and bounds, the selection (`selected` is set only when there is exactly one), camera, revision, open comments and saved `views` and `groups`. `limit` defaults to 200, at most 500; 0 gives the summary alone. A freehand line has `point_count` in place of `points`; read it by `ids` for the points. Fields a [newer version](FORMAT.md#damaged-and-newer-boards) wrote are likewise only named, in `newer_fields`, and shown in full by `ids`; no tool can write them. Items of kinds this build does not know are left out of the list and of `total` and counted in `from_newer_refdesk`. With `ids`, `limit` is ignored.
- `board_view` returns a PNG and the `[x,y,width,height]` region it covers; the CLI writes only the PNG. Pass `id` (one picture), `ids`, `all` or `region`, or nothing for the current view.
- `board_edit` accepts 1–512 operations: `image`, `video`, `model`, `note`, `stroke`, `arrow`, `rect`, `ellipse`, `transform`, `update`, `crop`, `arrange`, `rotate`, `mirror`, `front`, `back`, `delete`, `group`, `ungroup`, `comment`, `reply`. A batch is one undo step, except that comments are not part of undo.
- `board_focus` takes at most one of `id`, `view` (exact name), `group` (path, including subgroups) or `region`; with none it fits the board. Only a group is also selected: otherwise the selection is the person's. Alt+Left takes them back to where they were. Avoid moving the camera unless asked.
- `board_history` undoes or redoes the calling AI's own changes only. See [Undo](#undo).
- Pass the `revision` from `board_read` to reject stale edits.

Coordinates grow right and down.

### What the person sees

`crates/refdesk/src/company.rs` keeps who called, whether it is waiting in `board_watch` or working, what it said and what it changed; `ui/assistants.rs`, `ui/chat.rs` and `ui/comments.rs` show it. The conversation has the last 100 messages and the last 100 changes. Of more than four changes in a row it shows the latest three, and the others on a click. An AI counts as working until 15 s after its last call, 1 minute if its wait was just answered with a message, or 10 minutes once it has come for one, until it waits for the next. The bar at the bottom says what waits and for whom, then “Sent to X” until that AI has shown that it arrived (see [Waking the AI](#waking-the-ai)), which a short “X has your message” tells. With 10 messages waiting, the box takes no more. From its first call on, `refdesk mcp` holds a connection (`here`) that says its app is open; up to 128 of them, which take no room from the 64 calls at once. It also tells the name of the folder it was started in (`crates/refdesk/src/folder.rs`), unless that is the home folder or one of the system, of settings or of a program. The window calls an AI by app and folder, "Claude Code · website", and the later of two that are alike "Claude Code · website 2". It keeps that name, and one of six colors, while its app is open; only with more than six do two have the same color. They are only for the window: the file and other AIs get the name of the app as given, and nobody gets the path. The person talks to one AI at a time (`Company::focus`): the one they chose, replied to or wrote to last, until its app is closed. The list has that one and those they have written to first, and more than three others once asked for. **Several windows** can be open, each on a board of its own. Each also listens on `ipc/window-PID-N.sock` (`crates/refdesk/src/others.rs`), which only takes three wishes: come forward if you have this board, read the settings again, and let go of the socket for AIs. That is how a second start on an open board finds its window, how the switch for AIs holds in all of them, and how `live.sock` moves to another window.

**AI is off until the person switches it on** under **Settings…**, which writes `"ai": true` to `settings.json` in the data directory. While it is off the window has no socket for them and shows nothing about AIs, not even comments on the board, which stay in the file. Switching it off ends all waits and questions and forgets what was allowed. `refdesk mcp` then tells the AI why, and so do the `refdesk board_*` commands, which use the same socket. `mcp --headless` only refuses after a clear no: starting it is a choice already.

`refdesk mcp` does not open the window when a call finds none, on purpose: closing the window is how a person ends access.

### Files an AI may read

While a message or comment of the person waits, the answers of all other calls have it as `person_wrote`. It stays there until the AI takes it with `board_read` or `board_watch`, because many apps run several calls in a program and drop answers. A message is for the AI that the box names, a new comment for the one that the person talks to, and an answer under a comment for the AI that wrote there last, as long as its app holds the connection that says it is open; anything else is for the first such AI that was told of it this way.

A `board_add_image` or `board_edit` that names a file in the board's own folder (for a packed board, the folder the file is in, with its subfolders) just works, and so does a picture sent as `data` or `svg`. So does any other file on this computer, unless the person wants to be asked: **Ask me about files outside the board's folder** in the dialog **AI assistants…**, kept as `"ask_files": true` in `settings.json`. A file on a Windows share is always asked about. AI apps have rules of their own for what their AI may read; but one that keeps its AI in a sandbox does not know that Refdesk can read for it, and that is what the switch is for. When Refdesk asks, it asks once per folder: allow the folder, only these files, or no. The dialog **AI assistants…** in the board menu lists what is allowed and takes it back. This includes `refdesk board_*` from a shell. What they allow is kept in memory until the window closes or opens another board.

- `..` and links are resolved first, and the question shows where the file really is. The file that was decided on is the one that is opened, also if a link is put in its place meanwhile.
- The files a `.gltf` model is made of are asked about too, once the model itself may be read.
- A question waits 50 s, as common AI apps give up on a call after a minute. If the client sends a progress token, it is told every 15 s that the call still runs, and the question waits 5 minutes. Then the call fails and says that the person has not answered. The question stays, behind those that a call waits for, until the same is asked again or the board is left. Allowing it then leaves the AI a message to try again, if its app is still open. Other calls go on meanwhile. After a no, the same AI is not asked about again for that folder for 5 s.
- A refusal does not say whether the file exists.
- Jobs with `-b` are the person's own and read what the person can.

### Undo

The person and each AI have their own history of 100 steps. Ctrl+Z takes back the person's last change, never an AI's; `board_history` takes back the caller's, never the person's or another AI's. **Undo AI** in the window takes back the latest change by any AI, and the **Undo** beside a change in the conversation just that one (`Board::undo_step`); that is then the person's change, so Ctrl+Z brings it back.

AIs are told apart by their session, so a client that reconnects starts an empty history (only the person can still take back its earlier changes). Of all AIs together 800 steps are kept, and over that the oldest go first of those whose app is closed, then of the others. Shell calls such as `refdesk board_history` share one history of their own. Headless MCP histories end with the server.

When others have changed the board since, an undo or redo restores what is still as that change left it, item by item, and reports the rest:

- An item changed, deleted or restacked since is left as it is, also when undoing would delete it. An AI's undo leaves locked items.
- A deleted item returns above the items it was above, with its group, and to the saved sets it was in unless the person has saved or removed that set since. An item that goes away leaves saved sets.
- A step of which nothing can be taken back is dropped with a message, so the next undo moves on. One that the person chose in the conversation stays, as it may be possible once a later change is gone.
- What is put back lies near the items it was above, not always in the exact order, if a later change went first or stays.

Comments and the board colour are not part of undo.

Only the person closes a comment (**Mark as done**), as a closed one is out of sight. An AI replies and leaves it open; the operation `done` of earlier versions is refused with those words. Closed ones are listed under the open ones in the pane, to be opened again.

### Waking the AI

The person decides when an AI is called, so that it does not spend their usage on every stroke.

- `board_watch` returns only for a **message** from the window's Ask AI box or a new **comment or reply by the person** (one without an author name). Selecting, moving, drawing, undo and any AI's edits never end it. Calls through the socket, including `refdesk board_edit` from a shell, count as an AI's.
- Each message or comment goes to **one AI only**: a message to the one that the box names while its app is open, anything else to the one that started waiting last. If that one is not waiting it is kept (the window says so) until it, or for anything else the first AI, calls `board_watch` or `board_read`. An AI that goes away while waiting does not take it along. With several apps open the name in the box is a menu. What waits for one AI can be given to another or dropped, by a click on the words that say so.
- What was said to one AI never goes to another by itself. If its app is closed first, or before it called again after it was handed a message, the window says so and asks who gets it. Only if no other app is open is it for the next AI that comes.
- **An answer can get lost.** Some apps give up on a `board_watch` without saying so, and their next call looks like any other. So what ended a wait is said once more, as `message` or `new_comments`, in the answer of the first call that began after it, whichever tool that is; a new `board_watch` then returns at once. The call after that shows that it arrived. What `board_watch` or `board_read` had at once is not repeated, and the next call shows that it arrived. `message_ids`, and `id` in a comment, stay the same in a repeat and are never used for anything else. If the call was cancelled or its connection broke while the answer was on its way, the message waits again for the same AI.
- The answer is small text with no picture: `asked`, `message`, `message_ids`, `here` (the spot on the board where the person wrote it, if they pointed at one), `new_comments`, `selection` (first 50 ids), `revision` and `person_changed`: `added`, `changed` and `deleted` items with `id`, `kind` and `bounds`, newest first, 20 in all, then a count in `more`. `another_board_opened` says the person switched boards. `board_read` carries `message`, `message_ids`, `new_comments` and `person_changed` too.
- `person_changed` is what the person did since this AI's last answer from `board_watch` or `board_read` (for a first `board_watch`, since the window opened). It is kept in memory and ends with the window.
- When the client sends a progress token, as MCP allows, `board_watch` reports progress every 15 s, which keeps many clients from timing out, and waits 1800 s unless `seconds` says less. Without one it waits 50 s by default and 300 s at most. Waiting uses no model tokens; each return does. An empty wait returns `{"asked":false}` and the AI ends its turn. Without a window it returns at once.
- A new call ends a wait older than 10 s on the same stdio connection, as the client may have given up on it. A client that silently abandons a wait gets the next message with its next call.

### Not in the tools yet

The tool list names only what this build does; every word of it is paid for by each AI session, and `cargo test -p refdesk-mcp --test protocol -- --nocapture` prints its size. The `figure`, `pose`, `paint`, `unpaint` and `cutout` operations, `board_view`'s `labels`, `board_add_image`'s `url` and `name`, and the 3D `camera`, `light` and `look` of `update` are left out until they work.

## How the board is drawn

The window uses `refdesk-canvas` (GPU, through wgpu). It decodes pictures on worker threads and streams them into textures within a 512 MiB budget. Exports, headless jobs, MCP pictures and stored previews use `refdesk-render` (CPU). The canvas draws notes as pictures made by `refdesk-render`. The two paths are meant to look the same; see the rules in [ARCHITECTURE.md](ARCHITECTURE.md#rules).

The controls are told to screen readers through AccessKit, which does nothing until one asks. `crates/refdesk/src/ui/names.rs` checks that they have names. The items on the board are not named yet.
