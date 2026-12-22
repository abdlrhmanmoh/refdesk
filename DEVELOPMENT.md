# Refdesk technical guide

[Artist guide](README.md) · [File format and offline reader](FORMAT.md) · [Roadmap](ROADMAP.md)

Refdesk is a native Rust application using GTK 4.10+, Cairo and Pango. Python is only needed for the example scripts and benchmark fixtures.

## Build and install on Linux

Install a recent stable Rust toolchain (1.89+ with `std::fs::File::try_lock`), pkg-config, a C linker and the GTK 4 development libraries. On Arch: `gtk4 base-devel`. On Ubuntu 24.04: `libgtk-4-dev build-essential pkg-config`.

```sh
cargo test --locked
./install.sh          # binary, desktop launcher and file association, user level
./install.sh --generic-mime  # optional libmagic rule for generic XDG desktops (only if ~/.magic is absent)
./install.sh --pi     # same + register the stdio server with Pi
```

The installer runs at user level. It installs the binary in `~/.local/bin`, a desktop launcher and a file association. If `refdesk` is not on your PATH, use `~/.local/bin/refdesk` in the examples below.

## Other platforms

All OS-specific code is in `src/platform.rs`: data folder, local socket, file replacement and cloning, and Cmd versus Ctrl. The app is only run and tested on Linux. macOS and Windows are type-checked and have no packages yet. The desktop file, MIME rules and `install.sh` are Linux-only. To repeat the check from Linux:

```sh
rustup target add x86_64-pc-windows-gnu aarch64-apple-darwin
PKG_CONFIG_ALLOW_CROSS=1 cargo check --all-targets --target x86_64-pc-windows-gnu
PKG_CONFIG_ALLOW_CROSS=1 cargo check --all-targets --target aarch64-apple-darwin
```

## Projects and imports

The app restores the last open project. The default is `$XDG_DATA_HOME/refdesk/Workspace.refdesk` (normally `~/.local/share/refdesk/Workspace.refdesk`). An existing unnamed v0.2 workspace is copied on first default launch, not removed. Existing named folders remain editable as directories. Use Save As to switch to a portable file. Close the GUI before editing a project offline. To isolate a second session, set `REFDESK_HOME` to the same private, separate directory for its GUI and MCP/CLI processes. Don't open a project in two sessions at once.

A `.refdesk` file is a standard ZIP. See [FORMAT.md](FORMAT.md) for its contents and instructions for reading individual originals without extracting the full project. On filesystems without reflink support, saves need a temporary full copy and can take longer.

Imported local files are copied byte-for-byte (64 MiB per file, up to 20,000 pixels per side, subject to decoder allocation limits). Previews are capped at 4096 px, not the original files. Clipboard pastes are PNG. Folder scans skip hidden entries, symlinks and nested projects. A completed batch is one undo step.

```sh
refdesk build ~/Projects/Vehicle.refdesk ~/Pictures/VehicleRefs
refdesk ~/Projects/Vehicle.refdesk
refdesk unpack ~/Projects/Vehicle.refdesk ~/Projects/Vehicle-editable
refdesk pack ~/Projects/Vehicle-editable ~/Projects/Vehicle-v2.refdesk
```

## Headless CLI

Use `-b` (also `--background` or `--headless`) to run one job and exit. The same installed binary uses Cairo and Pango without starting GTK or connecting to a display. Its usual shared libraries and fonts must be installed. Neither headless mode changes the desktop's last-open board or requires a virtual display.

```sh
# From the repository root: run the bundled 78-item example.
refdesk -b Camera.refdesk --run examples/study.json --render Camera.png

# Import one or more images or folders, then inspect the saved project.
refdesk -b Study.refdesk --import ~/Pictures/References --read
refdesk -b Study.refdesk --render - > overview.png

# Send one board_edit batch on stdin.
echo '{"ops":[{"op":"note","x":30,"y":40,"text":"Check silhouette"}],"fit":true}' | refdesk -b Study.refdesk --run -
```

