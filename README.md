# <img src="assets/io.refdesk.Refdesk.svg" width="38" alt=""> Refdesk

Refdesk is a reference board for artists. It works offline and saves your boards on your computer. No account required.

**You are on the `rust-native` branch**, a port from GTK to a native Rust window (egui and wgpu). The GTK editor is on [`main`](https://github.com/abdlrhmanmoh/refdesk/tree/main).

- **It can:** what the GTK editor does: open and arrange boards, draw, write notes, crop, search and export. It also converts PureRef `.pur` boards, runs without a window and serves AI assistants over MCP. What is left is under [Not ported yet](#not-ported-yet).
- **It isn't well tested by hand:** most of it has only been checked by automatic tests, not on a real desktop. Work on copies of your boards. Whether the GTK editor opens boards saved by this build is also unverified.

**Quick start:** [Install on Windows](#windows) · [Linux](#linux) · [macOS](#macos) · [Use the window](#use-the-window) · [Save and share](#save-and-share) · [Connect an AI assistant](#work-with-ai-using-mcp)

![A camera reference beside a sketch with a proposed deeper grip outlined in orange, an arrow and a note asking about one-handed use](preview.png)

*A screenshot of the GTK editor on `main`. This build opens the same board, made from [`examples/study.json`](examples/study.json), and looks much the same.*

## Use the window

Start `refdesk` to go on with your last board, or `refdesk NAME.refdesk` to open one. The menu with the board's name, at the top left, has **New…**, **Open…**, **Save as…** and the rest. Press **?** for all shortcuts.

| What you want to do | How |
| --- | --- |
| Add files | **Add images…**, or drag files or folders onto the window. **Ctrl+V** pastes a picture. A board dropped on its own is opened. |
| Draw | **P** pen, **A** arrow, **R** rectangle, **E** eraser. Colors and sizes are at the bottom; **I** picks a color from a picture. |
| Write a note | **N**, then click or drag a box. Double-click a note to edit it. **Ctrl+Enter** or a click outside saves it, **Esc** cancels. |
| Resize / crop / rotate / mirror | Drag a corner / **C** / **T** / **M** |
| Arrange, copy, change the order | Right-click, or **Edit** at the bottom. **Ctrl+P** tidies the selection into rows. |
| Find something, save a view or a set | **Ctrl+F** |
| Export a picture | **Ctrl+E** |
| Grid / grayscale / hide the controls | **G** / **Shift+G** / **Tab** |
| Keep the window on top | **Always on top** in the board menu. Where the desktop decides, it says how. |
| Zoom / pan | Scroll or pinch / hold **Space** and drag, drag with the middle or right button, or press **H** for the hand and **V** to go back |
| Select | Click an item, or drag a box from an empty spot. **Shift** adds to the selection. **Ctrl+A** selects everything. |
| Move items | Drag one, or a selection. It snaps to other items; hold **Ctrl** to turn that off. |
| Frame one item / the whole board | Double-click it / double-click empty space, or press **F** |
| Remove selected items | **Delete** or **Backspace** |
| Undo / redo | **Ctrl+Z** / **Ctrl+Shift+Z** or **Ctrl+Y** (**Cmd** on macOS), or the buttons |
| Cancel a drag | **Esc** |

**Wayland:** Refdesk uses native Wayland. There the desktop decides which windows stay on top. Starting it with `WAYLAND_DISPLAY= refdesk` uses XWayland instead, where **Always on top** can work, but dragging may feel less direct.

**Files you can add:** PNG, JPEG, WebP, BMP and GIF (still frame only), up to 64 MB and 20,000 pixels per side. SVG, TIFF and icons are converted to PNG or JPEG. A ZIP of pictures adds each one. Video and 3D model files are stored, but this build doesn't play or render them; it can only show a still already saved in the board.

**PureRef boards:** opening `NAME.pur` converts it into a `NAME.refdesk` file beside it. Linked or unreadable pictures and PureRef drawings are left out, and Refdesk tells you how many. Refdesk won't overwrite an existing `NAME.refdesk`; open that instead.

## Save and share

Every change is saved in the background as you make it. The view is saved with the next change, with **Ctrl+S** and when you close. If a save fails, a red line stays until one works, with **Try again** and **Save a copy…**, and Refdesk asks before it closes. You can undo up to 100 changes during a session.

With no file named, `refdesk` opens the board you had open last, or `Workspace.refdesk` in its data folder (`~/.local/share/refdesk` on Linux, `%LOCALAPPDATA%\refdesk` on Windows, `~/Library/Application Support/refdesk` on macOS). The GTK editor uses the same folder and the same last board. Earlier versions of this build kept a board called `shared` there; it is left as it is, and **Open…** finds it.

Only one program can edit a board at a time; a second one gets an error. This build and the GTK editor also use the same data folder and connection for AI assistants. Close one before starting the other, or give one a different `REFDESK_HOME`.

- **To share a picture:** press **Ctrl+E**, or run `refdesk -b Study.refdesk --render Study.png`. The command needs a new filename; it won't overwrite a file.
- **To keep an editable copy:** use **Save as…**, which goes on in the new file, or `refdesk pack Study.refdesk Copy.refdesk`. Both keep your original images, and neither replaces an existing board.

## Install

**No version of this build is published yet**, so for now you have to [build it yourself](#build-it-yourself). These are the downloads a release will have:

| Your computer | Download | How to install |
| --- | --- | --- |
| Windows 10 or 11 | `…-windows-x64-setup.exe` | Open it and click **Install**. It needs no administrator password. Refdesk is then in the Start menu. |
| Windows, without installing | `…-windows-x64-portable.zip` | Extract the whole ZIP, then open `refdesk` in the `bin` folder. |
| Ubuntu 24.04, Debian 13, Linux Mint 22 or newer | `….deb` | Open it with your software app, or run `sudo apt install ./refdesk_*.deb`. |
| Fedora 40 or newer | `….rpm` | Open it with your software app, or run `sudo dnf install ./refdesk-*.rpm`. |
| openSUSE Tumbleweed | `….rpm` | `sudo zypper install --allow-unsigned-rpm ./refdesk-*.rpm` |
| Any other Linux from 2024 or newer | `….AppImage` | Allow it to run as a program in its properties, then open it. |

All are for 64-bit Intel and AMD computers. Installing a newer version replaces the old one, and removing Refdesk leaves your boards alone.

**Windows warns** that it “protected your PC”, because Refdesk is not signed yet. If you downloaded it from this page, choose **More info → Run anyway**.

### Build it yourself

Download the source from the [`rust-native` branch](https://github.com/abdlrhmanmoh/refdesk/tree/rust-native) (**Code → Download ZIP**) and extract the folder containing `Cargo.toml`. You need Rust 1.95 or newer and a C compiler.

### Windows

1. Install [MSYS2](https://www.msys2.org/), open **MSYS2 UCRT64** and run `pacman -Syu`. If prompted to close the terminal, reopen UCRT64 and run the update again.
2. In UCRT64, install the tools, build and start Refdesk (replace `YOU` with your username):

```sh
pacman -S --needed mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-rust
cd "/c/Users/YOU/refdesk"
cargo build --release --locked
./target/release/refdesk.exe
```

If `refdesk.exe` reports a missing DLL outside UCRT64, add `C:\msys64\ucrt64\bin` to your Windows user `Path`.

### Linux

Install [Rust](https://rustup.rs/) and a C compiler (`build-essential` on Ubuntu, `base-devel` on Arch). No GTK packages are needed. In the source folder:

```sh
cargo build --release --locked
./target/release/refdesk
```

`sh install.sh` also installs `~/.local/bin/refdesk` and a desktop launcher. **It replaces a GTK Refdesk installed the same way.** To build the downloads instead, see the [technical guide](DEVELOPMENT.md#downloads).

### macOS

Untested. `cargo build --release --locked` is the expected way to build; the [manual CI job](.github/workflows/ci.yml) runs the tests on macOS.

## Work with AI using MCP

**Claude Code**, **Codex CLI** and other MCP (Model Context Protocol) clients can work on your open board. Keep the board window open. After connecting, click an image to select it and ask: *“What do I have selected? Describe it without changing the board.”* **Undo AI** takes back its last change; **Ctrl+Z** only takes back yours.

### The easy way: let your AI set it up

[Install Refdesk](#install) and open it. Click **Connect an AI** at the bottom, then **Copy message for your AI**, and paste it into your AI assistant. The message has the right path in it already. If you can't find the button, use this one:

```text
Connect yourself to Refdesk, the reference board app on this computer, so you can see and edit my open board.
Add it to your own MCP settings, for all my projects, as a local (stdio) server named "refdesk". The command is the full path of the refdesk program (refdesk.exe on Windows) and its only argument is "mcp". If you can't find the program, ask me where it is.
Keep my other servers and settings as they are, and change nothing else on my computer.
Then tell me in simple words whether I need to restart or reload you, and what I can ask you first.
```

This is for assistants that can change files or run commands on your computer, such as Claude Code, Codex, OpenCode and Pi. It may ask you to approve the change. Restart or reload it if it says so, then ask: *“What’s on my Refdesk board?”*

An AI chat on a website can't reach a program on your computer. For Claude Desktop, or to do it yourself, use the steps below.

### Claude Code and Codex CLI

Run **only the line for your client**, with the full path of your Refdesk:

| Installed with | Path |
| --- | --- |
| Windows installer | `C:\Users\YOU\AppData\Local\Programs\Refdesk\bin\refdesk.exe` |
| `.deb` or `.rpm` | `/usr/bin/refdesk` |
| `install.sh` | `/home/YOU/.local/bin/refdesk` |
| Portable ZIP or AppImage | Wherever you keep it. Connect again if you move it. |

Replace `YOU` with your username. These lines are for a Refdesk you built yourself on Windows, and for `install.sh` on Linux:

**Windows (PowerShell):**

```powershell
claude mcp add --transport stdio --scope user refdesk -- "C:\Users\YOU\refdesk\target\release\refdesk.exe" mcp
codex mcp add refdesk -- "C:\Users\YOU\refdesk\target\release\refdesk.exe" mcp
```

**Linux (after `install.sh`; otherwise use the path to `target/release/refdesk`):**

```sh
claude mcp add --transport stdio --scope user refdesk -- "/home/YOU/.local/bin/refdesk" mcp
codex mcp add refdesk -- "/home/YOU/.local/bin/refdesk" mcp
```

Restart your client and check its `/mcp` menu for `refdesk`. To disconnect, use `claude mcp remove --scope user refdesk` or `codex mcp remove refdesk`.

### Claude Desktop

On Windows, merge this entry into `%APPDATA%\Claude\claude_desktop_config.json`. Replace `YOU` and keep the doubled backslashes in JSON. Fully quit and restart Claude Desktop after saving.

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

Add a local **stdio** server named `refdesk`. Set the command to the absolute executable path and pass `mcp` as a separate argument.

**To work without a window**, use a separate project. Set `args` to `["mcp", "--headless", "C:\\Users\\YOU\\Study.refdesk"]` on Windows or `["mcp", "--headless", "/home/YOU/Study.refdesk"]` on Linux. The server opens the board, or creates it. It reads files only from the board's folder; add `"--allow", "FOLDER"` to `args` for each other folder it may read. Stop it before opening that file in the window. The marks stay editable, but undo history ends with the session.

The tools are `board_read`, `board_view`, `board_edit`, `board_watch`, `board_say`, `board_add_image`, `board_focus` and `board_history`. [Tool details and command-line examples](DEVELOPMENT.md#bridge)

### Work together live

Tell your assistant to work live with you on the board. Then change what you like, and when you want its help, type in **Ask AI** at the bottom of the window and press **Enter**. Send it empty to mean "look at what I did". It gets your message, your selection and a short list of what you changed. The **/** key goes straight to the field.

The button beside it says who is there, such as **Claude Code is listening**, and that is who gets your message. What an AI says appears in a line above, with its name. It can also pin comments to the board: click one to read it, answer, or mark it as done.

Nothing else you do calls it, so it doesn't spend your usage while you work. If no assistant is waiting, your message is kept for the next one that looks.

### Try these prompts

- **Study a pose:** “Draw the line of action over the selected figure in orange. Mark the shoulder and hip angles in blue.”
- **Explore a design:** “Sketch a version of this camera with a deeper grip to the right of the reference. Leave the original where it is.”
- **Organize a mood board:** “Arrange only my selected images in tidy rows. Leave space below for sketches.”

**Privacy:** Refdesk shares board snapshots on request, not a continuous view of your desktop. Selecting an image doesn’t limit access to that image. Only connect clients you trust. They can read and edit the whole board and send data to their model provider. They can add files from the board's own folder; for a file anywhere else, Refdesk asks you first, in the window. Your answer holds until you close Refdesk or open another board. To stop that, click the AI button at the bottom and untick **Let AIs see and change this board**, or close the window; there you also see and take back what they may read. Disconnect a headless server in your client.

## Build a board without opening a window

No AI assistant or display is required. With `refdesk` on your `PATH` (or use the full path to the executable):

```sh
refdesk build Study.refdesk References
refdesk -b Study.refdesk --render Study.png
```

`build` takes the files directly inside `References`, not subfolders, and stops if one of them isn't something it can add. To add single files to an existing or new board, repeat `--import`:

```sh
refdesk -b Study.refdesk --import one.jpg --import two.png --render Study.png
```

[More command-line options, including JSON scripts](DEVELOPMENT.md#headless-cli)

## Not ported yet

- Writing a new comment yourself. You can read and answer those of an AI.
- Handing a board to a window that is already open. A second start gets an error instead.
- Animated GIFs, video playback, 3D models, posable figures and background removal.

The window always draws on the graphics card, so there is no GPU setting.

[Technical guide](DEVELOPMENT.md) · [File format](FORMAT.md) · [Where the port stands](reference/STATUS.md) · [Roadmap](ROADMAP.md) · [MIT license](LICENSE)
