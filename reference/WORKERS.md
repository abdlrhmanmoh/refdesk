# Brief for workers (temporary, deleted with this folder)

We are replacing the GTK editor with a native Rust one, and bringing over the features of the web version. The crates
are listed in `/ARCHITECTURE.md`. Read it and `crates/refdesk-core/src` first: those types are the contract.

**Where the old code is (read only, copy ideas and code freely, same MIT owner)**
- `reference/gtk-src/`, `reference/gtk-tests/`, `reference/native/`: the GTK editor and the first wgpu prototype.
- `/tmp/rd-web/web-app/`: the web version. `web/js/*.js` is hand written, `web/vendor` is not. `tests/` has fixtures;
  copy those you need into your crate's `tests/fixtures/`.

**You own only the crate(s) named in your task.** If you need something from another crate, first try to live without
it. A small additive change to `refdesk-core` is allowed; list it in your report. Never reformat files you don't own.

**Safety on this computer. The person is using it.**
- Their real Refdesk is running. Never run `~/.local/bin/refdesk` against a live board, never use the `refdesk` MCP
  tools, never touch `~/.local/share/refdesk` or `~/.refdesk`. Set `REFDESK_HOME` to a temp dir in anything that could.
- Never open a window on their desktop. Test the GPU offscreen (wgpu without a surface) and egui through
  `egui_kittest`. There is no Xvfb.
- No `git push`, no installs outside the repo, no `sudo`. Downloading crates, fonts and docs is fine.

**Quality**
- Fast by design: measure with a release build, and put numbers in the report. No allocation per item per frame
  where it can be avoided. State the before and after when you optimize.
- Don't reinvent. Before designing something that others have solved, look for a maintained crate or an open project that
  does it well, and use it if it is small, sound and fits our direction. Copy code only under MIT, Apache-2.0, BSD, Zlib,
  ISC or similar terms, with its notice; from GPL projects take ideas, never code. Name the source in your report.
- Prefer pure Rust crates. A C library is acceptable only when there is no sound Rust one, built from source by cargo,
  permissively licensed; justify it in the report.
- Parsers of files have limits and never panic. Add a test with truncated and corrupted input.
- Tests must check behavior against known answers, preferably values computed by the JS or GTK original (node 22+ and
  python3 are installed; ffmpeg is available to make fixtures, but the product must not need it unless your task says so).
- Comments say why, not what. Plain English. No dead code, no `todo!()`, no features nobody asked for.
- No compiler warnings (clippy is not installed; do not install it) and `cargo fmt -p` your crate. Edition 2024, Rust 1.95+.
- Workers share 32 cores: build with `-j 8`. Release benches only for your own crate.
- Work in your git worktree. Commit your work with a plain descriptive message. Do not commit generated images.

**Report** in under 400 words: the public API (signatures), what is deliberately missing or approximate, measured
numbers, new dependencies with licences, changes outside your crate, and anything that failed or was not verified.
