# Refdesk

Refdesk is a reference board for artists. Gather images, compare colors and values, and sketch ideas beside your references. It works offline and saves your boards on your computer. No account required.

**[Install on Linux](#install-on-linux)** · [Make your first board](#make-your-first-board) · [Save and share](#save-and-share)

![A camera reference beside a sketch with a proposed deeper grip outlined in orange, an arrow and a note asking about one-handed use](preview.png)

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
3. Open a terminal in the extracted folder and run `sh install.sh`. The first build can take a few minutes.
4. Open **Refdesk** from your application menu. You can also double-click a `.refdesk` file.

## Optional: work with an AI assistant

A connected assistant can see the board on request, arrange references and add editable sketches or notes. You can undo a batch of assistant edits in one step. Only connect clients you trust: they can read and change your board and may send its contents to their provider. [Setup and privacy details](DEVELOPMENT.md#connect-an-ai-assistant)

[Technical guide](DEVELOPMENT.md) · [File format](FORMAT.md) · [Roadmap](ROADMAP.md) · [MIT license](LICENSE)
