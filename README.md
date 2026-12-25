# <img src="assets/io.refdesk.Refdesk.svg" width="38" alt=""> Refdesk

A reference board. Collect images and PDFs, arrange them, sketch and write over them, and keep it all in one file. Works offline, no account.

![A camera photo beside a sketch of it, with a deeper grip drawn in orange, an arrow and a note](docs/images/board.png)

## Download

**Not released yet.** Downloads will be on the [releases page](https://github.com/abdlrhmanmoh/refdesk/releases).

| | |
| --- | --- |
| Windows 10, 11 | `setup.exe`, or `portable.zip` to run it without installing |
| Ubuntu 24.04+, Debian 13+, Mint 22+ | `.deb` |
| Fedora 40+ | `.rpm` |
| Other Linux | `.AppImage` |

Refdesk isn't signed yet, so Windows may warn you: **More info → Run anyway**.

## What it does

- **Images:** drag them in or paste them. The originals are never changed; crops and turns can always be undone.
- **PDFs:** each page becomes a picture. For a long one you choose the pages.
- **Sketches and notes** right on the board, with checkboxes and links.
- **Slideshow** with a timer, for drawing practice.
- **Light, dark and popular color sets** (Nord, Dracula, Catppuccin…), and controls in the size you need.
- **One `.refdesk` file** with everything in it, saved as you work.
- **Opens PureRef boards** (`.pur`), without their drawings.

## Shortcuts

| | |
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

Off by default. Switched on, an AI app on your computer (Claude, Codex, Cursor, VS Code, LM Studio, OpenCode, Pi…) can look at your board, draw on it and leave comments.

![A comment by Claude Code on the sketch: “Should the grip wrap around the corner, or stop at the front?”](docs/images/ai.png)

1. In the board menu at the top left: **Settings… → Allow AI assistants**.
2. **Connect an AI…**, and pick your app.

Press **/** over something to pin a comment, such as “warmer light here”. Then tell your AI in its own app: “do my comments on the board”. **Undo AI** takes back its last change, and **J** shows all comments and changes, with an **Undo** for each. An AI can add any picture, PDF or 3D model on your computer; to be asked first, tick **Ask me about files outside the board's folder** under **AI assistants**. Whatever an AI sees goes to the company that runs it.

[Connect an AI by hand](docs/AI.md)

## Not yet

- Playing GIFs, video and 3D models
- HEIC and AVIF images
- macOS is untested

[Report a problem](https://github.com/abdlrhmanmoh/refdesk/issues) · [Build from source, command line](docs/DEVELOPMENT.md) · [File format](docs/FORMAT.md) · [Roadmap](docs/ROADMAP.md) · [MIT license](LICENSE)
