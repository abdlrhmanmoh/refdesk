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
- [x] Let the person pin a comment, and choose which AI a message is for when
  several are listening.

### Before the first release

- [x] Crash recovery: keep automatic recent versions of the board with a restore
  action, and keep a half-typed note through a crash.
- [x] Fuzz and resource-limit tests for untrusted inputs: `.refdesk`, `.pur`, SVG,
  ZIP imports and glTF, including decompression bombs and oversized documents.
- [ ] Run desktop smoke tests in CI on Linux (Xvfb with software Vulkan) and
  Windows, not only in AppImage packaging: open, add, save and reopen.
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
- [x] Enforce `cargo fmt --check` and `cargo clippy -- -D warnings` in CI.
- [ ] Check on-screen frame pacing on real mixed boards at 1080p and 4K on
  Windows and Linux.
- [ ] On Windows, by hand: draw, save and reopen, and connect an AI. Installing and
  opening worked on Windows 10, without a console window.

### Working live with an AI

**Goal: one sentence in the AI's own window to begin, and from then on the board is
enough.** All of it is in Refdesk's own MCP tools, once, the same for every AI app.

Step 1 is built, but not tried with a real AI yet. From a real session with Pi on 25 Dec 2026; more problems
are added here as they are reported.

**What went wrong**

1. Pi gave a task to a helper agent, then waited in `board_watch`. The helper asked Pi
   something, but Pi heard nothing until the person wrote “where are you now ?”, almost
   23 minutes later. The instructions say nothing about work that goes on meanwhile.
2. Pi then ended its turn. The person's next message stayed unread until an alert about
   the helper happened to wake Pi. Refdesk cannot wake an AI that is not waiting.
3. Pi answered on the board and again in its own window, in other words. It costs tokens,
   and the person has two versions to compare.
4. Pi was open and connected, but Refdesk said “No AI connected”. The window hears of an
   app only with its first tool call (`presence.tell` in `crates/refdesk-mcp/src/stdio.rs`).
5. Pi's script expected `structuredContent` from `board_read`, which only sends text. It
   failed once and had to be written again.

**Step 1: better words**, in `crates/refdesk-mcp/src/tools.rs`. No new tool or field.

- [x] While helpers or other jobs run, wait with `seconds: 240`. On `asked:false`, look after
  them and wait again. That is before a prompt cache of five minutes ends, and within the
  limit of Codex. An app that cuts calls off after a minute still needs 50, as now.
- [x] With nothing running, leave `seconds` out, and end the turn on `asked:false`.
- [x] `stopped:true` means that a later call of the AI itself ended the wait. It is no reason
  to end the turn.
- [x] The person reads the board, not the app. Answer with `board_say`, put longer things in
  a note, and keep a last text in the app to one line.
- [x] Say in `board_read` that the answer is JSON as text.
- [x] In the window, “No AI at the board” instead of “No AI connected”, with the sentence to
  tell one that is connected and **Copy**.

**Step 2: only if step 1 is not enough**

- [ ] Let only a new `board_watch` end an older one, if the app gets progress. Now any call
  does (`stdio.rs`), which may end waits that Claude Code keeps in the background. Try it
  with a real Claude Code first.
- [ ] Try a wait of 2 hours instead of 30 minutes, only with progress.
- [ ] Show apps that are open but have not used the board. A message must then never go to
  such an app by itself, as it may be at work on something else.

**What this cannot do:** wake an AI that is not waiting. MCP has no common way for that. If
the AI ends its turn, or nobody writes for 30 minutes, the person has to go to its window
once more.

**Looked at and dropped**

- `say` in `board_watch`, to answer and wait in one call. The call after a message repeats
  that message, in case it got lost, and a new wait then returns at once. Each answer would
  bring the old message again.
- `busy` in `board_watch`: `seconds` does the same.
- Waits of many hours: a forgotten `seconds` would keep helpers waiting as long, and an app
  that gave up silently would be shown as listening.
- A word on what to do next in every answer: it costs tokens each time and can look like an
  injected instruction.
- Extensions that wake one app, a skill, running the AI inside Refdesk (ACP), and a terminal
  in the window: each has to be kept up for every app or is a product of its own.

**Done when**, tried by hand with Pi and one other app:

- [ ] A question from a helper is answered within 5 minutes, with nobody writing.
- [ ] Of ten messages on the board, at most one is answered a second time in the app.
- [ ] The AI still waits after an hour of work with messages and helpers.
- [ ] An hour of real work with one visit to the AI's window. Write down each further one,
  and the tokens used next to a session before the change.

### A side pane for the conversation

Built, and seen only in pictures made by the tests: at the right, left and bottom, in dark and
light, and in a narrow window. It takes the place of the box above the lamp, which covered
the pictures that were being talked about.

- [x] It is beside the board, from the toolbar to the status bar: at the left, the right or the
  bottom, as chosen under **Settings… → AI chat**. Its edge can be dragged. Side, size and
  whether it is open are kept.
- [x] Opening, closing or resizing it does not move or zoom what is on the board. In a window
  that is too small for both it lies over the board.
- [x] The lamp and **J** open and close it. It goes away in the clean view and the slideshow, and
  does not exist while AI is off.
- [x] The person's messages are in a box at the right, those of an AI are plain text with its
  name once. A change is one line with **Undo**, and pointing at it marks the items.
- [x] A message of the person says **Waiting**, **Sent** or **Read**.
- [x] Whoever reads further up stays there, and **New messages** goes to the end.
- [x] The field grows with the text, up to six lines. Escape goes back to the board. With the
  pane open, **/** and right-click put the spot into it instead of opening a second field.
- [ ] Try it by hand for an hour, also with large controls and with a hundred messages.

It stays a way to talk to an AI that is already connected. No models to choose, no sign-in
and no agent ([rules](ARCHITECTURE.md#rules)).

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
  for that.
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
