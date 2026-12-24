# Where the native port stands (24 Dec 2026)

Plan and rules: `/ARCHITECTURE.md`, `reference/WORKERS.md`. The GTK editor still builds from `main`, not from here.

**Handover (23 Dec 2026, night).** All steps of `TOOLS.md` are built: notes, crop, color picker, board files (reopen last,
New, Save as, export, folders, dropped boards), Find with saved views and sets, and the GTK layout with icons, board menu,
status, shortcuts and always on top. 488 tests pass on Linux.

**Native Wayland (23 Dec 2026).** Under XWayland nothing slowed the app to the screen's pace, so the driver's queue (three
images on NVIDIA) stayed full and dragging trailed the mouse. The window was on XWayland only because winit 0.30 takes no
drops on Wayland. PhotoCraft, whose design this port follows, patches winit for that; we pin the same work, winit PR #4729,
in the workspace `Cargo.toml`. So the window is native Wayland now and the choice between the two servers is gone.
GNOME has no data-control protocol, so pasting a picture there may not work; not tried.

**Later the same night.** An independent review was checked against the code. Merged from it: unknown fields and item kinds
of newer versions are kept (FORMAT.md), automatic saves pause where files cannot be cloned, screen readers are served, and
both bundles carry the licence texts. 533 tests pass on Linux.

**Review (24 Dec 2026).** An independent review of `3fea788` ran `cargo test --locked --workspace` (533 passed,
1 long test ignored), `cargo xtask layers`, a headless build/render and the live window on XWayland with an isolated
data folder and a copy of the example board. The board menu, selection, `?` help, Find, and creating, typing and
saving a note all worked; the note reached disk and `board_read`. At idle the debug build averaged 0.3% CPU and used
222 MB RSS for 79 items. Not tried by hand: crop, Save as, export, closing with unsaved work or a failed save,
native Wayland, Windows and macOS. No code changed; the follow-ups are at the end of this file.

**Asking about folders (24 Dec 2026).** Merged and tried by hand on Umbriel with native Wayland, with a virtual mouse and
keyboard: allowing a folder, one file or nothing, links and `..`, a question while typing a note, closing with a question
open, `.gltf` models, and `--allow` without a window. In the same session crop, export, Save as, a failed save, and closing
with one all worked, and the GTK editor read and drew a version 1 board saved here. Not tried: Windows, macOS, and
a real AI client. 562 tests pass on Linux.

Seen on the way, small: the Save as and export dialogs start in the home folder instead of the board's, and export
suggests `refdesk.png` instead of the board's name.

Next, in this order:
1. ~~See and revoke what an AI may read~~ Done, with who is there, messages, comments and an off switch: `company.rs`,
   `ui/assistants.rs`, `ui/comments.rs`. From a review of the MCP side on 24 Dec. Tried with a real Pi in a window: it
   listened, got a message, pinned a comment, got the answer and drew. Left out on purpose: opening the window when an AI
   calls (see DEVELOPMENT.md). Left for later: a read-only mode for headless use, and `refdesk mcp --doctor`.
2. **What the GTK editor does and this does not:** a second launch hands its board to the open window or brings it forward;
   dropped pictures land where they are dropped; `--import` and `build` take folders with their subfolders; the messages
   "Board saved" and, after an AI's edit, that it can be undone; the words "Missing image" on a lost picture.
3. **Downloads** (DEVELOPMENT.md): `packaging/local.sh` builds all five on the owner's computer, and the Downloads workflow
   on GitHub. They pass on clean Ubuntu 24.04, Debian 13, Fedora and openSUSE Tumbleweed, and both Windows ones on
   GitHub's Windows, with saving and live MCP. The owner installed and opened both
   on a Windows laptop (24 Dec). Left: an AI app on Windows by hand, whether a console window shows, decide where people
   download them (the repository is private), and publish.
4. The owner has tried dragging, dropping and pasting on Umbriel with native Wayland, and they work. The 24 Dec review
   tried notes and Find on XWayland and they worked. On Windows and macOS nothing desktop-facing has been checked yet.
5. Later: keep a half-typed note through a crash, store the same picture once, then actions (ROADMAP.md).

