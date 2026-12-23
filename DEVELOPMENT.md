# Refdesk technical guide

[Artist guide](README.md) · [File format and offline reader](FORMAT.md) · [Roadmap](ROADMAP.md)

Refdesk is a native Rust application using GTK 4.10+, Cairo and Pango. GTK draws the board on the GPU where possible. Python is only needed for the example scripts and benchmark fixtures.

## Build and install on Linux

Install a recent stable Rust toolchain (1.89+ with `std::fs::File::try_lock`), pkg-config, a C linker, GTK 4 with its X11 backend and Xlib development files. On Arch: `gtk4 libx11 base-devel`. On Ubuntu 24.04: `libgtk-4-dev libx11-dev build-essential pkg-config`.

```sh
cargo test --locked
./install.sh          # binary, desktop launcher and file association, user level
./install.sh --generic-mime  # optional libmagic rule for generic XDG desktops (only if ~/.magic is absent)
./install.sh --pi     # same + register the stdio server with Pi
```

The installer runs at user level. It installs the binary in `~/.local/bin`, a desktop launcher and a file association. If `refdesk` is not on your PATH, use `~/.local/bin/refdesk` in the examples below.

## Linux AppImage

Build on **Ubuntu 24.04 x86-64** with stable Rust. This sets the supported
glibc baseline (2.39); building on a newer host can silently raise it.

```sh
sudo apt install build-essential pkg-config libgtk-4-dev librsvg2-common \
  dconf-gsettings-backend adwaita-icon-theme shared-mime-info desktop-file-utils \
  squashfs-tools curl ca-certificates python3 xvfb xauth
python3 packaging/appimage/build.py
(cd target/appimage && sha256sum -c *.sha256)
APPIMAGE_EXTRACT_AND_RUN=1 xvfb-run -a python3 packaging/appimage/smoke.py \
  target/appimage/Refdesk-0.3.0-x86_64.AppImage
```

