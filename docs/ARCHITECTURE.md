# How Refdesk is put together

Refdesk is one Rust program, `refdesk`: the board window (egui and wgpu), the command line and the MCP server. It links
no GTK, Cairo, Pango or web view. Each crate knows only the ones above it.

| Crate | Job |
| --- | --- |
| `refdesk-core` | Items, geometry, the document, reading and writing `.refdesk` files, the `Assets` trait. No text layout, renderer or window |
| `refdesk-text` | Shaping, wrapping and measuring notes with bundled fonts |
| `refdesk-render` | CPU drawing: exports, headless jobs, MCP pictures, previews, notes as pictures for the canvas |
| `refdesk-engine` | The live board: operations, undo, arranging, saving, imports, earlier versions |
| `refdesk-pur` | Reads PureRef boards |
| `refdesk-media` | GIF frames, video, the replay film. Empty stub |
| `refdesk-cutout` | Background removal. Not used by the app yet |
| `refdesk-figure` | The posable body: builds, joints, poses, skin. Not used by the app yet |
| `refdesk-model` | 3D: loading, posing, drawing, picking, lines on surfaces. Empty stub |
| `refdesk-canvas` | The window's GPU board renderer |
| `refdesk-ui` | The shared board widget (canvas callback, hit-testing, pan/zoom/drag intents) over a `BoardSource` trait; the desktop shell adapts the engine board, the web shell adapts a document in memory. Depends on egui/egui-wgpu only, never eframe/winit/rfd |
| `refdesk-mcp` | MCP messages, tool list and transports, behind a `Host` trait |
| `refdesk` | The window, the command line, and everything wired together |

## Tiers and the web build

`cargo xtask layers` enforces the tiers (0 `core`, 1 `text`/`pur`/`figure`/`cutout`/`mcp`/`media`, 2
`render`/`model`, 3 `canvas`, 4 `engine`/`ui`, 5 the apps `refdesk` and `refdesk-web`): only the apps may
depend on eframe, winit or rfd, only the apps and `refdesk-ui` on egui/egui-wgpu, and a crate may only
depend on lower tiers. `cargo xtask wasm` keeps the wasm-safe list
compiling for `wasm32-unknown-unknown` (everything except the `refdesk` app, `pur`, whose bundled SQLite C
build is native-only — its code reads PureRef v1 on wasm and fails cleanly on v2 — and the stubs
`media`/`model`).

Compiling for wasm is not the same as running there. In a page the clock of `std` panics, no thread starts and there are
no files. `cargo xtask wasm` also runs clippy with `xtask/page/clippy.toml` over the crates of the page, which refuses
what panics there. By crate:

- `refdesk-canvas` decodes on worker threads. Where none can start, each frame decodes one picture, and more only within
  10 ms, so a very large one stops the page for as long as it takes. Web Workers would end that.
- `refdesk-core` reads and writes `.refdesk` files, on disk or in memory, for both programs.
- `refdesk-engine` saves and versions through the file system and a writer thread: desktop only.
- `refdesk-mcp` protocol, tools and HTTP run anywhere; the Unix-socket transport and stdio forwarding
  are native-only (`cfg(not(target_arch = "wasm32"))`).
- `refdesk-render` falls back to one decode thread where parallelism is unavailable, which wasm gets.
- `refdesk-text` has no system fonts in a page, so letters that the bundled fonts lack are not shown.

The web shell (`apps/refdesk-web`, see its [README](../apps/refdesk-web/README.md)) drives the shared `refdesk-ui` widget
from a `Document` with its files in memory (`memory.rs`), with one list of undo steps, as only one person works there. The
browser keeps that board in IndexedDB (`kept.rs`): new files first, then the document in one transaction, so what is
kept is always whole. A Web Lock gives the board to one tab at a time. What only the browser can do is in `page.js`. Its bars
are small copies of the desktop's, until the two share them.

## Rules

These are what the code should do. One exception is left: the board named at startup is opened before the window
appears.

- **The person and the AI are equal partners.** Both work on the same live board, through the same engine operations,
  limits and undo, and each can see what the other did. The person decides when an AI works, by telling it in its own app,
  and an idle AI costs nothing.
- **Undo is separate.** Ctrl+Z takes back the person's own last change and never the AI's; an AI can only take back its
  own. What the other has changed since is left alone and reported. "Undo AI" is the person's.
- **Few words.** Say what a thing does, once. Do not explain what everyone who uses a computer knows, and do not reassure.
- **The same on every system.** What the desktop does not leave to us is not offered. No desktop is named or explained in
  the window.
- **AI is an option.** It is off until the person switches it on, and one switch closes the only way in. Nothing in the
  window may speak of AI while it is off, and nothing may need one.
- **Refdesk is a board, not an AI app.** No built-in chat, sign-in, API keys or agent, and nothing that only works with
  one AI client. It speaks standard MCP, so people can use whatever they already use. It is a tool that any harness can
  work with, and none itself. People talk with an AI in its own app; on the board they point at things,
  with comments. What it does never depends on the name of an app: an exception needs a proven limit of that app and
  stands in one place.
- **An AI is a connection.** Nothing says that two connections are the same AI, so nothing is passed on from one to the
  next, and what one is told while it works never goes to another by itself. The person decides that.
- **The document is a shared snapshot.** `Document.items` is an `Arc<Vec<Item>>`. The writer, renderers and MCP workers
  take a clone and never block the window. Compare with `Arc::ptr_eq` before doing per-item work.
- **The window thread never decodes, encodes, loads a model or touches the disk.** Workers do, with bounded queues and
  requests that are dropped once they are off screen.
- **Idle means idle.** No repaint without input, animation or arriving data.
- **One look.** A board drawn by `refdesk-canvas` and by `refdesk-render` has to match. Notes are the same pixels. How a line bends and how colors are
  mixed is written once, in `refdesk-core/src/look.rs`, and `refdesk-canvas/tests/same.rs` compares the two.
- **Controls have the colors and size the person chose, boards do not.** Every color of the window is in the table in
  `crates/refdesk/src/theme.rs`, and inks and notes are not. A view counts in pixels of the system and the window in
  egui's points; `refdesk-ui/src/area.rs` is the only way between them.
- **Originals are never changed.** Files are stored byte for byte; crops, turns and grayscale are drawn.
- **Files are untrusted.** Every parser has size and count limits and returns an error instead of panicking. PDFs and
  SVGs are drawn in a process of their own with limits on time and memory (`crates/refdesk/src/drawing.rs`), because
  their parsers have neither. The engine gets SVG pictures from there through `assets::draw_svgs_with`.
- **The AI's app decides which files it may read, and the person can have Refdesk ask too.** An AI that works for hours
  must not stand still for a second yes. Files on this computer are free in the window; a share always needs a yes, as
  looking there signs in to its server. With **Ask me about files outside the board's folder** on, any path outside it is
  read only after the person allows that folder (until Refdesk closes) or that file. Headless MCP refuses unless
  started with `--allow FOLDER`. Links are resolved before checking, so an allowed folder cannot lead out of itself.
  `crates/refdesk/src/gate.rs` decides this; every path from an AI goes through it.
- **Format.** Boards that only use what version 1 knows are saved as `refdesk/1`, so older editors open them. Videos,
  models and `rot` make a board `refdesk/2`. See [FORMAT.md](FORMAT.md).
- **Bridges.** AI clients reach the window through a private Unix socket. `refdesk-mcp` can also serve a
  127.0.0.1 address holding a secret key, but the app does not turn it on.