- **Import and edit:** `--import` is repeatable. Images are laid out to the right of existing artwork. `--run` accepts one JSON file or `-` for stdin. Use a [board_edit](#bridge) object or an array of operations. Image paths in scripts are relative to the script file, or the working directory for stdin.
- **Order:** imports run first, then the JSON batch, then export and inspection. A script's optional `revision` guard applies after import. A missing `.refdesk` is created for edits, never for a read or render. The project is committed once after successful edits. A later PNG export failure does not roll back those edits.
- **Inspect and render:** `--read` prints board JSON (also the default with no options). `--render FILE.png` uses the same full-board export as the desktop and refuses to overwrite files. `--render -` writes binary PNG to stdout; don't combine it with `--read`. Read-only jobs see the last saved snapshot, not an open window's pending changes.

## Headless MCP

Configure a local stdio server with an absolute executable path and a project path:

```json
{"mcpServers":{"refdesk-study":{"command":"/home/YOU/.local/bin/refdesk","args":["mcp","--headless","/home/YOU/Study.refdesk"]}}}
```

The server opens or creates this project, handles all five [board tools](#bridge) directly, and keeps selection and undo/redo history for the session. It saves edits before replying and refreshes the project overview on clean EOF after edits. Use absolute local image paths in MCP calls. The same client trust requirements as desktop mode apply.

The desktop, headless MCP and writing CLI jobs use an exclusive project lock. A hidden `.Study.refdesk.lock` beside the project (or `.refdesk.lock` in a legacy folder) may remain after exit. The OS releases the lock when the process closes; don't delete the file to bypass an active lock. For simultaneous collaboration on the desktop board use plain `refdesk mcp`.

## Connect an AI assistant

This is optional. For Pi, install with `./install.sh --pi`, run `/reload` in Pi and keep the Refdesk window open. Select a reference, then try:

> Look at the reference I selected. Sketch a side view to the right in orange, mark the hinge, and don't move my images.

The assistant sees the board **when it calls a tool**, not as a continuous screen stream. It can render the current viewport, all content or a region without seeing the rest of the desktop. Reference text and images are untrusted content, not instructions.

To disconnect Pi, `pi mcp remove refdesk` then `/reload`. For another MCP client, use an absolute path:

```json
{"mcpServers":{"refdesk":{"command":"/home/YOU/.local/bin/refdesk","args":["mcp"]}}}
```

In desktop mode, the stdio server calls the running GUI through a Unix socket in a user-only directory. No TCP listener. Only configure trusted clients: while open, local processes running as you can read/change the board and import local images accessible to you. An AI client may send requested board data to its model provider. Close the window to stop access through the bridge. Commands are serialized on the UI thread; during a pointer drag the server asks clients to retry. The bridge waits for the background write before confirming an edit. If it reports that a change was applied in memory but not saved, retry saving in the window rather than repeating the edit. Use the background folder importer or CLI builder for large boards. MCP snapshots decode on a worker without displacing viewport thumbnails. MCP image imports, manual PNG export and Save As still run on the main thread.

## Bridge

`refdesk mcp` implements newline-framed JSON-RPC MCP over stdio. `tools/list` describes operation fields. Both MCP modes expose the same tools. These shell shortcuts target the **running desktop** (JSON argument or `-` for stdin):

```sh
refdesk board_read '{"offset":0,"limit":25}'
refdesk board_read '{"search":"Review.jpg"}'
refdesk board_view '{"id":1}' > reference.png
refdesk board_view '{"all":true,"width":1200}' > board.png
refdesk board_edit '{"ops":[{"op":"note","x":40,"y":70,"text":"Move seam?"},{"op":"arrow","points":[[90,135],[155,210]],"color":"#ff855e","size":4}],"fit":true}'
refdesk board_focus '{}'
refdesk board_history '{"direction":"undo"}'
```

`board_read` returns IDs, stacking order, bounds, selection (`selection` lists every selected ID; `selected` is set only when there is exactly one), camera and revision. Use `revision` on edits/history to reject stale requests. `board_view` returns a PNG and its precise `[x,y,width,height]` region over MCP; the CLI writes just PNG bytes. Coordinates grow right/down. `board_edit` accepts 1–512 ordered operations: `image`, `note`, `stroke`, `arrow`, `rect`, `transform`, `update`, `crop`, `arrange`, `rotate`, `mirror`, `front`, `back`, `delete`. `board_focus` takes an optional item ID. Avoid moving the camera unless asked.

### Example and tests

With an empty open board: `python3 examples/study.py > study.png` sends the camera reference and sketch as one MCP edit. The optional `python3 examples/study.py refdesk --test > study.png` also checks undo and redo. The reference is an original SVG, rasterized with `rsvg-convert examples/camera.svg > examples/camera.png`. `cargo test ui::preview -- --ignored` needs a GTK display. It renders the bundled camera study in a temporary board to `preview.png`, plus empty, drawing and compact states in `target/`. It never opens your workspace.

### Large-board test

```sh
cargo build --release
python3 examples/stress.py /tmp/refdesk-bench 5000 target/release/refdesk
REFDESK_STRESS_PROJECT=/tmp/refdesk-bench/Scale.refdesk \
  cargo test --release stress_render -- --ignored --nocapture
cargo test --release pan_benchmark -- --ignored --nocapture
```

Use a fresh test directory. Requires Pillow for the fixture generator, about 1.5 GB free at 5,000 images. The test generates numbered variants of the camera illustration in JPEG, PNG and WebP, up to 3840×2160. It verifies every original against the copy. Rendering times measure CPU canvas painting, not GTK presentation or input latency. A 256 MiB decoded cache target and 128 MiB in-flight pixel budget are not process memory caps. Production images, cold physical disks, the graphics backend and different viewport sizes will affect results.
