# How Refdesk is put together

Refdesk is one Rust program, `refdesk`: the board window (egui and wgpu), the command line and the MCP server. It links
no GTK, Cairo, Pango or web view. Each crate knows only the ones above it.

| Crate | Job |
| --- | --- |
| `refdesk-core` | Items, geometry, the document, reading packed projects, the `Assets` trait. No text layout, renderer or window |
| `refdesk-text` | Shaping, wrapping and measuring notes with bundled fonts |
| `refdesk-render` | CPU drawing: exports, headless jobs, MCP pictures, previews, notes as pictures for the canvas |
| `refdesk-engine` | The live board: operations, undo, arranging, saving, sessions, imports, earlier versions |
| `refdesk-pur` | Reads PureRef boards |
| `refdesk-media` | GIF frames, video, the replay film |
| `refdesk-cutout` | Background removal |
| `refdesk-figure` | The posable body: builds, joints, poses, skin |
| `refdesk-model` | 3D: loading, posing, drawing, picking, lines on surfaces |
| `refdesk-canvas` | The window's GPU board renderer |
| `refdesk-ui` | The shared board widget (canvas callback, hit-testing, pan/zoom/drag intents) over a `BoardSource` trait; the desktop shell adapts the engine board, the web shell will adapt a memory document. Depends on egui/egui-wgpu only, never eframe/winit/rfd |
| `refdesk-mcp` | MCP messages, tool list and transports, behind a `Host` trait |
| `refdesk` | The window, the command line, and everything wired together |

## Tiers and the web build

`cargo xtask layers` enforces the tiers (0 `core`, 1 `text`/`pur`/`figure`/`cutout`/`mcp`/`media`, 2
`render`/`model`, 3 `canvas`, 4 `engine`/`ui`, 5 the `refdesk` app): only the app may depend on eframe,
winit or rfd, and only the app and `refdesk-ui` on egui/egui-wgpu, and no crate may depend on a higher
tier. `cargo xtask wasm` keeps the wasm-safe list
compiling for `wasm32-unknown-unknown` (all of the above except `pur`, whose bundled SQLite C build is
native-only — PureRef v1 reads still work on wasm, v2 fails cleanly — and the stub `media`/`model`).

Compiling for wasm is not the same as running there. Runtime caveats, by crate:

- `refdesk-canvas` decodes on worker threads natively; where no thread can spawn (wasm32) it decodes
  inline in `push`. A Web Worker is the upgrade path if that janks.
- `refdesk-engine` saves and versions through the filesystem and a writer thread: desktop only in
  practice. The web shell will hold a plain `core::Document` with in-memory assets instead.
- `refdesk-mcp` protocol, tools and HTTP run anywhere; the Unix-socket transport and stdio forwarding
  are native-only (`cfg(not(target_arch = "wasm32"))`).
- `refdesk-render` falls back to one decode thread where parallelism is unavailable, which wasm gets.

The web shell (`apps/refdesk-web`, not yet built) will be a third shell over the same crates, driving
the shared `refdesk-ui` widget from a memory document, with file handles kept in IndexedDB and only
the board JSON and thumbnails in OPFS.

## Rules

- **The document is a shared snapshot.** `Document.items` is an `Arc<Vec<Item>>`. The writer, renderers and MCP workers
  take a clone and never block the window. Compare with `Arc::ptr_eq` before doing per-item work.
- **The window thread never decodes, encodes, loads a model or touches the disk.** Workers do, with bounded queues and
  requests that are dropped once they are off screen.
- **Idle means idle.** No repaint without input, animation or arriving data.
- **One look.** A board drawn by `refdesk-canvas` and by `refdesk-render` has to match. Notes are the same pixels.
- **Originals are never changed.** Files are stored byte for byte; crops, turns and grayscale are drawn.
- **Files are untrusted.** Every parser has size and count limits and returns an error instead of panicking.
- **Format.** Boards that only use what version 1 knows are saved as `refdesk/1`, so older editors open them. Videos,
  models and `rot` make a board `refdesk/2`. See [FORMAT.md](FORMAT.md).
- **Bridges.** AI clients reach the window through a private Unix socket and a 127.0.0.1 address holding a secret key.
