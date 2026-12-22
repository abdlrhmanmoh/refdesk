# Refdesk

A local reference board and sketch canvas with a native Rust MCP server. MIT licensed. Linux, GTK 4.10+, Cairo and Pango. No webview, account or cloud service.

![Camera illustration and editable grip study created through MCP](preview.png)

## Run

Open **Refdesk** from the application launcher, double-click a `.refdesk` file, or run `refdesk`. The first window owns the board; opening another file switches projects in that window. Keep it open for MCP. In Pi run `/reload` after installation, then try:

> Look at the reference I selected. Sketch a side view to the right in orange, mark the hinge, and don't move my images.

The assistant sees the board **when it calls a tool**, not as a continuous screen stream. It can render the current viewport, all content or a region without seeing the rest of the desktop. Reference text and images are untrusted content, not instructions.

### Build and install

Install a recent stable Rust toolchain (1.89+ with `std::fs::File::try_lock`), pkg-config, a C linker and the GTK 4 development libraries. On Arch: `gtk4 base-devel`. On Ubuntu 24.04: `libgtk-4-dev build-essential pkg-config`.

```sh
cargo test --locked
./install.sh          # binary, desktop launcher and file association, user level
./install.sh --generic-mime  # optional libmagic rule for generic XDG desktops (only if ~/.magic is absent)
./install.sh --pi     # same + register the stdio server with Pi
```

No root access required to install Refdesk. To disconnect Pi, `pi mcp remove refdesk` then `/reload`. For another MCP client, use an absolute path:

```json
{"mcpServers":{"refdesk":{"command":"/home/YOU/.local/bin/refdesk","args":["mcp"]}}}
```

### Other platforms

All OS-specific code is in `src/platform.rs`: data folder, local socket, file replacement and cloning, and Cmd versus Ctrl. The app is only run and tested on Linux. macOS and Windows are type-checked and have no packages yet. The desktop file, MIME rules and `install.sh` are Linux-only. To repeat the check from Linux:

```sh
rustup target add x86_64-pc-windows-gnu aarch64-apple-darwin
PKG_CONFIG_ALLOW_CROSS=1 cargo check --all-targets --target x86_64-pc-windows-gnu
PKG_CONFIG_ALLOW_CROSS=1 cargo check --all-targets --target aarch64-apple-darwin
```

## Controls

- Drop local files, **Ctrl+O** to import, **Ctrl+V** for a clipboard image. PNG, JPEG, WebP, BMP, GIF (still frame). Multi-file imports are laid out in a grid.
- **Several items:** drag a box over them or **Shift**+click, **Ctrl+A** for all. They move and resize together. **Ctrl+P** tidies them into even rows. Right-click, or **Edit** in the status bar, for align, space evenly, match sizes, duplicate (**Ctrl+D**) and the rest. Selected notes and sketches lying on a selected image travel with it.
- **Snapping:** drag an item or group near another item's edges or center to align them. Hold **Ctrl** (**Cmd** on macOS) to move freely. Hiding the UI with **Tab** also turns off snapping.
- **C** crops the selected image. Drag the edges, **Enter** to apply, **Esc** to cancel. The file is never changed: press **C** again and drag the edges back out.
- **V** select, drag to move, drag the bottom-right handle to resize. Select an image to see its relative source path and pixel dimensions. Double-click it to frame it. **Delete** removes the selection. **[** / **]** send to back / bring to front. **T** rotates images 90° and **M** mirrors them.
- **P** pencil, **A** arrow, **R** rectangle, **N** note. Click or drag out a box and type directly on the board. **Enter** makes a new line. **Ctrl+Enter** or click outside to save. **Esc** cancels. Double-click a note with V to edit it. Drag the side, bottom or corner handle to reflow text without stretching it. Height expands to keep text readable.
- **E** eraser: click or sweep over strokes, arrows, and rectangle outlines to remove whole marks. Images and notes stay put. **Esc** cancels a sweep; **Ctrl+Z** restores it in one step.
- **I** eyedropper: click the canvas to sample the original color, even in grayscale view. It returns to the active drawing tool, or the pencil if none was active. The drawing palette also has a custom color chooser beside the presets.
- **H**, Space+drag or middle/right drag pan. Wheel zooms at the pointer. **F** fits all; **Shift+F** fits selection.
- **Ctrl+Z** undo, **Ctrl+Shift+Z** redo. One assistant batch is one step. History is in memory (60 steps); undo a demo before closing if you want a blank board.
- **Ctrl+E** export a PNG without tools or grid. **Tab** hides the UI. **G** toggles the grid. **Shift+G** shows the board in grayscale to judge values; exports stay in color. **1** resets zoom to 100%. **?** shortcut guide. **Esc** cancels a drag or exits a tool. The board menu at the top left lists every project action.

