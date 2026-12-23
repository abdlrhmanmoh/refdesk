# Roadmap

These are proposed milestones, not release dates. A checked box means the work
is in the repository; it does not mean a download has been published.

## 0.4 — Getting Refdesk onto artists’ desktops

- [x] Build a portable x86-64 Linux AppImage with GTK, an application icon,
  desktop metadata and the same CLI and MCP entry points as the source build.
- [x] Add a tagged-release workflow with SHA-256 checksums and a draft for review.
- [x] Verify the GitHub build under Xvfb and Weston without system GTK, and
  test the downloaded AppImage with the MCP SDK on Wayland and XWayland.
- [ ] Before publishing, check file dialogs, clipboard, drag-and-drop and MCP
  on clean native X11 and Wayland desktops.
- [x] Document Windows source builds and connections for Claude, Codex and Pi.
- [x] Prioritize visible previews, cancel outdated loads and accelerate panning
  across large image-only overviews. Add a repeatable [jump test](DEVELOPMENT.md#large-board-test).
- [x] Browse images with a return point, search references and notes, and save
  views and nested selection groups. Expose named focus through MCP.
- [x] Show a quiet loading indicator for visible previews that take over 250 ms.
- [x] Draw the board on the GPU through GTK, with a setting to turn it off and
  the Cairo path as a fallback.
- [ ] Check [on-screen frame pacing](DEVELOPMENT.md#on-screen-frame-pacing) on real
  mixed boards at 1080p and 4K on Windows and Linux.
- [x] Run the [Windows portable test build](packaging/windows/README.md). Verify
  image import, MCP drawing, live reads and repeated packed saves on the runner.
- [ ] Verify pointer drawing, GPU rendering and save/reopen by hand on a Windows
  desktop without MSYS2.

## 0.5 — Artist workflow

- [x] [Always on top](README.md#keep-references-above-another-app) on Windows
  and supported X11 desktops. On Wayland, show compositor-specific guidance
  where available instead of a switch the app cannot enforce.
- [ ] Adjustable transparency, borderless mode and click-through with a reliable
  way to get control of the window back.
- [ ] Animated GIF playback (currently only the still frame).
- [ ] Video playback with play, pause and seeking.

## 0.6 — Platform releases

- [ ] Ship a Windows portable ZIP and installer with GTK and its runtime data.
  Hide the GUI console without breaking `refdesk mcp` stdio.
- [ ] Run the manual macOS CI job (**Actions → CI → Run workflow**), test the
  application on a Mac, bundle GTK, sign the app and distribute a DMG.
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
