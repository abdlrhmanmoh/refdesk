# Status (24 Dec 2026)

What is known to be wrong, missing or untested. Plans are in [ROADMAP.md](ROADMAP.md), rules in
[ARCHITECTURE.md](ARCHITECTURE.md#rules). Take a line out when it is no longer true.

Refdesk was rewritten from GTK to egui and wgpu, and that is `main` since today. The last GTK version is at the tag
`gtk-final`; its feature list and the notes of the port are in `reference/` just before that folder was deleted.

## Tried by hand

- **Linux** (native Wayland, NVIDIA): dragging, dropping, pasting, notes, crop, export, Save as, a failed save,
  closing with unsaved work, what an AI may read, and working live with a real Pi: message, comment, answer, change.
- **Windows 10** laptop: both downloads install and open, with no console window. Not yet: an AI app, opening a link, Windows 11,
  dragging a picture out of a browser (tried under Wine with a program made for it, not with a browser).
- **macOS**: never started.

The five downloads are installed, used and removed on clean systems by the Downloads workflow; see
[DEVELOPMENT.md](DEVELOPMENT.md#downloads).

## Before the first release

1. Decide where people download it: the repository is private.
2. Earlier versions of a board: the engine keeps them, the window does not use that yet. A half-typed note is lost in a
   crash.

## Missing next to the GTK version

- Dropped pictures land where they are dropped; `--import` and `build` take folders with their subfolders; the words
  “Missing image” on a lost picture.

## Known problems

- An AI app that still runs an old `refdesk mcp` gets “EOF while parsing a value” until it is reloaded.
- An AI client that silently gives up on `board_watch` can still take the next message unread. Idea: hold it in `Desk`
  until that AI calls again.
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

`apps/refdesk-web` runs in Chromium with WebGL 2 and with WebGPU, both tested in CI on the processor. Not tried: Firefox,
Safari, a phone, a real graphics card. It is not hosted anywhere. An older web version is on the branch `web-app-1.2.0`.

- Missing next to the desktop: pasting and copying, the right-click menu and its keys (duplicate, turn, mirror, group, lock,
  arrange, front and back), changing the color, size and opacity of what is selected, colors other than the six inks and
  what the picker finds, export, search, slideshow, comments, other sets of colors than Dark, and files other than PNG,
  JPG, GIF, WebP, BMP and `.refdesk`.
- Notes in scripts other than Latin, Greek, Cyrillic and Arabic are kept but shown without their letters.
- One board at a time, of at most 1 GB, all of it in memory. Reading and saving large ones stops the page for a while.
- Undo starts empty after a reload, and nothing is known of whether a download that was begun ended well.
- Screen readers find nothing in the page: eframe does not bring AccessKit to browsers.

## Built but not used

- `refdesk-figure` (posable body) and `refdesk-cutout` (background removal) work and are tested. `refdesk-media` (video)
  and `refdesk-model` (3D) are empty; unfinished code for them is on the branches `wip/media` and `wip/model3d`. The
  workspace lists none of the four as a dependency: add them back when they are used.
- The tools for AIs leave out what does not work: `figure`, `pose`, `paint`, `unpaint`, `cutout`, `labels` and `url`.
