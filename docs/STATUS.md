# Status (24 Dec 2026)

What is known to be wrong, missing or untested. Plans are in [ROADMAP.md](ROADMAP.md), rules in
[ARCHITECTURE.md](ARCHITECTURE.md#rules). Take a line out when it is no longer true.

Refdesk was rewritten from GTK to egui and wgpu, and that is `main` since today. The last GTK version is at the tag
`gtk-final`; its feature list and the notes of the port are in `reference/` just before that folder was deleted.

## Tried by hand

- **Linux** (Umbriel, native Wayland, NVIDIA): dragging, dropping, pasting, notes, crop, export, Save as, a failed save,
  closing with unsaved work, what an AI may read, and working live with a real Pi: message, comment, answer, change.
- **Windows 10** laptop: both downloads install and open, with no console window. Not yet: an AI app, Windows 11.
- **macOS**: never started.

The five downloads are installed, used and removed on clean systems by the Downloads workflow; see
[DEVELOPMENT.md](DEVELOPMENT.md#downloads).

## Before the first release

1. Decide where people download it: the repository is private.
2. **A second start.** `main.rs` takes `lock::window` and drops the result, and `ui.rs` only prints a failed
   `listen_socket`. So a second window on another board opens, but no AI reaches it. Hand the board to the open window,
   as GTK did, or refuse where the person sees it.
3. **ZIP imports.** `unzip` in `refdesk-engine/src/assets.rs` holds every entry in memory, up to 1 GiB, before it adds
   anything. Take one at a time, lower the limit and test a decompression bomb.
4. Earlier versions of a board: the engine keeps them, the window does not use that yet. A half-typed note is lost in a
   crash.

## Missing next to the GTK version

- Dropped pictures land where they are dropped; `--import` and `build` take folders with their subfolders; the words
  “Missing image” on a lost picture.

## Known problems

- An AI app that still runs an old `refdesk mcp` gets “EOF while parsing a value” until it is reloaded.
- An AI client that silently gives up on `board_watch` can still take the next message unread. Idea: hold it in `Desk`
  until that AI calls again.
- In a folder shared by several users, only the one whose lock file it is can edit a board.
- The Save as and export dialogs start in the home folder, and export suggests `refdesk.png`, instead of the board's
  folder and name.
- `Task::start`, `Releases::add` and `Adding::start` in `ui/jobs.rs`, and `discard_elsewhere` in `ui.rs`, start a thread
  each. A burst of them has no limit.
- `BoardApp` in `ui.rs` does a lot: leaving and saving, dialogs, the queue of files, the clipboard. Take the state
  machines out when the next feature touches them.

## Built but not used

- `refdesk-figure` (posable body) and `refdesk-cutout` (background removal) work and are tested. `refdesk-media` (video)
  and `refdesk-model` (3D) are empty; unfinished code for them is on the branches `wip/media` and `wip/model3d`. The
  workspace lists none of the four as a dependency: add them back when they are used.
- `note_at` and `toggle_check` in `refdesk-text` are for ticking the boxes and opening the links of a note.
- `apps/refdesk-web` compiles and has never been seen in a browser. Nothing is kept there yet. An older web version is on
  the branch `web-app-1.2.0`.
- The tools for AIs leave out what does not work: `figure`, `pose`, `paint`, `unpaint`, `cutout`, `labels` and `url`.

## For whoever works on it here

Don't run `install.sh` on the owner's computer while the GTK Refdesk is still installed there: it replaces it.
