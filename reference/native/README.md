# Refdesk Native — read-only prototype

A second frontend, not a replacement installer. The binary under `native/` uses Rust, egui/eframe, winit and a custom wgpu image pipeline. It doesn't link GTK, Cairo or Pango. It still needs a window system and compatible graphics drivers. The editor at the repository root keeps its original CLI and MCP server.

## Run from the repository root

Use stable Rust **1.95+**. On Linux, use a Wayland or X11 session with a working Vulkan or OpenGL driver and the normal desktop libraries (including libxkbcommon). Building this target alone doesn't require GTK development packages.

```sh
# Open the bundled camera sample
cargo run --locked --release --manifest-path native/Cargo.toml

# Open a packed board without changing the file or the editor's workspace
cargo run --locked --release --manifest-path native/Cargo.toml -- /path/to/Study.refdesk
```

Drop a `.refdesk` file onto the window to switch projects. The viewer reads a snapshot of a **packed v1** board. Drop the board again to pick up changes saved by the editor. It doesn't save, edit, register a file association, start an MCP server or change your last-open project. Directory boards and the web app's v2 format are not supported.

| Control | Action |
| --- | --- |
| Drag the board / scroll | Pan / zoom around the pointer |
| Double-click an image | Frame that image |
| **F** / **1** | Fit the board / set zoom to 100% |
| **Saved view** | Return to the camera stored in the file |
| **Tab** / **Esc** | Hide controls / restore controls, decorations and opaque canvas |
| **Borderless** | Toggle native decorations. Drag the file name to move the window. |
| **On top** | Request a floating window on supported desktops. On native Wayland use the compositor instead (Umbriel default: **Mod+P**). |
| **Trace** | Clear the background and adjust the opacity of individual images and marks. Overlaps can be more opaque. |
| **Click through for 10 s** | In Trace mode, temporarily pass pointer events to the app underneath. Input returns automatically, even if Refdesk loses focus. This is never saved. |

Window commands are requests. Check pinning, transparency and pointer passthrough against a second application on your desktop. A compositor or graphics backend may not support them. Start with a harmless target, not a destructive control.

## Design and limits

- Both frontends use [`refdesk-core`](../crates/refdesk-core/) for the document format, geometry, bounded archive reads, image keys and decoder limits. The GTK editor still owns saving, undo, clipboard and Pango layout.
- The native viewer culls off-screen content, requests small thumbnails before detail, and limits pending decodes to three. A worker reads from the open ZIP. Display textures are capped at 4096 px per side and share a 256 MiB visible RGBA budget. This is not a total process/driver memory limit. Leaving the viewport drops the texture; returning can trigger a decode.
- [`gpu.rs`](src/gpu.rs) draws cropped, quarter-turned and mirrored image quads directly into the wgpu render pass. Consecutive images share a vertex buffer. Annotations use egui primitives between image batches to preserve stacking order. Note font coverage, line breaks and stroke edges can differ from the editor. Animated files show a still frame.
- This is not a benchmark win yet. Compare the same mixed boards and hardware at 1080p/4K before choosing a default frontend. Rendering a screenshot includes readback and PNG encoding; don't use it to claim interactive FPS.

## Verification

```sh
cargo test --locked -p refdesk-core
cargo test --locked --manifest-path native/Cargo.toml
# Requires a real display or a virtual display with a working wgpu adapter
cargo test --locked --manifest-path native/Cargo.toml --test capture -- --ignored
```

The capture test builds a board with a known color pattern, crop, rotation, mirror and interleaved note. It verifies frame pixels and that the original file is byte-for-byte unchanged. To inspect your own frame, pass `--capture NEW.png` after the board path. The viewer captures its **own window** including controls once visible image requests finish, then exits. It refuses to overwrite the destination.

To reproduce the 78-item study using the existing editor's CLI (requires GTK libraries), use fresh paths:

```sh
cargo run --locked -- -b Study.refdesk --run examples/study.json
cargo run --locked --release --manifest-path native/Cargo.toml -- Study.refdesk --capture Native.png
```