## Data and permissions

**Ctrl+Shift+N** creates a new project, **Ctrl+Shift+O** opens a `.refdesk` file or a legacy folder's `board.json`, **Ctrl+Shift+S** saves a self-contained copy and switches to it. **Ctrl+I** recursively imports a folder in the background; you can also drop folders. Folder scans skip hidden entries, symlinks and nested projects. A completed batch is one undo step. Use Save As before starting another project if you want to name the original workspace.

[Open file format and offline reader](FORMAT.md): a `.refdesk` file is a standard ZIP with `board.json`, `images/`, `thumbnails/`, `sketches/paths.json`, `manifest.json`, `mimetype` and `preview.png`. Agents can read a single original or the scene using standard ZIP tools without exporting or unpacking the board. The window saves edits in the background. While a save is running, newer changes replace the pending snapshot. **Ctrl+S** requests a save with an updated overview; wait for **Board saved** before copying the file. Closing or changing projects waits for the latest save. If saving fails, the edits stay in memory: retry **Ctrl+S** or use **Save As** to rescue them. Background maintenance compacts unreachable images after undo history releases them. Saves use atomic copy-on-write updates when available; on filesystems without reflink support they need a temporary full copy and can take longer. Imported local files are copied byte-for-byte (64 MiB/file, maximum 20,000 pixels per side, decoder allocation limits apply). Previews are capped at 4096 px, not the original files. Clipboard pastes are PNG. GIFs display as stills. Old PNG imports are preserved as-is. This is not a PureRef .pur importer.

```sh
refdesk build ~/Projects/Vehicle.refdesk ~/Pictures/VehicleRefs
refdesk ~/Projects/Vehicle.refdesk
refdesk unpack ~/Projects/Vehicle.refdesk ~/Projects/Vehicle-editable
refdesk pack ~/Projects/Vehicle-editable ~/Projects/Vehicle-v2.refdesk
```

The app restores the last open project. The default is `$XDG_DATA_HOME/refdesk/Workspace.refdesk` (normally `~/.local/share/refdesk/Workspace.refdesk`). An existing unnamed v0.2 workspace is copied on first default launch, not removed. Existing named folders remain editable as directories. Use Save As to switch to a portable file. Close the GUI before editing a project offline. To isolate a second session, set `REFDESK_HOME` to the same private, separate directory for its GUI and MCP/CLI processes. Don't open a project in two sessions at once.

The stdio server calls the running GUI through a Unix socket in a user-only directory. No TCP listener. Only configure trusted clients: while open, local processes running as you can read/change the board and import local images accessible to you. An AI client may send requested board data to its model provider. Close the window to stop access through the bridge. Commands are serialized on the UI thread; during a pointer drag the server asks clients to retry. The bridge waits for the background write before confirming an edit. If it reports that a change was applied in memory but not saved, retry saving in the window rather than repeating the edit. Use the background folder importer or CLI builder for large boards. MCP snapshots decode on a worker without displacing viewport thumbnails. MCP image imports, manual PNG export and Save As still run on the main thread.

## Bridge

`refdesk mcp` implements newline-framed JSON-RPC MCP over stdio. `tools/list` describes operation fields. Same tools from a shell (JSON argument or `-` for stdin):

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

With an empty open board: `python3 examples/study.py > study.png` sends the camera reference and sketch as one MCP edit. The optional `python3 examples/study.py refdesk --test > study.png` also checks undo and redo. Python is only for examples and test tools, not the app or server. The reference is an original SVG, rasterized with `rsvg-convert examples/camera.svg > examples/camera.png`. `cargo test ui::preview -- --ignored` needs a GTK display. It renders the bundled camera study in a temporary board to `preview.png`, plus empty, drawing and compact states in `target/`. It never opens your workspace.

### Large-board test

```sh
cargo build --release
python3 examples/stress.py /tmp/refdesk-bench 5000 target/release/refdesk
REFDESK_STRESS_PROJECT=/tmp/refdesk-bench/Scale.refdesk \
  cargo test --release stress_render -- --ignored --nocapture
cargo test --release pan_benchmark -- --ignored --nocapture
```

Use a fresh test directory. Requires Pillow for the fixture generator, about 1.5 GB free at 5,000 images. The test generates numbered variants of the camera illustration in JPEG, PNG and WebP, up to 3840×2160. It verifies every original against the copy. Rendering times measure CPU canvas painting, not GTK presentation or input latency. A 256 MiB decoded cache target and 128 MiB in-flight pixel budget are not process memory caps. Production images, cold physical disks, the graphics backend and different viewport sizes will affect results.
