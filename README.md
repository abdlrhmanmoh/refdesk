# <img src="assets/io.refdesk.Refdesk.svg" width="38" alt=""> Refdesk

A reference board. Collect images and PDFs, arrange them, sketch and write over them, and keep it all in one file. Works offline, no account.

![A camera photo beside a sketch of it, with a deeper grip drawn in orange, an arrow and a note](docs/images/board.png)

## Download

[Download 0.4.7 (pre-release)](https://github.com/abdlrhmanmoh/refdesk/releases/tag/v0.4.7) · [All releases](https://github.com/abdlrhmanmoh/refdesk/releases) · [Changelog](CHANGELOG.md)

**0.4.8 is not yet released.** The comments workflow below is on `main`. The 0.4.7 download still uses the in-app chat.

| System | Choose the x86-64 file ending in |
| --- | --- |
| Windows 10, 11 | `-setup.exe`, or `-portable.zip` to run without installing |
| Ubuntu 24.04+, Debian 13+, Mint 22+ | `.deb` |
| Fedora 40+ | `.rpm` |
| Other Linux | `.AppImage` |

The Windows builds are unsigned. Before installing, compare the file’s SHA-256 hash with `SHA256SUMS` on the same release page.

## What it does

- **Images:** drag them in or paste them. The originals are never changed; crops and turns can always be undone.
- **PDFs:** each page becomes a picture. For a long one you choose the pages.
- **Sketches and notes** right on the board, with checkboxes and links.
- **Slideshow** with a timer, for drawing practice.
- **Light, dark and popular color sets** (Nord, Dracula, Catppuccin…), and controls in the size you need.
- **One `.refdesk` file** with everything in it, saved as you work.
- **Opens PureRef boards** (`.pur`), without their drawings.

## Shortcuts

| Action | Shortcut |
| --- | --- |
| Move around | Scroll, **Space** + drag |
| See everything / one image | **F** / double-click |
| Select, pen, arrow, rectangle, note, eraser | **V P A R N E** |
| Circle | **R** twice |
| Crop, rotate, mirror | **C T M** |
| Lock, unlock | **L**, right-click |
| Tidy into rows | **Ctrl+P** |
| Pick a color | **I** |
| Grayscale | **Shift+G** |
| Find, saved views | **Ctrl+F** |
| Export as PNG | **Ctrl+E** |
| Larger, smaller controls | **Ctrl +**, **Ctrl −** |
| Hide the controls | **Tab** |
| All shortcuts | **?** |

## AI, if you want it

AI access is off by default. You can connect an MCP client to view and edit the board. Depending on the client and model, board content may be sent to an external provider.

![A comment by Claude Code on the sketch: “Should the grip wrap around the corner, or stop at the front?”](docs/images/ai.png)

1. In the board menu at the top left: **Settings… → Allow AI assistants**.
2. **Connect an AI…**, and pick your app.

**In 0.4.8**, press **/** over an item to pin a comment, such as “warmer light here”. Then ask your AI in its own app to work through the comments. **J** shows comments and changes. Use **Undo** beside a change to revert it.

**File access:** In 0.4.8, a connected client can ask the desktop app to import local files outside the board’s folder without prompting. To require approval, turn on **Ask me about files outside the board's folder** under **AI assistants** before connecting. In 0.4.7, Refdesk asks by default.

[Connect an AI by hand](docs/AI.md)

## Not yet

- Playing GIFs, video and 3D models
- HEIC and AVIF images
- macOS is untested

[Report a problem](https://github.com/abdlrhmanmoh/refdesk/issues) · [Security](SECURITY.md) · [Build from source, command line](docs/DEVELOPMENT.md) · [File format](docs/FORMAT.md) · [Roadmap](docs/ROADMAP.md) · [MIT license](LICENSE)
