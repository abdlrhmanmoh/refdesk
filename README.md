# <img src="assets/io.refdesk.Refdesk.svg" width="38" alt=""> Refdesk

> **On the `rust-native` branch:** [Try the experimental Rust viewer](native/README.md) with `cargo run --locked --release --manifest-path native/Cargo.toml`. It opens packed boards read-only without GTK. The guide below describes the existing editor.

Refdesk is a reference board for artists. Gather images, compare colors and values, and sketch ideas beside your references. It works offline and saves your boards on your computer. No account required.

Refdesk also has a **built-in MCP server**. Connect an AI assistant to your open board, or have it prepare a separate project without opening a window.

**Quick start:** [Install on Windows](#windows) · [Linux](#linux) · [macOS](#macos) · [Make your first board](#make-your-first-board) · [Save and share](#save-and-share) · [Connect an AI assistant](#work-with-ai-using-mcp)

![A camera reference beside a sketch with a proposed deeper grip outlined in orange, an arrow and a note asking about one-handed use](preview.png)

*The [camera study](examples/study.py) uses MCP to place the reference on the left and draw the grip idea on the right. The lines, arrow and note are editable board items.*

## Make your first board

1. **Bring in references.** Drag images or a folder onto the board, click **Add images**, or paste an image with **Ctrl+V**. Refdesk lays out multiple images in a grid.
2. **Arrange them.** Press **V** to select. Drag an image to move it or pull its bottom-right handle to resize it. Drag a box around several images and press **Ctrl+P** to tidy them into rows.
3. **Get a closer look.** Double-click an image to fill the view, then double-click it again to go back. Scroll to zoom, hold **Space** and drag to pan, or press **F** to see the whole board.
4. **Sketch an idea.** Press **P** to draw over a reference or in the space beside it. Use **A** for an arrow, **R** for a rectangle, or **N** for a note. Click outside the note to finish.

## Navigate a large board

Press **Ctrl+F** or click the magnifying glass at the bottom. Type part of a file path, note, group or saved view. **Enter** opens the first match; you can also select a result and choose **Go to**.

- **Browse images:** **Page Up** and **Page Down** step through images in stacking order, skipping annotations. **Alt+Left** returns to the camera and selection you started with.
- **Bookmark a view:** pan and zoom to a useful spot, open **Ctrl+F**, enter a name in the lower field and choose **Save current view**. A view remembers the camera, not the selection.
- **Group references:** select items first. In **Ctrl+F**, enter a path like `Characters/Hands` and choose **Group selection**. Opening `Characters` selects and frames everything in its subgroups. Groups are saved selections, not locked layers. Items can belong to several groups.
- **Remove a saved name:** select it in the navigator and choose **Remove**. Items and subgroups stay on the board. **Ctrl+Z** undoes this change.

A small spinner appears if visible references take more than a quarter second to load. You can keep navigating while detail arrives.

Refdesk draws the board with your graphics card when it can. If images look wrong or the board flickers, open the board menu at the top left and turn off **GPU acceleration**. **On, no driver** means GTK found no usable graphics driver, so your processor does the drawing. The setting applies to this computer, not to a board.

## Keep references above another app

Open the board menu at the top left and choose **Always on top**. On Windows and supported X11 desktops, choose it again to unpin the window. This applies to the current window, not the board.

On Wayland the desktop controls pinning. **Always on top → How to…** shows guidance instead of a switch. Try right-clicking the title bar and choosing **Always on Top** or **Keep Above Others**. On Umbriel, focus Refdesk and press **Mod+P** (the default `window-toggle-pinned` shortcut). If you use a compositor rule, match the Wayland application ID `io.refdesk.Refdesk`.

## Study a reference

| What you want to do | How |
| --- | --- |
| Check light and shadow | **Shift+G** switches to grayscale. Press it again to return to color. |
| Sample a color | Press **I**, then click the image. You get the original color even in grayscale. Use **+** beside the swatches to choose your own. |
| Compare two crops | Select an image, press **Ctrl+D** and drag the copy beside it. Press **C**, drag the edges, then press **Enter**. Crop again to reveal hidden areas. |
| Check proportions | Select an image and press **M** to mirror it or **T** to rotate it 90°. |
| Erase a mark | **E** erases whole strokes, arrows and rectangles. Images and notes stay put. |
| Hide distractions | **Tab** hides the controls. Press it again to bring them back. |

**Ctrl+Z** undoes a change. **Esc** cancels a drag or exits a tool. Press **?** for shortcuts.

<details>
<summary>More shortcuts for arranging and drawing</summary>

| Action | Shortcut |
| --- | --- |
| Add images / import a folder | **Ctrl+O** / **Ctrl+I** |
| Add or remove items from a selection | **Shift+click** |
| Select everything / frame the selection | **Ctrl+A** / **Shift+F** |
| Align, space evenly or match sizes | Right-click the selection or choose **Edit** |
| Move without snapping to nearby edges and centers | Hold **Ctrl** while dragging |
| Send to back / bring to front | `[` / `]` |
| Remove selected items | **Delete** |
| Change pen thickness | Click the size in pixels beside the color swatches. |
| Edit a note | With **V**, double-click it. Drag its handles to reflow the text. |
| Finish a note | **Ctrl+Enter** or click outside it |
| New board / open board | **Ctrl+Shift+N** / **Ctrl+Shift+O** |
| Toggle the grid / reset zoom to 100% | **G** / **1** |
| Redo | **Ctrl+Shift+Z** |

</details>

## Save and share

Refdesk **autosaves** and reopens your last board. Drop a single `.refdesk` file onto the canvas to open it. Refdesk saves the current board first. Drop images or an image folder to add references instead. You can also use the board menu at the top left to start a new board or open another one.

- **To share a picture:** choose **Export PNG** (**Ctrl+E**). The whole board exports in color without the grid or controls.
- **To keep an editable copy:** choose **Save as** (**Ctrl+Shift+S**). Refdesk switches to the new, editable `.refdesk` file. It includes your original images, even the parts you cropped out.

Before copying a board, press **Ctrl+S** and wait for **Board saved**. If saving fails, keep the window open and use **Save as** to save a copy elsewhere. You can undo up to 60 changes during the current session.

**Supported images:** PNG, JPEG, WebP, BMP and GIF (still frame only). Refdesk doesn't open PureRef `.pur` files.

## Install

### Windows

There’s no packaged Windows build yet. Build from source with the **MSYS2 UCRT64** packages used in [CI](.github/workflows/ci.yml). CI runs `cargo test --locked`; it doesn’t verify the desktop or MCP client setup.

1. On GitHub, choose **Code → Download ZIP**. Extract the folder containing `Cargo.toml` to `C:\Users\YOU\refdesk` (replace `YOU` with your username).
2. Install [MSYS2](https://www.msys2.org/), open **MSYS2 UCRT64** and run `pacman -Syu`. If prompted to close the terminal, reopen UCRT64 and run the update again.
3. In UCRT64, install the build tools, build Refdesk and start it:

```sh
pacman -S --needed mingw-w64-ucrt-x86_64-gtk4 mingw-w64-ucrt-x86_64-pkgconf \
  mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-rust
cd "/c/Users/YOU/refdesk"
cargo build --release --locked
./target/release/refdesk.exe
```

**Launching outside UCRT64:** Add `C:\msys64\ucrt64\bin` to your Windows user `Path` so `refdesk.exe` can find the GTK DLLs. Adjust the path if you installed MSYS2 elsewhere. Reopen your terminal and fully quit and restart any MCP clients. Each client launches `refdesk.exe mcp` with its own `Path`, even if you opened the board in UCRT64.

### Linux

**Portable AppImage** · x86-64 Linux desktops with glibc 2.39 or newer. No release has been published yet. You can [build the AppImage](DEVELOPMENT.md#linux-appimage) or use the source install below. When a [release](https://github.com/abdlrhmanmoh/refdesk/releases) is available, download the AppImage and its `.sha256` file together. In the download folder, use the actual filenames:

```sh
sha256sum -c Refdesk-0.3.0-x86_64.AppImage.sha256
chmod +x Refdesk-0.3.0-x86_64.AppImage
./Refdesk-0.3.0-x86_64.AppImage
```

If FUSE is unavailable, run `./Refdesk-0.3.0-x86_64.AppImage --appimage-extract-and-run` instead.

**Build from source now:**

1. Install [Rust](https://rustup.rs/) (stable 1.89 or newer) and the packages for your distribution:
   - **Ubuntu 24.04:** `sudo apt install libgtk-4-dev build-essential pkg-config`
   - **Arch Linux:** `sudo pacman -S gtk4 base-devel`
2. On GitHub, choose **Code → Download ZIP** and extract the folder.
3. Open a terminal in the folder containing `Cargo.toml` and run `sh install.sh`. This installs `~/.local/bin/refdesk` and a desktop launcher.
4. Open **Refdesk** from your application menu or double-click a `.refdesk` file.

### macOS

There’s no packaged macOS build yet. The [manual CI job](.github/workflows/ci.yml) uses stable Rust and `brew install gtk4 pkgconf` to run `cargo test --locked`. The desktop workflow is unverified.

## Work with AI using MCP

**Claude Code** and **Codex CLI** can use Refdesk’s built-in MCP (Model Context Protocol) server to work on your open board. Keep the board window open. After connecting, select an image with **V** and ask: *“What do I have selected? Describe it without changing the board.”* Press **Ctrl+Z** to undo a batch of edits.

### Claude Code and Codex CLI

Run **only the line for your client**, replacing `YOU` with your username. Use the absolute path to your executable. On Windows, [set up the GTK DLL path](#windows) before starting the client.

**Windows (PowerShell):**

```powershell
claude mcp add --transport stdio --scope user refdesk -- "C:\Users\YOU\refdesk\target\release\refdesk.exe" mcp
codex mcp add refdesk -- "C:\Users\YOU\refdesk\target\release\refdesk.exe" mcp
```

**Linux (source install):**

```sh
claude mcp add --transport stdio --scope user refdesk -- "/home/YOU/.local/bin/refdesk" mcp
codex mcp add refdesk -- "/home/YOU/.local/bin/refdesk" mcp
```

For an AppImage, substitute its absolute path, for example `"/home/YOU/Applications/Refdesk-0.3.0-x86_64.AppImage"`. If needed, put `--appimage-extract-and-run` between that path and `mcp`.

Restart your client and check its `/mcp` menu for `refdesk`. To disconnect, use `claude mcp remove --scope user refdesk` or `codex mcp remove refdesk`.

### Claude Desktop

On Windows, [set up the GTK DLL path](#windows), then merge this entry into `%APPDATA%\Claude\claude_desktop_config.json`. Replace `YOU` and keep the doubled backslashes in JSON. Fully quit and restart Claude Desktop after saving.

```json
{
  "mcpServers": {
    "refdesk": {
      "command": "C:\\Users\\YOU\\refdesk\\target\\release\\refdesk.exe",
      "args": ["mcp"]
    }
  }
}
```

### Pi

On Linux with Pi installed, run `sh install.sh --pi` from the source folder **instead of** `sh install.sh` to install and register Refdesk. Run `/reload` in Pi. To disconnect, run `pi mcp remove refdesk` in a terminal, then `/reload` in Pi.

### Other MCP clients

Add a local **stdio** server named `refdesk`. Set the command to the absolute executable path and pass `mcp` as a separate argument. For clients using `mcpServers`, adapt the JSON above. On Linux after a source install, use `"command": "/home/YOU/.local/bin/refdesk"`.

**To work without a window**, use a separate project. Set `args` to `["mcp", "--headless", "C:\\Users\\YOU\\Study.refdesk"]` on Windows or `["mcp", "--headless", "/home/YOU/Study.refdesk"]` on Linux. Reload your client. The server opens or creates the board. Stop it before opening that project in Refdesk. The marks stay editable, but undo history ends with the session.

Try asking *“Show me my Characters/Hands group”* or *“Return to the saved view called Lighting.”* The five tools are `board_read`, `board_view`, `board_edit`, `board_focus` and `board_history`. [Tool details and command-line examples](DEVELOPMENT.md#bridge)

### Try these prompts

- **Study a pose:** “Draw the line of action over the selected figure in orange. Mark the shoulder and hip angles in blue.”
- **Explore a design:** “Sketch a version of this camera with a deeper grip to the right of the reference. Leave the original where it is.”
- **Organize a mood board:** “Arrange only my selected images in tidy rows. Leave space below for sketches.”

**Privacy:** Refdesk shares board snapshots on request, not a continuous view of your desktop. Selecting an image doesn’t limit access to that image. Only connect clients you trust. They can read and edit the whole board, import local images and send data to their model provider. Close the Refdesk window to stop desktop access, or disconnect the headless server in your client.

## Build a board without opening a window

Turn a folder of references into an editable project and a PNG in one command. Replace `YOU` with your username and point `--import` at your folder. No AI assistant or display is required.

**Windows (PowerShell, with the [GTK DLL path](#windows) set):**

```powershell
& "C:\Users\YOU\refdesk\target\release\refdesk.exe" -b Study.refdesk --import "C:\Users\YOU\Pictures\References" --render Study.png
```

**Linux (source install):**

```sh
"/home/YOU/.local/bin/refdesk" -b Study.refdesk --import "/home/YOU/Pictures/References" --render Study.png
```

Use a new PNG filename. To edit the result, open `Study.refdesk` in the desktop app. [More CLI examples, including JSON scripts](DEVELOPMENT.md#headless-cli)

[Technical guide](DEVELOPMENT.md) · [File format](FORMAT.md) · [Roadmap](ROADMAP.md) · [MIT license](LICENSE)
