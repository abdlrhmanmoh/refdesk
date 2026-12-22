# Refdesk

Refdesk is a reference board for artists. Gather images, compare colors and values, and sketch ideas beside your references. It works offline and saves your boards on your computer. No account required.

Refdesk also has a **built-in MCP server**. Connect an AI assistant to your open board, or have it prepare a separate project without opening a window.

**[Install on Linux](#install-on-linux)** · [Make your first board](#make-your-first-board) · [Work with AI using MCP](#work-with-ai-using-mcp) · [Save and share](#save-and-share)

![A camera reference beside a sketch with a proposed deeper grip outlined in orange, an arrow and a note asking about one-handed use](preview.png)

*The [camera study](examples/study.py) uses MCP to place the reference on the left and draw the grip idea on the right. The lines, arrow and note are editable board items.*

## Make your first board

1. **Bring in references.** Drag images or a folder onto the board, click **Add images**, or paste an image with **Ctrl+V**. Refdesk lays out multiple images in a grid.
2. **Arrange them.** Press **V** to select. Drag an image to move it or pull its bottom-right handle to resize it. Drag a box around several images and press **Ctrl+P** to tidy them into rows.
3. **Get a closer look.** Double-click an image to fill the view. Scroll to zoom, hold **Space** and drag to pan, or press **F** to see the whole board.
4. **Sketch an idea.** Press **P** to draw over a reference or in the space beside it. Use **A** for an arrow, **R** for a rectangle, or **N** for a note. Click outside the note to finish.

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

Refdesk **autosaves** and reopens your last board. Use the board menu at the top left to start a new board or open another one.

- **To share a picture:** choose **Export PNG** (**Ctrl+E**). The whole board exports in color without the grid or controls.
- **To keep an editable copy:** choose **Save as** (**Ctrl+Shift+S**). Refdesk switches to the new, editable `.refdesk` file. It includes your original images, even the parts you cropped out.

Before copying a board, press **Ctrl+S** and wait for **Board saved**. If saving fails, keep the window open and use **Save as** to save a copy elsewhere. You can undo up to 60 changes during the current session.

**Supported images:** PNG, JPEG, WebP, BMP and GIF (still frame only). Refdesk doesn't open PureRef `.pur` files.

## Install on Linux

Refdesk currently builds from source. There are no Windows or macOS installers yet.

1. Install [Rust](https://rustup.rs/) (stable 1.89 or newer) and the packages for your Linux distribution:
   - **Ubuntu 24.04:** `sudo apt install libgtk-4-dev build-essential pkg-config`
   - **Arch Linux:** `sudo pacman -S gtk4 base-devel`
2. On GitHub, choose **Code → Download ZIP** and extract the folder.
3. Open a terminal in the extracted folder and run `sh install.sh`. If you use Pi, run `sh install.sh --pi` instead to connect it at the same time. The first build can take a few minutes.
4. Open **Refdesk** from your application menu. You can also double-click a `.refdesk` file.

## Work with AI using MCP

MCP (Model Context Protocol) lets an assistant work directly on a board. You don’t need to export a screenshot or reimport its edits.

- **Work together:** `refdesk mcp` connects to the desktop. Watch changes appear and press **Ctrl+Z** to undo a batch.
- **Prepare a board in the background:** `refdesk mcp --headless Study.refdesk` opens or creates a separate project. Stop that server before opening the project in Refdesk. The marks stay editable, but undo history ends with the session.

### Connect Pi

1. With Pi installed, run `sh install.sh --pi` from the Refdesk source folder. Skip this step if you already used `--pi` during installation.
2. Open Refdesk and **keep the board window open**. In Pi, run `/reload`.
3. Select a reference with **V** and ask Pi: *“What do I have selected? Describe it without changing the board.”*

To disconnect, run `pi mcp remove refdesk` in a terminal, then `/reload` in Pi.

<details>
<summary>Connect another MCP client</summary>

Add Refdesk as a local **stdio** server. For clients that use an `mcpServers` configuration, replace `/home/YOU` with your home directory:

```json
{
  "mcpServers": {
    "refdesk": {
      "command": "/home/YOU/.local/bin/refdesk",
      "args": ["mcp"]
    }
  }
}
```

For a headless project, replace the `args` line with `"args": ["mcp", "--headless", "/home/YOU/Study.refdesk"]` instead. Reload your client. Only the desktop connection needs a Refdesk window.

The five tools are `board_read`, `board_view`, `board_edit`, `board_focus` and `board_history`. [Tool details and command-line examples](DEVELOPMENT.md#bridge)

</details>

### Try these prompts

- **Study a pose:** “Draw the line of action over the selected figure in orange. Mark the shoulder and hip angles in blue.”
- **Explore a design:** “Sketch a version of this camera with a deeper grip to the right of the reference. Leave the original where it is.”
- **Organize a mood board:** “Arrange only my selected images in tidy rows. Leave space below for sketches.”

**Privacy:** Refdesk shares board snapshots on request, not a continuous view of your desktop. Selecting an image doesn’t limit access to that image. Only connect clients you trust. They can read and edit the whole board, import local images and send data to their model provider. Close the Refdesk window to stop desktop access, or disconnect the headless server in your client.

## Build a board without opening a window

You can turn a folder of references into an editable project and a PNG in one command. No AI assistant or display is required.

```sh
refdesk -b Study.refdesk --import ~/Pictures/References --render Study.png
```

Use a new PNG filename. To edit the result, open `Study.refdesk` in the desktop app. [More CLI examples, including JSON scripts](DEVELOPMENT.md#headless-cli)

[Technical guide](DEVELOPMENT.md) · [File format](FORMAT.md) · [Roadmap](ROADMAP.md) · [MIT license](LICENSE)
