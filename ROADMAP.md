# Roadmap

## Next
1. GIF and video playback.
2. Always on top and a see-through window. GTK 4 has no API for always on top, so it needs per-platform code or a compositor rule.

## Before shipping on macOS and Windows
- CI runs the tests on Linux and Windows. The macOS job is manual (Actions > CI > Run workflow) and has not run yet: no runner was available.
- Run the app itself on both. On Windows, start with repeated saves of a packed board (`platform::replace`).
- Bundle GTK, build installers, sign the macOS app.
- Avoid the console window on Windows without breaking `refdesk mcp` stdio.
