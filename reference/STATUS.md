# Where the native port stands (23 Dec 2026, evening)

Plan and rules: `/ARCHITECTURE.md`, `reference/WORKERS.md`. The GTK editor still builds from `main`, not from here.

**Handover (23 Dec 2026, night).** All steps of `TOOLS.md` are built: notes, crop, color picker, board files (reopen last,
New, Save as, export, folders, dropped boards), Find with saved views and sets, and the GTK layout with icons, board menu,
status, shortcuts and always on top. 489 tests pass on Linux.

**Lag when dragging.** Under XWayland the app is not slowed to the screen's pace, so with vsync the driver's queue (three
images on NVIDIA) stayed full and dragging trailed the mouse. The owner compared three modes on an RTX 3080: vsync under
XWayland lags, native Wayland and XWayland without vsync are great. So `main.rs` turns vsync off under XWayland and keeps
frames 4 ms apart. Native Wayland, plain X11 and Windows still use vsync; plain X11 on NVIDIA may lag the same way.

Next, in this order:
1. The owner tries the new window on a copy of a board with a separate `REFDESK_HOME`. Never seen on a desktop: the new
   layout, always on top (Umbriel's XWayland says it supports it), file dialogs, and dropping folders and boards.
2. Try the AppImage and the Windows portable build.
3. A second launch that hands its board to the open window.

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
- Drops do not work on native Wayland (winit has no file drop there until 0.31), so the window prefers XWayland.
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
