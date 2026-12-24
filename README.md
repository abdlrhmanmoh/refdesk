# <img src="assets/io.refdesk.Refdesk.svg" width="38" alt=""> Refdesk

**A big, calm table for your reference pictures.** Drop your images on it, sketch and write notes beside them, and keep it all in one file.

![A camera photo on the left. On the right a sketch of the same camera, with a deeper grip drawn in orange, an arrow and the note “A deeper grip for one-handed use?”](docs/images/board.png)

- **Made for artists.** Collect, arrange, crop, compare and draw over your references.
- **Yours.** It works offline, needs no account, and your boards stay on your computer.
- **Safe for your pictures.** The originals are kept as they are. Cropping or turning a picture never changes the file.
- **No AI unless you want it.** Refdesk needs none, and doesn't mention any until you switch it on.

Free and open source, for Windows and Linux.

## Get Refdesk

> **The first version is not out yet.** Soon you will find it on the [download page](https://github.com/abdlrhmanmoh/refdesk/releases).

| Your computer | Take the file that ends in | Then |
| --- | --- | --- |
| **Windows 10 or 11** | `setup.exe` | Open it and click **Install**. You find Refdesk in the Start menu. |
| Windows, without installing | `portable.zip` | Right-click it and choose **Extract All**. Open `refdesk` in the `bin` folder. |
| **Ubuntu, Debian, Linux Mint** | `.deb` | Open it with your software app. |
| **Fedora** | `.rpm` | Open it with your software app. |
| Other Linux | `.AppImage` | In its properties, allow it to run as a program. Then open it. |

**Windows says it “protected your PC”?** It says so about new apps it doesn't know yet. If you got Refdesk from the download page above, click **More info**, then **Run anyway**.

Linux needs to be fairly new: Ubuntu 24.04, Debian 13, Linux Mint 22, Fedora 40, or anything else from 2024 on.

## Your first board

1. **Add pictures.** Drag them from a folder onto the window, or paste one with **Ctrl+V**.
2. **Look around.** Scroll to zoom. Hold **Space** and drag to move about. Press **F** to see everything.
3. **Arrange.** Drag pictures where you want them, and drag a corner to resize. **Ctrl+P** puts the selected ones in tidy rows.
4. **Draw and write.** Press **P** for the pen and **N** for a note. Press **V** to go back to selecting.
5. **That's it.** Refdesk saves by itself as you work.

Made a mistake? **Ctrl+Z** undoes it.

## Good to know

| I want to… | Do this |
| --- | --- |
| Crop, turn or mirror a picture | Select it and press **C**, **T** or **M** |
| Draw an arrow or a rectangle | **A** or **R** |
| Erase lines | **E** |
| Pick a color from a picture | **I**, then click the color |
| See it in grayscale | **Shift+G** |
| Look at one picture closely | Double-click it. Double-click again to go back. |
| Tick a box in a note | Click it. A line that starts with `- [ ]` has one. |
| Open a link in a note | **Ctrl**+click it |
| Select several things | Drag a box around them, or hold **Shift** and click |
| Find a picture or note, or save a view | **Ctrl+F** |
| Hide all buttons | **Tab** |
| Keep Refdesk above other windows | **Always on top**, in the menu with the board's name |
| Send someone a picture of the board | **Ctrl+E** |
| See every shortcut | **?** |

## Only if you like: an AI at your board

**You can skip this part.** Everything above works without any AI, and Refdesk comes with it switched off.

But if you already use an AI app that works on your computer, such as Claude Code, Codex, OpenCode or Pi, you can invite it. It can look at your board, sketch on it and ask you questions.

![The same board. Claude Code has pinned a comment to the sketched grip: “Should the grip wrap around the corner, or stop at the front?”](docs/images/ai.png)

**Invite it once:**

1. Click the board's name at the top left and choose **Settings…**
2. Tick **Let AI assistants see and change my boards**, then click **Connect an AI…**
3. Click **Copy message for your AI** and paste it into your AI app. It sets itself up and tells you if it has to be restarted.
4. Ask it: *“What's on my Refdesk board?”*

<img src="docs/images/connect.png" width="420" alt="The window for AI assistants, with the button “Copy message for your AI”">

**Things to try:**

- “Draw the line of action over this figure in orange.”
- “Sketch this camera with a deeper grip, to the right of the photo.”
- “Work with me live on the board.” After that, write to it right from Refdesk: point at a spot and press **/**, or right-click and choose **Ask AI**. It knows what you selected and where “here” is.

**You stay in charge:**

- **Undo AI** takes back what the AI did last. Your own **Ctrl+Z** never touches its work.
- It can use pictures from the folder your board is in. For any other file, Refdesk asks you first.
- What it looks at on your board goes to the company behind it, like anything else you show it. Only invite one you trust.
- **Enough of it?** Untick the same box in **Settings…** The door is closed at once, in every Refdesk window, and Refdesk is a plain board again.

An AI that you use on a website can't reach your computer, so it can't join. For Claude Desktop, [connect it by hand](docs/AI.md).

## Questions

**Where are my boards?** Wherever you save them, as one `.refdesk` file with all your pictures inside. **Save as…** is in the menu with the board's name. If you never chose a place, your board is called *Workspace* and Refdesk opens it by itself.

**Can I open my PureRef boards?** Yes. Open the `.pur` file, and Refdesk makes a new board from it. Your PureRef file stays as it is. PureRef drawings are not taken over.

**Which pictures can I add?** PNG, JPG, WebP, GIF, BMP, TIFF and SVG, and ZIP files with pictures in them. Not yet: HEIC (iPhone photos) and AVIF. Save those as JPG first.

**Can I have two boards open?** Yes, each in its own window: open the second `.refdesk` file from your folder. Opening one that is already open brings its window to the front.

**What if saving fails?** Refdesk tells you in red at the top and lets you save a copy. It doesn't close with unsaved work without asking.

**Will uninstalling delete my boards?** No.

## Not there yet

- GIFs show a still picture, and videos and 3D models can be stored but not played or turned.
- There is no Mac version that anyone has tried.

Found a problem or missing something? [Tell us here](https://github.com/abdlrhmanmoh/refdesk/issues).

---

**For developers:** [build it and use it from the command line](docs/DEVELOPMENT.md) · [connect AI apps by hand](docs/AI.md) · [how it is made](docs/ARCHITECTURE.md) · [file format](docs/FORMAT.md) · [plans](docs/ROADMAP.md) · [MIT license](LICENSE)
