# Where the native port stands (23 Dec 2026)

Plan and rules: `/ARCHITECTURE.md`, `reference/WORKERS.md`. The GTK editor still builds from `main`, not from here.
`crates/refdesk` is only a stub: this branch has no usable app yet.

**Merged and tested here:** `refdesk-core` (v2 item types), `refdesk-mcp`, `refdesk-figure`, `refdesk-cutout`,
`refdesk-pur`.

**Unfinished, unreviewed, not merged.** Snapshots taken while the workers were running; they may not compile. The
workers' final commits were moved onto these branches where they committed after the snapshot (media: `a5f2ddf`).

| Branch | Worker id | Crates |
| --- | --- | --- |
| `wip/engine` | d73e1028 | `refdesk-core` part is done and tested (commit `905caf1`, can be merged by itself after review). `refdesk-engine` was never compiled: storage, versions, imports, board, ops, undo, clipboard, comments and saves are written; `lib.rs` is still a stub, and `project.rs` (sessions, batch import), tests and benchmarks are missing |
| `wip/text-render` | 1bea7785 | `refdesk-text`, `refdesk-render`: worker says finished with tests passing; needs review and merging |
| `wip/canvas` | 249fbd68 | `refdesk-canvas`: feature code written, its 27 tests passed. Fix `examples/bench.rs` line 329 (use `0..200u32`) or `cargo test` fails to build; then run the benchmarks (no speed numbers exist), `cargo fmt`, and test with the real `refdesk_render::note`. Missing: text on failed placeholders, mips for live pictures |
| `wip/model3d` | 649d45ff | `refdesk-model`: never compiled. Loaders, posing, picking and the shader are written; `render/mod.rs` (Renderer, Gpu, readback), tests and benchmarks are missing, so it cannot build |
| `wip/media` | 522d87ae | `refdesk-media` at `a5f2ddf` (salvaged 23 Dec from the worker's own final commit; the earlier `cc87dfd` snapshot lacked the demux files): animation, YUV frames and MP4/WebM demuxing, ~1,500 lines, not wired into `lib.rs`, never compiled. The worker hit the usage limit (429) right after committing, so no report or tests |

Merging: cherry-pick; only `Cargo.lock` should conflict (keep ours, let cargo add the new entries). Before the merge
the stubs in `refdesk-text` and `refdesk-render` stand in for the real thing.

**Then**
1. `refdesk`: the window (egui), command line, headless and live MCP `Host`, wiring in 3D, video, cut-out, PureRef.
2. Compare with the GTK version: exports, saves, shortcuts, `reference/gtk-tests`. A board saved here as version 1 must
   open in the GTK app.
3. Delete `reference/`, GTK packaging and CI steps, `install.sh` GTK parts; rewrite README, DEVELOPMENT, FORMAT, ROADMAP.
4. Third-party notices: IBM Plex (OFL), U2-Net model (Apache-2.0), LazyRef (MIT), SQLite, and what the open crates add.
5. By hand on a real desktop: pen, always on top, click-through, drag and drop, clipboard.
