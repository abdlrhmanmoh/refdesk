# Where the native port stands (23 Dec 2026, evening)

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

Next, in this order:
1. **Asking before an AI reads other folders.** Unfinished, on `wip/ask-folders`. The rule the owner chose: the board's own
   folder and pictures sent as data are free; anywhere else the window asks once per folder, with the full path (allow the
   folder until Refdesk closes, only this file, or no). Headless refuses unless started with `--allow FOLDER`. Review it,
   finish it, merge it.
2. **What the GTK editor does and this does not:** a second launch hands its board to the open window or brings it forward;
   dropped pictures land where they are dropped; `--import` and `build` take folders with their subfolders; the messages
   "Board saved" and, after an AI's edit, that it can be undone; the words "Missing image" on a lost picture.
3. Build the AppImage and Windows ZIP again: only CI can prove the licence step, and the older ones lack the texts.
4. The owner has tried dragging, dropping and pasting on Umbriel with native Wayland, and they work. Not yet tried by hand:
   notes, crop, search, Save as, export, and closing with unsaved work.
5. Later: keep a half-typed note through a crash, store the same picture once, then actions (ROADMAP.md).

Small and open: an AI client that silently gives up on `board_watch` can still take the next message unread (idea: hold it
in `Desk` until that AI's next call).

Don't run `install.sh` on the owner's computer: it replaces the GTK Refdesk. Disk space is short: no release builds or
large test files; `cargo clean` frees about 9 GB.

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
The window does not show comments (MCP can create them;
`figure`, `pose`, `paint`, `unpaint` and `cutout` ops are listed by the tools but rejected).
`board_view` ignores `labels`; `board_add_image` does not fetch URLs.
The window does not keep earlier versions.

**Known problems (from reading the code; window ones not seen on a desktop):**
- On Windows a console window opens beside the board; Microsoft's `consoleAllocationPolicy=detached` manifest is the plan.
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
