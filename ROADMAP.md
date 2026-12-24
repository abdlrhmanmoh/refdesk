# Roadmap

These are proposed milestones, not release dates. A checked box means the work
is in the repository; it does not mean a download has been published.

This branch is porting Refdesk to a native Rust window. Boxes marked **(GTK)**
were completed in the GTK editor on `main`; that work is not proof that this
build does the same. See [what is not ported yet](README.md#not-ported-yet).

Work is ordered by what protects users first: trust in their files, then the
desktop basics, then new artist features.

## 0.4 — Getting Refdesk onto artists’ desktops

### Before wider AI use

- [x] Ask before an AI reads files outside the board's folder; headless refuses
  unless started with `--allow FOLDER`. Resolve links so an allowed folder cannot
  lead out of itself.
- [x] Show which AI clients are connected and which folders they may read, with a
  way to revoke a folder, and a copy-ready setup snippet.
- [ ] Undo a chosen change by an AI, not only its last one, from a list that says
  what each was.
- [ ] Let the person pin a comment, and choose which AI a message is for when
  several are listening.

### Before the first release

- [ ] Crash recovery: keep automatic recent versions of the board (the engine
  already supports them) with a restore action, and keep a half-typed note through a
  crash.
- [ ] Fuzz and resource-limit tests for untrusted inputs: `.refdesk`, `.pur`, SVG,
  ZIP imports and glTF, including decompression bombs and oversized documents.
- [ ] Run desktop smoke tests in CI on Linux (Xvfb with software Vulkan) and
  Windows, not only in AppImage packaging: open, add, save and reopen.
- [ ] Record performance budgets on a large mixed board (such as 5,000 images):
  open, zoom and save time, and peak memory, including a low-memory machine.
- [ ] Bound ZIP and media imports: process entries one at a time, lower the total
  decompressed limit, and add a decompression-bomb test.
- [ ] Decide a second start: hand the board to the open window, or refuse it with a
  clear message. A second window must not run without the live MCP socket.
- [ ] Name board items and selections for screen readers, complete keyboard access
  to menus, dialogs and Find, and check UI scaling and contrast.
- [x] Check notes, crop, Find, Save as, export, closing with unsaved work and a failed
  save by hand, and confirm a version 1 board opens in the GTK editor.
- [ ] Before publishing, check file dialogs, clipboard, drag-and-drop and MCP
  on clean native X11 and Wayland desktops.
- [ ] After clearing existing warnings, add `cargo fmt --check` and
  `cargo clippy --workspace --all-targets -- -D warnings` to CI.
- [ ] Check on-screen frame pacing on real mixed boards at 1080p and 4K on
  Windows and Linux.
- [ ] Verify pointer input, GPU rendering and save/reopen by hand on a Windows
  desktop without MSYS2.

### Already in the GTK editor

- [x] **(GTK)** Build a portable x86-64 Linux AppImage with GTK, an application icon,
  desktop metadata and the same CLI and MCP entry points as the source build.
- [x] **(GTK)** Add a tagged-release workflow with SHA-256 checksums and a draft for review.
- [x] **(GTK)** Verify the GitHub build under Xvfb and Weston without system GTK, and
  test the downloaded AppImage with the MCP SDK on Wayland and XWayland.
- [x] **(GTK)** Document Windows source builds and connections for Claude, Codex and Pi.
- [x] **(GTK)** Prioritize visible previews, cancel outdated loads and accelerate panning
  across large image-only overviews. Add a repeatable jump test.
- [x] **(GTK)** Browse images with a return point, search references and notes, and save
  views and nested selection groups. Expose named focus through MCP.
- [x] **(GTK)** Show a quiet loading indicator for visible previews that take over 250 ms.
- [x] **(GTK)** Draw the board on the GPU through GTK, with a setting to turn it off and
  the Cairo path as a fallback.
- [x] **(GTK)** Run the Windows portable test build. Verify image import, MCP drawing,
  live reads and repeated packed saves on the runner.

## After the first release — Actions

Small scripts that add a command to the right-click menu. You ask your AI for
one once, then run it whenever you like, offline and without the AI. Ideas: sort
the selection by color, make a contact sheet, draw a thirds overlay, export
each set as a picture.

- [ ] Settle the `board_edit` operations first, because actions depend on them.
- [ ] Choose a script engine that is built in, so there is nothing to install.
  Try it with two or three real actions before promising a format.
- [ ] Run an action on the board and the selection through the same operations
  and limits as an AI's edits, as one undo step of the person's, with a time
  limit and a way to stop it.
- [ ] Give scripts no access to files or the network. Where an action exports,
  Refdesk asks the person where to and writes the file itself.
- [ ] Keep actions in their own folder, never in a board: opening someone's
  board must not run their code.
- [ ] Let an AI write, test and install an action over MCP, with the person's
  approval before it is installed.

## 0.5 — Artist workflow

- [x] **(GTK)** Always on top on Windows and supported X11 desktops. On Wayland, show
  compositor-specific guidance where available instead of a switch the app
  cannot enforce.
- [ ] Adjustable transparency, borderless mode and click-through with a reliable
  way to get control of the window back.
- [ ] Animated GIF playback (currently only the still frame).
- [ ] Video playback with play, pause and seeking.
- [ ] Extract a palette from selected pictures and keep saved color swatches.
- [ ] Onion-skin and tracing controls, and value/edge check overlays for studying
  references.
- [ ] Export the current view or selection, contact sheets, compressed share
  archives, and a read-only offline HTML board.
- [ ] Board health tools: relink missing pictures, find and remove duplicate
  originals (storing a repeated picture once), report board size, and collect or
  repair a broken folder.
- [ ] Import HEIC and AVIF pictures.
- [ ] Board templates or starter layouts, and a clearer welcome and recent-boards
  screen.
- [ ] File-manager integration: previews or thumbnails, MIME associations and
  “Open with Refdesk”.

## 0.6 — Platform releases

- [x] Build an AppImage, `.deb`, `.rpm`, Windows portable ZIP and Windows installer
  from one machine, and test each on a clean system.
- [ ] Publish the first release. The repository or its downloads have to be public
  for that. Try the Windows downloads by hand first, also for the console window.
- [ ] Sign the Windows build and the `.rpm`, and make release builds reproducible.
- [ ] Run the manual macOS CI job (**Actions → CI → Run workflow**), test the
  application on a Mac, sign the app and distribute a DMG.
- [ ] Package Refdesk for Flatpak.

Linux and Windows have automated tests. These don't replace launching the app,
opening and saving real projects, and checking desktop integration on each OS.

## Ideas to evaluate, not scheduled

Prioritize offline use, cross-platform performance and preserving originals.
These are workflow references, not claims about other apps’ rendering engines.

1. **Memory use.** Test a low-memory preset on constrained
   machines before adding more settings. Never resize embedded originals.
   [PureRef performance settings](https://www.pureref.com/handbook/settings/#performance)
2. **Study individual references.** Try per-image grayscale and opacity,
   and adjustable gaps in automatic layouts.
3. **Multi-monitor studies.** Explore a detachable reference view with a
   “bring back to this screen” action. Validate Wayland and Windows behavior
   before committing to multi-window layouts.

## Not planned for now

- In-app chat, accounts, cloud sync or telemetry.
- Extensions or plugins that add tools, panels or change the window before
  actions are settled. Each would have to keep working in every later version.
- Keeping app state outside the board file, except for disposable cache.
- Chasing video, 3D or web parity before the desktop port is verified and
  released.
