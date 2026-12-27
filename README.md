# <img src="assets/io.refdesk.Refdesk.svg" width="38" alt=""> Refdesk

A simple reference board where you and your AI agents can work together. Arrange images and PDF pages, sketch over them, and keep it all in one `.refdesk` file.

Works offline, no account. AI is off until you turn it on.

![A camera photo beside a sketch of it, with a deeper grip drawn in orange, an arrow and a note](docs/images/board.png)

## Why I made this

I used PureRef a lot, and I wanted AI agents to work on my boards with me. It has no official MCP server, and I couldn't find an unofficial one that worked for me. It is also closed source, so I couldn't build agents into the app itself. So I thought: why not make my own?

Refdesk is a simple board that [you and several agents can share](#working-with-multiple-ai-agents) and still keep organized. Pin a comment where you want something changed, see what each agent did, and undo what you don't like. Without AI, it is just a reference board. It can also [open your PureRef boards](#what-you-can-do).

**Refdesk is vibe coded:** I built it with AI agents to solve my own problem. It has hundreds of automated tests, but it is still a pre-release, so keep copies of the boards you care about.

## Download

[Release 0.4.8 (pre-release)](https://github.com/abdlrhmanmoh/refdesk/releases/tag/v0.4.8) · [All releases](https://github.com/abdlrhmanmoh/refdesk/releases) · [Changelog](CHANGELOG.md)

| System (x86-64) | Download 0.4.8 |
| --- | --- |
| Windows 10 or 11 | [Installer](https://github.com/abdlrhmanmoh/refdesk/releases/download/v0.4.8/Refdesk-0.4.8-windows-x64-setup.exe), or [portable ZIP](https://github.com/abdlrhmanmoh/refdesk/releases/download/v0.4.8/Refdesk-0.4.8-windows-x64-portable.zip) to run without installing |
| Ubuntu 24.04+, Debian 13+, Mint 22+ | [`.deb`](https://github.com/abdlrhmanmoh/refdesk/releases/download/v0.4.8/refdesk_0.4.8_amd64.deb) |
| Fedora 40+ | [`.rpm`](https://github.com/abdlrhmanmoh/refdesk/releases/download/v0.4.8/refdesk-0.4.8-1.x86_64.rpm) |
| Other Linux with glibc 2.39+ and [required system libraries](docs/DEVELOPMENT.md#downloads) | [`.AppImage`](https://github.com/abdlrhmanmoh/refdesk/releases/download/v0.4.8/Refdesk-0.4.8-x86_64.AppImage) |

Windows builds are unsigned. Compare the file’s SHA-256 hash with [`SHA256SUMS`](https://github.com/abdlrhmanmoh/refdesk/releases/download/v0.4.8/SHA256SUMS). See [platform testing and known issues](docs/STATUS.md#tried-by-hand) before installing.

## What you can do

- **Collect references.** Drag in images, paste from the clipboard, or import a folder and its subfolders. PDF pages become pictures; for long documents, choose the pages to add.
- **Arrange and compare.** Group, align, space or resize items together. Crop, rotate, mirror or view images in grayscale without editing the source files.
- **Draw and annotate.** Sketch with the pen, mark details with arrows and shapes, and add notes with checkboxes and links.
- **Study a collection.** Save views and selection sets, step through images, or start a timed slideshow for drawing practice. Keep the board on top where the desktop supports it.
- **Save and recover.** Refdesk saves as you work. Open the board menu → **Earlier versions…** to restore a snapshot. Snapshots are stored locally, outside the board file, and tied to its path.
- **Export.** Save the whole board as a PNG or use **Save as picture…** for just the selection.
- **Import PureRef boards.** Opening a `.pur` file converts it to a `.refdesk` board. Drawings and pictures linked to external files are skipped.
- **Customize the workspace.** Choose light, dark or another color set, adjust the size of the controls, or hide them while you draw.

## Working with multiple AI agents

Several AI agents can view and edit the **same open board** through MCP (Model Context Protocol). For example, ask one agent to group reference photos by lighting and another to add notes beside your sketches. Give each agent its instructions in its own app.

Refdesk shows agents by name and color after they use the board. **Ctrl+Z** undoes your own edits. **Undo AI** reverses the latest AI change. You can also undo a specific agent change without rolling back the whole board.

![An agent asks a question in a comment pinned to the camera sketch](docs/images/ai.png)

### Connect an agent

1. Open the board menu at the top left, choose **Settings…**, then enable **Allow AI assistants**.
2. Review file access **before connecting**. Agents can ask Refdesk to import local files outside the board’s folder without prompting. Enable **Ask me about files outside the board's folder** to require approval.
3. Choose **Connect an AI…** and select your app. Repeat for each client, or [configure MCP by hand](docs/AI.md).

Your AI client may send board content to an external provider. Refdesk’s file prompts govern imports through Refdesk, not the client’s own access to your computer.

### Review comments and changes

- Point at an item or an empty spot, press **/**, type a comment and press **Enter**.
- Tell the intended agent what to work on in its app. Comments are shared, not private assignments. Posting one won’t start an idle agent.
- Press **J** to see comments and recent changes. Point at a change to locate it or choose **Undo** beside it. You decide when a comment is done and can reopen it later.

For automation without a window, see the [headless CLI](docs/DEVELOPMENT.md#headless-cli) and [headless MCP server](docs/DEVELOPMENT.md#headless-mcp).

## Shortcuts

| Action | Shortcut |
| --- | --- |
| Pan / zoom | **Space** + drag / mouse wheel |
| Frame everything / selection | **F** / **Shift+F** |
| Inspect one image and return | Double-click |
| Previous / next image | **Page Up** / **Page Down** |
| Add images / folder | **Ctrl+O** / **Ctrl+I** |
| Select, pen, arrow, shape, note, eraser | **V P A R N E** |
| Switch rectangle and ellipse | Press **R** again with the shape tool active |
| Draw a square or circle | **Shift** + drag with the corresponding shape |
| Crop / rotate / mirror / flip vertically | **C** / **T** / **M** / **Shift+M** |
| Group or ungroup / tidy into rows | **Ctrl+G** / **Ctrl+P** |
| Lock / unlock | **L** / right-click |
| Pick a color | **I** |
| Grayscale: selection / board | **Alt+G** / **Shift+G** |
| Find and save views or sets | **Ctrl+F** |
| Export as PNG | **Ctrl+E** |
| Hide controls / show all shortcuts | **Tab** / **?** |

## Current limits

- GIFs display as still images. Video playback and interactive 3D viewing are not available.
- HEIC, AVIF and JPEG XL images are not supported.
- Windows 11 and macOS are untested. The [experimental web app](apps/refdesk-web/README.md) is not hosted.

[Report a problem](https://github.com/abdlrhmanmoh/refdesk/issues) · [Security](SECURITY.md) · [Build from source](docs/DEVELOPMENT.md) · [Contributing](AGENTS.md) · [File format](docs/FORMAT.md) · [Roadmap](docs/ROADMAP.md) · [MIT license](LICENSE)
