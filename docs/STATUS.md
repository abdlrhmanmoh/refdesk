# Status (25 Dec 2026)

What is known to be wrong, missing or untested. Plans are in [ROADMAP.md](ROADMAP.md), rules in
[ARCHITECTURE.md](ARCHITECTURE.md#rules). Take a line out when it is no longer true.

## Now

The latest [pre-release](https://github.com/abdlrhmanmoh/refdesk/releases/tag/v0.4.7) is 0.4.7.
[Version 0.4.8](https://github.com/abdlrhmanmoh/refdesk/tree/v0.4.8) is tagged. The five packages are in a draft release, not yet published. See the [changelog](../CHANGELOG.md) for the changes.
Desktop packaging checks for personal build paths. The 0.4.1–0.4.3 binaries were withdrawn
because they included build account paths. The source tags and checksums remain available.

Next steps:

1. Test the new comments pane with two MCP clients. Check that each of ten comments is handled exactly once.
2. Add a single command for local desktop smoke tests.
3. Complete the [release checklist](ROADMAP.md#before-the-first-release).

## Where it comes from

Refdesk was rewritten from GTK to egui and wgpu, and that is `main` since 25 December 2026. The last GTK version is at the tag
`gtk-final`; its feature list and the notes of the port are in `reference/` just before that folder was deleted.

## Tried by hand

- **Linux** (native Wayland, NVIDIA): dragging, dropping, pasting, notes, crop, export, Save as, a failed save,
  closing with unsaved work, what an AI may read, and a Pi session with a comment, reply and edit. Not yet: the pane
  and the tool for comments of 0.4.8, seen only in pictures made by the tests.
- **Windows 10** laptop: both downloads install and open, with no console window. Not yet: an AI app (**Connect** was only tried with Pi and OpenCode, on Linux), opening a link, Windows 11,
  dragging a picture out of a browser (tried under Wine with a program made for it, not with a browser).
- **macOS**: never started.

All five 0.4.8 packages were built and their checksums verified. Testing on clean systems is still pending.
See [DEVELOPMENT.md](DEVELOPMENT.md#downloads). The workspace and WebAssembly checks pass on 0.4.8.

## Before the first release

- Verify the packages on clean systems and check that the README links to the tested build.
- Confirm a private [security reporting channel](../SECURITY.md).

## Missing next to the GTK version

- Dropped pictures land where they are dropped; `--import` and `build` take folders with their subfolders; the words
  “Missing image” on a lost picture.

## Known problems

- Earlier versions go by the path of the board: one that is moved or renamed begins a new list. Ctrl+Z after restoring one
  does not bring back the color behind the items, where another program had changed it.
- An AI app that is connected shows up in the window only once it has used the board. Refdesk cannot wake it: the person
  tells it in its own app to do the comments.
- A comment that is written while several AIs work is told to none of them, as nobody knows which one is meant.
- On Windows, saving to a USB stick with exFAT or FAT needs the board's file closed for a moment, and Refdesk does that
  (`Package::publish`). It is tested with a stand-in, never on such a stick.
- In a folder shared by several users, only the one whose lock file it is can edit a board.
- egui decodes a pasted picture on the window's thread, about 0.2 s for 24 megapixels. Turning off eframe's
  `clipboard_shortcuts` would avoid it, but then text fields need a paste of our own.
- `Task::start`, `Releases::add` and `Adding::start` in `ui/jobs.rs`, and `discard_elsewhere` in `ui.rs`, start a thread
  each. A burst of them has no limit.
- `BoardApp` in `ui.rs` does a lot: leaving and saving, dialogs, the queue of files, the clipboard. Take the state
  machines out when the next feature touches them.
- A PDF that uses Chinese, Japanese or Korean fonts without bringing them along is shown without those letters.
- What an AI is shown of a board, and the preview in a file, have the dark background also where the window is light.

## On the web

`apps/refdesk-web` runs in Chromium with WebGL 2 and with WebGPU, both tested on the processor (`apps/refdesk-web/test`). Not tried: Firefox,
Safari, a phone, a real graphics card. It is not hosted anywhere. The older web implementation is archived.

- What is missing or different next to the desktop is listed in [WEB.md](WEB.md).
- Notes in scripts other than Latin, Greek, Cyrillic and Arabic are kept but shown without their letters.
- One board at a time, of at most 1 GB, all of it in memory. Reading and saving large ones stops the page for a while.
- Undo starts empty after a reload, and nothing is known of whether a download that was begun ended well.
- Screen readers find nothing in the page: eframe does not bring AccessKit to browsers.

## Built but not used

- `refdesk-figure` (posable body) and `refdesk-cutout` (background removal) work and are tested. `refdesk-media` (video)
  and `refdesk-model` (3D) are empty. Their unfinished implementations are archived. The
  workspace lists none of the four as a dependency: add them back when they are used.
- The tools for AIs leave out what does not work: `figure`, `pose`, `paint`, `unpaint`, `cutout`, `labels` and `url`.