Use the version in `Cargo.toml` in the filename. The build downloads a
[versioned Type 2 runtime](https://github.com/AppImage/type2-runtime/releases/tag/20251108),
checks its SHA-256 and appends the SquashFS payload. GTK, its schemas, the SVG
loader, icons and library notices travel with the app. The host supplies glibc,
the GCC and C++ runtimes, Fontconfig, FreeType, fonts and graphics drivers.
The AppImage does not install file associations or register MCP clients.

The smoke test uses a temporary home and board and checks CLI, stdio MCP and
a live GTK window. Use `--headless-only` without Xvfb; omit
`APPIMAGE_EXTRACT_AND_RUN=1` to test FUSE. The default is X11 with Cairo.
On a Wayland desktop, test the native backend without Xvfb:

```sh
GDK_BACKEND=wayland GSK_RENDERER=ngl python3 packaging/appimage/smoke.py target/appimage/*.AppImage
```

Use `ngl` for the Ubuntu 24.04 build (GTK 4.14), `gl` for GTK 4.18+.
Before publishing, also check the file picker, save/reopen, clipboard,
drag-and-drop and an MCP client on X11 and Wayland.

**Actions → Linux AppImage → Run workflow** builds a test artifact without a
release. Pushing a tag matching `v<version>` also prepares a **draft** with the
AppImage and checksum after the tests pass. Review it and publish manually.

## Other platforms

See [Windows setup](README.md#windows) for the MSYS2 UCRT64 build and
[portable test build](packaging/windows/README.md) for the manual workflow. CI runs the
test suite on Windows and Linux; macOS is manual. Windows and macOS desktop
behavior still needs hands-on verification. The desktop file, MIME rules and
`install.sh` are Linux-only. For an additional type check from Linux:

```sh
rustup target add x86_64-pc-windows-gnu aarch64-apple-darwin
SYSTEM_DEPS_GTK4_WIN32_NO_PKG_CONFIG=1 SYSTEM_DEPS_GTK4_WIN32_LIB=gtk-4 \
  PKG_CONFIG_ALLOW_CROSS=1 cargo check --all-targets --target x86_64-pc-windows-gnu
PKG_CONFIG_ALLOW_CROSS=1 cargo check --all-targets --target aarch64-apple-darwin
```

### Test always on top

`cargo test --locked --bin refdesk pin_window_round_trip -- --ignored` opens a
small test window, uses the menu control and checks the native stacking state
in both directions. Run on Windows or set `GDK_BACKEND=x11` on a desktop
whose window manager supports `_NET_WM_STATE_ABOVE`. Bare Xvfb lacks a
window manager. On Wayland, check the menu guidance and use the compositor's
pin command; Refdesk never changes desktop rules or pins a different window
by issuing a command against global focus.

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

`board_read` returns IDs, stacking order, bounds, selection (`selection` lists every selected ID; `selected` is set only when there is exactly one), camera and revision. Use `revision` on edits/history to reject stale requests. `board_view` returns a PNG and its precise `[x,y,width,height]` region over MCP; the CLI writes just PNG bytes. Coordinates grow right/down. `board_edit` accepts 1–512 ordered operations: `image`, `note`, `stroke`, `arrow`, `rect`, `transform`, `update`, `crop`, `arrange`, `rotate`, `mirror`, `front`, `back`, `delete`. Use `board_read {"limit":0}` to list saved `views` and explicit `groups` without returning individual items. `board_focus` takes **one** of `id`, `view` (exact name) or `group` (path, including descendants), or no target to fit the board. It also accepts a revision guard. Avoid moving the camera unless asked.

### Example and tests

With an empty open board: `python3 examples/study.py > study.png` sends the camera reference and sketch as one MCP edit. The optional `python3 examples/study.py refdesk --test > study.png` also checks undo and redo. The reference is an original SVG, rasterized with `rsvg-convert examples/camera.svg > examples/camera.png`. `cargo test ui::preview -- --ignored` needs a GTK display. It renders the bundled camera study in a temporary board to `preview.png`, plus empty, drawing and compact states in `target/`. It never opens your workspace.

### Large-board test

```sh
cargo build --release
python3 examples/stress.py /tmp/refdesk-bench 5000 target/release/refdesk
REFDESK_STRESS_PROJECT=/tmp/refdesk-bench/Scale.refdesk \
  cargo test --release stress_ -- --ignored --nocapture --test-threads=1
cargo test --release pan_benchmark -- --ignored --nocapture
```

Use a fresh test directory and at least 500 images. The generator needs Pillow and about 1.5 GB free at 5,000 images. It creates numbered variants of the camera illustration in JPEG, PNG and WebP up to 3840×2160 and verifies every original against the copy.

- `stress_render` measures manifest open, thumbnail residency and CPU painting while panning at three zoom levels. The first ten frames at each zoom are warm-up, including any overview capture.
- `stress_jump` starts loading a busy region, waits 16 ms, then jumps to a distant reference at 480 screen pixels. It reports when that reference first has pixels and when its 512-pixel tier arrives. It pumps results at roughly 1 ms intervals for measurement; GTK normally polls every 16 ms.

- `gpu_benchmark` compares the GPU canvas with the Cairo one, including the replay, upload and drawing that GTK does afterwards. It needs a display but shows no window. Choose a renderer with `GSK_RENDERER=vulkan` or `gl` (`ngl` before GTK 4.18), and a smaller board with `REFDESK_STRESS_ITEMS=1000`.

```sh
GSK_RENDERER=gl REFDESK_STRESS_PROJECT=/tmp/refdesk-bench/Scale.refdesk \
  cargo test --release gpu_benchmark -- --ignored --nocapture
```

These are not display or end-to-end input timings. Compare release builds on the same fixture. Production images, cold disks, the graphics backend and viewport size affect results.

### On-screen frame pacing

Run on a 1080p display and again at native 4K on Windows and Linux. Use an
existing mixed board with images, ink and notes. To try the bundled study
instead, create a **new** test file once with
`target/release/refdesk -b target/Pacing.refdesk --run examples/study.json`.

```sh
REFDESK_STRESS_PROJECT=target/Pacing.refdesk \
  cargo test --locked --release --bin refdesk frame_pacing -- --ignored --nocapture
```

This opens the actual canvas fullscreen, without controls, autosaves or MCP.
Keep it visible until it closes. Check the **reported pixel dimensions** and
renderer, not just the desktop resolution. Each path pans and zooms from fit
with 30 warm-up frames and 120 measured intervals. Compare median, p95 and
maximum intervals on the same board, monitor, refresh rate and GTK backend.
At 60 Hz, a steady interval is about 16.67 ms. Tick intervals measure GTK
callbacks, not presentation. GDK presentation feedback is backend-dependent;
check the sample count and report missing feedback rather than substituting
tick times. A fallback to Cairo during the GPU pass fails the comparison.

### How the board is drawn

There are two paths, and they must look the same:

- `render/gpu.rs` builds GTK render nodes for the window. Each image is a texture. Neighboring notes and ink are drawn by Cairo into layers, which are reused until an item or the zoom changes and capped at 192 MiB. While zooming, old layers are scaled and then redrawn after 120 ms. Above 1,000 visible images, the whole view becomes a single picture, because some OpenGL drivers are slow to switch textures.
- `render::scene` draws everything with Cairo. Exports, headless mode, MCP views and the color picker always use it. The window uses it when **GPU acceleration** is off, when GTK has only its Cairo renderer, or when the layers would exceed their cap.

The setting is stored in `settings.json` in the data directory. After changing how anything is drawn, compare both paths on each renderer:

```sh
for r in vulkan gl cairo; do
  GSK_RENDERER=$r cargo test gpu_and_cairo -- --ignored --nocapture
done
```

It needs a display but shows no window. Set `REFDESK_SAVE_FRAMES=1` to write both versions of every frame to `target/`. CI has no display and skips it.

### How interactive loading works

The canvas culls by viewport before requesting pixels. On a cache miss it asks for a small preview first, then upgrades to the zoom level needed on screen (including display scale and crop). At the end of each frame it drops requests for images that moved off screen or no longer need that much detail. Already-running decodes may finish; their obsolete results are discarded. Recently used images stay cached for panning back. Exports and MCP snapshots do not wait for progressive previews.

Without the GPU, when panning a fully visible board of at least 500 images, Refdesk can slide a single raster until the drag ends. It falls back to normal drawing for annotations, selection, grid, cropping, pending loads or a clipped starting view. The raster is capped at 32 MiB. The decoded cache target (256 MiB) and in-flight pixel budget (128 MiB) are not process memory caps.
