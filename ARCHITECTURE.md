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
| `refdesk-mcp` | MCP messages, tool list and transports, behind a `Host` trait |
| `refdesk` | The window, the command line, and everything wired together |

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