Small and open: an AI client that silently gives up on `board_watch` can still take the next message unread (idea: hold it
in `Desk` until that AI's next call).

**Review follow-ups (24 Dec 2026):**
- [ ] **Bound what a ZIP import can allocate.** `unzip` in `crates/refdesk-engine/src/assets.rs` collects every
  decompressed entry into memory before importing anything, up to `ZIP_BYTES` (1 GiB), with entries up to 256 MB each.
  A small compressed archive can therefore pin about 1 GiB. Lower the decompressed total to something realistic,
  process entries one at a time, and add a decompression-bomb test. Check `.gltf` side-file resolution follows the
  same bounds and consent rules.
- [ ] **Make a second start behave as documented.** `crates/refdesk/src/main.rs` takes `lock::window` and discards
  the result, and `crates/refdesk/src/ui.rs` only writes a failed `listen_socket` to stderr. A second start on a
  different unlocked board opens a window with no live socket, while `refdesk board_*` and MCP still reach the first
  window; the README says a second start gets an error. Either hand the board to the open window (GTK parity) or
  refuse visibly, and align the README.
- [x] **Clear warnings and enforce formatting and lints in CI.**
- [ ] **Bound one-off background threads.** `Task::start`, `Releases::add`, `Adding::start` in
  `crates/refdesk/src/ui/jobs.rs` and `discard_elsewhere` in `crates/refdesk/src/ui.rs` each spawn a thread. Imports
  are already serialised, so this is low risk in normal use, but a burst of dialogs, copies or discards can accumulate
  threads; use a small pool or bounded queue.
- [ ] **Split `BoardApp` when the next features touch it.** `crates/refdesk/src/ui.rs` is about 2,200 lines and owns
  leaving/saving, dialogs, adding queues, clipboard and menus. Headless tests cover it well today; keep it that way
  and extract the leave/save and add-queue state machines rather than letting them grow in place.

**A second review (24 Dec 2026)** of the code as a whole. Fixed from it: pen pressure and thin lines were drawn differently
in exports than in the window, notes could not be opened in the web build, a model in a ZIP could get another folder's
texture, a wait or question could slip past switching the AIs off, and one question held up the other calls of an AI.
Known and left as it is:
- `note_at` and `toggle_check` in `refdesk-text` are for ticking the boxes and opening the links of a note. No window
  does that yet.
- `refdesk-cutout`, `-figure`, `-media` and `-model` are not used by the app, so the workspace does not list them as
  dependencies. Add them back there when they are.
- The helpers of the window's tests look alike but wait and step in different ways.

Don't run `install.sh` on the owner's computer: it replaces the GTK Refdesk.

**When this replaces `main`:** only once every feature of the GTK editor on `main` is ported here and
works, checked by hand on a real desktop. Until then `main` stays the GTK app and this branch is not
merged into it. Order of work: solid basics first (no lost work, no freezes, clear errors, tests), then
the missing GTK features, then anything the GTK editor never had (video, 3D, figures, cutout, web).

**Merged here and tested:** `refdesk-core` (incl. v2 geometry), `refdesk-mcp`, `refdesk-figure`,
`refdesk-cutout`, `refdesk-pur`, `refdesk-text`, `refdesk-render`, `refdesk-canvas`,
`refdesk-engine`. `cargo xtask layers` and `cargo xtask wasm` guard the tiers and the
wasm-safe core list in CI. `refdesk` is no longer a stub: an eframe window (pan, zoom,
select, drag, fit, undo/redo, delete, drops, Open, Add images, background saves) over the engine board and canvas,
the CLI (`-b` jobs, `pack`/`unpack`/`build`, live `board_*` commands), MCP over stdio
(`mcp`, `mcp --headless`) and on a private socket from the window, and `.pur` conversion
on open. The window was not run on a real desktop yet (no Xvfb here); headless paths are
exercised manually and by `crates/refdesk/tests/headless.rs`. Undo is `Patch` diffs with `begin`/`commit` gesture grouping, not
`Arc` pointer swaps. The canvas cache is content-hash keyed with a 512 MiB byte budget
and a 2048px atlas.

The window widget now lives in `refdesk-ui` behind a `BoardSource` intent trait (desktop adapts the
engine board); every tier compiles for wasm32 (`cargo xtask wasm`), with the runtime caveats recorded
in `ARCHITECTURE.md`. `apps/refdesk-web` is the matching web shell over a memory document (dropped
pictures only, nothing persists): `trunk build --release` produces `dist/` at 9.8 MB wasm raw /
3.5 MB gzip with the `[profile.web]` settings, `wasm-opt` off because trunk's binaryen download timed
out here. Serving verified; running in a real browser not yet (no browser on this machine).

**Still stubbed, by decision:** `refdesk-media` and `refdesk-model` (the `wip/media` and
`wip/model3d` branches were never compiled; video/3D items have no live rendering yet).
`refdesk-figure` and `refdesk-cutout` are not wired into the app.
The person cannot pin a comment yet, only answer (MCP can create them;
`figure`, `pose`, `paint`, `unpaint` and `cutout` ops are listed by the tools but rejected).
`board_view` ignores `labels`; `board_add_image` does not fetch URLs.
The window does not keep earlier versions.

**Known problems (from reading the code; window ones not seen on a desktop):**
- On Windows older than 11 24H2 a console window shows for a moment when Refdesk starts. Neither that nor its absence on
  newer ones has been seen on a real computer yet.
- An AI app that still runs the GTK `refdesk mcp` gets "EOF while parsing a value" from this window until it is reloaded.
- `--import` and `build` do not take folders (`build` is flat).
- In a folder shared by several users, only the one whose lock file it is can edit a board.
- `examples/study.py` expects five tools; `examples/stress.py` expects `build` to recurse.

**Then**
1. Run the window by hand on a real desktop; compare saves and shortcuts against the GTK version.
   A board saved here as version 1 must open in the GTK app.
2. Decide on `wip/media` / `wip/model3d`: finish them (lib wiring, renderer, tests) or
   drop the branches.
3. Web shell persistence (see the ArtCraft wasm addendum in Downloads): file handles in
   IndexedDB, thumbnails in OPFS.
4. Delete `reference/`; bring FORMAT up to date (README, DEVELOPMENT and ROADMAP now
   describe this branch).
5. Third-party notices: IBM Plex (OFL), U2-Net model (Apache-2.0), LazyRef (MIT), SQLite,
   and what the open crates add (cosmic-text, resvg/usvg, rfd).
