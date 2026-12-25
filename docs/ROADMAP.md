# Roadmap

These are proposed milestones, not release dates. A checked box means the work
is in the repository; it does not mean a download has been published.

Work is ordered by what protects users first: trust in their files, then the
desktop basics, then new features.

## 0.4 — Getting Refdesk onto people’s desktops

### Before wider AI use

- [x] Ask before an AI reads files outside the board's folder (since 0.4.8 only if the
  person wants that); headless refuses
  unless started with `--allow FOLDER`. Resolve links so an allowed folder cannot
  lead out of itself.
- [x] Show which AI clients are connected and which folders they may read, with a
  way to revoke a folder, and a copy-ready setup snippet.
- [x] Undo a chosen change by an AI, not only its last one, from a list that says
  what each was.
- [x] Let the person pin a comment.

### Before the first release

- [x] Crash recovery: keep automatic recent versions of the board with a restore
  action, and keep a half-typed note through a crash.
- [x] Fuzz and resource-limit tests for untrusted inputs: `.refdesk`, `.pur`, SVG,
  ZIP imports and glTF, including decompression bombs and oversized documents.
- [ ] One command that runs desktop smoke tests on this computer (Xvfb with software
  Vulkan): open, add, save and reopen. GitHub builds nothing. Windows needs a real one, by
  hand, as Wine cannot save over an open board.
- [ ] Record performance budgets on a large mixed board (such as 5,000 images):
  open, zoom and save time, and peak memory, including a low-memory machine.
- [x] Bound ZIP imports: one entry in memory at a time, none that is not used, and no
  ZIP inside another.
- [x] Decide a second start: a board that is open comes forward, another one gets a
  window of its own, and the windows share the way in for AIs and its switch.
- [ ] Name board items and selections for screen readers, complete keyboard access
  to menus, dialogs and Find, and check UI scaling and contrast.
- [x] Check notes, crop, Find, Save as, export, closing with unsaved work and a failed
  save by hand, and confirm a version 1 board opens in the GTK editor.
- [ ] Before publishing, check file dialogs, clipboard, drag-and-drop and MCP
  on clean native X11 and Wayland desktops.
- [x] `cargo fmt --check` and `cargo clippy -- -D warnings` before every commit.
- [ ] Check on-screen frame pacing on real mixed boards at 1080p and 4K on
  Windows and Linux.
- [ ] On Windows, by hand: draw, save and reopen, and connect an AI. Installing and
  opening worked on Windows 10, without a console window.

### Working with an AI: comments, not a chat

**Decided on 25 Dec 2026.** People talk with their AI in its own app, where they have their
habits and settings. Refdesk does what a terminal cannot: it lets them point at things. So
0.4.8 took out the chat, the box for a message, `board_watch`, `board_say` and `say`.

In a real session with Pi the chat was the cause of nearly all that went wrong: Pi missed a
question of its helper while it waited for the board, answered in two places, and could not be
woken once its turn had ended.

- [x] A **Comment** tool, `/` where the pointer is, and right-click.
- [x] A comment stays until the person closes it. Its mark is bright while it waits for them.
- [x] The pane (**J**) lists the comments, what to tell the AI (“do my comments on the board”,
  with **Copy**), and what AIs changed, each with **Undo**. At the left, right or bottom.
- [x] An AI hears of a comment with its next step, if it is clear which one is meant: the one
  that wrote there last, or for a new one the only one open or at work. Else it is on the
  board for any that is asked.
- [ ] Try it by hand for an hour with Pi and one other app: ten comments, one “do my comments
  on the board”. Write down each comment that was missed or done twice.

Not again: a chat in the window, as an option either, since two places to talk are what
caused the double answers. If someone misses writing on the board, find out when, first.

### Files that an AI adds

- [x] Do not ask about files of this computer, as the AI's app has rules of its own for them.
  Pi stood still in the middle of its work until the person came to say yes a second time.
  Who wants to be asked switches that on in the dialog **AI assistants**.
- [ ] Decide whether a headless server should still need `--allow FOLDER`. It is as it was.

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

## 0.5 — Workflow

- [ ] Adjustable transparency, borderless mode and click-through with a reliable
  way to get control of the window back.
- [ ] Animated GIF playback (currently only the still frame).
- [ ] Video playback with play, pause and seeking.
- [ ] Extract a palette from selected pictures and keep saved color swatches.
- [ ] Onion-skin and tracing controls, and value/edge check overlays for studying
  references.
- [ ] Export the current view, contact sheets, compressed share archives, and a
  read-only offline HTML board. (A selection can be saved as a picture already.)
- [ ] Board health tools: relink missing pictures, find and remove duplicate
  originals (storing a repeated picture once), report board size, and collect or
  repair a broken folder.
- [ ] Import HEIC and AVIF pictures.
- [ ] Everyday things that PureRef has and Refdesk does not: paste or drop a web address,
  turn by any angle, drag with **C** held to crop, lock the whole board, own shortcuts.
- [ ] Pen pressure. The format has it, the pen does not save any.
- [ ] Board templates or starter layouts, and a clearer welcome and recent-boards
  screen.
- [ ] File-manager integration: previews or thumbnails, MIME associations and
  “Open with Refdesk”.

## 0.6 — Platform releases

- [x] Build an AppImage, `.deb`, `.rpm`, Windows portable ZIP and Windows installer
  from one machine, and test each on a clean system.
- [ ] Publish the first release. The repository or its downloads have to be public
  for that.
- [ ] Sign the Windows build and the `.rpm`, and make release builds reproducible.
- [ ] Find a Mac to build and test the application on, sign the app and distribute a
  DMG.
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

- In-app chat ([why](#working-with-an-ai-comments-not-a-chat)), accounts, cloud sync or telemetry.
- Extensions or plugins that add tools, panels or change the window before
  actions are settled. Each would have to keep working in every later version.
- Keeping app state outside the board file, except for disposable cache.
- Chasing video, 3D or web parity before the desktop port is verified and
  released.
