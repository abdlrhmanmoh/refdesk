# Working on Refdesk

Work in small, reviewable changes. Protect existing boards first. Build and test locally; do not start or plan GitHub workflows.

## 1. Start with the current state

- Run `git status -sb` and `git log -1 --oneline`. Preserve unrelated work. Never reset, stash or overwrite someone else's changes to get a clean tree.
- Read [Status](docs/STATUS.md) for known problems and [Roadmap](docs/ROADMAP.md) for decisions and non-goals. A roadmap item is not permission to implement it.
- Check the [architecture rules](docs/ARCHITECTURE.md#rules) and [development guide](docs/DEVELOPMENT.md#build-and-test). Prefer the repository over old briefs. If the docs disagree with the code, verify the behavior and flag the difference.
- Identify what should change, what must stay the same and how to prove both. For work across several crates, give a short plan first. Ask before changing file compatibility, access permissions or the agreed scope.

## 2. Make one change at a time

1. Trace the behavior from the entry point to the crate that owns it. Look for a nearby test and an existing pattern before adding a new abstraction or dependency.
2. **Bug:** reproduce it and make a regression test fail for the expected reason before fixing it. **Feature:** specify an observable outcome and cover it with a test. If automation is impractical, record exact manual steps and the expected result.
3. Make the smallest coherent change. Keep unrelated refactors, formatting and dependency upgrades out of the diff. Fix shared behavior once, not separately in each client.
4. Run the focused test again, then the affected crate's tests. Review the diff before widening the scope. Never weaken a test, lint, crate boundary or WebAssembly check just to make it pass.

### Product rules

- Refdesk is an offline board. AI is optional and off by default. Conversations stay in the AI client; [comments belong on the board](docs/ROADMAP.md#working-with-an-ai-comments-not-a-chat). Never branch on an AI app's name.
- Keep controls minimal and wording plain. Get maintainer approval before adding a button. Do not add speculative settings.
- Preserve original assets, older boards and separate user/AI undo histories. Treat imported files as untrusted. Keep slow work off the window thread.

## 3. Test safely and proportionately

Run from the repository root. Use a fresh temporary profile for every test session. Keep the window and its test clients on the same profile. Use synthetic data or disposable copies: `REFDESK_HOME` does **not** protect a board passed by path.

```sh
# POSIX shell: run in a dedicated terminal and stop if setup fails.
work=$(mktemp -d) || exit 1
export REFDESK_HOME="$work/profile"
# Example: substitute the affected crate and test name.
cargo test --locked -p refdesk-core every_kind_reads_and_writes_its_own_fields
```

Check that the intended tests actually ran. Plain `cargo test` covers only the desktop app. Choose extra checks by what changed:

| Change | Evidence to collect |
| --- | --- |
| Board format, import or save | Read [Format](docs/FORMAT.md). Open an older fixture, edit, save and reopen a copy. Check a failed or malformed input leaves the original intact. |
| Desktop UI | Inspect a screenshot of the changed state. Try the relevant pointer and keyboard paths. A compile is not a visual check. |
| Rendering | Run `cargo test --locked -p refdesk-canvas --test same -- --nocapture`. Check for `skipped`: a missing GPU can look like a pass. |
| AI, MCP or file access | Check AI-off behavior, allowed and denied paths, and that one client cannot undo another's work. Use only test boards. |
| Web | Follow the [web tests](apps/refdesk-web/README.md#test). A WebAssembly compile alone does not exercise a browser. |
| Packaging | Run `python3 -m unittest discover -s packaging` and `python3 packaging/licenses.py`. Check the packaged version, notices, paths and checksums. |

For an end-to-end board check, use the same temporary shell. Create, reopen and render the bundled example. Both runs must succeed and `cmp` should report no differences:

```sh
cargo run --locked -p refdesk -- -b "$work/Camera.refdesk" --run examples/study.json --render "$work/first.png"
cargo run --locked -p refdesk -- -b "$work/Camera.refdesk" --render "$work/reopened.png"
cmp "$work/first.png" "$work/reopened.png"
```

## 4. Review before committing

Run all four checks locally before a commit. `cargo xtask ci` checks crate layers and WebAssembly; it needs the `wasm32-unknown-unknown` target. Report missing prerequisites or skipped coverage rather than claiming a pass.

```sh
cargo fmt --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo xtask ci
```

- Review `git status -sb`, `git diff` and `git diff --check`. Inspect new files separately. Stage only intended paths and review `git diff --cached` and `git diff --cached --check` before committing.
- Keep credentials, personal paths, private boards, logs and build outputs out of Git and release assets. Preserve third-party licenses and attribution.
- When work changes project status or a decision, update [Status](docs/STATUS.md#now) and [Roadmap](docs/ROADMAP.md) in the same commit. Record dropped plans and why. Put user-visible changes in [Changelog](CHANGELOG.md); keep implementation notes out of it.

## 5. Hand off without surprises

- Report what changed, what you verified, any skipped or failing checks, and what still needs a decision. Distinguish local edits, commits, pushes, installed builds, drafts and published releases.
- Check free space before large builds (`df -h .` on Linux). Prefer focused tests while iterating. Afterward, stop test processes and remove only temporary files you created. Do not routinely clear shared caches or discard builds someone needs.
- For a one-off packaging run, verify and retain the requested deliverables outside the disposable build tree before cleanup. `packaging/local.sh --reset` deletes the Ubuntu build environment; `cargo clean` can remove `target/dist`. See [Downloads](docs/DEVELOPMENT.md#downloads).
- Push, install, tag, publish, delete remote data or change repository visibility **only when explicitly requested**. A push is not a release. `packaging/local.sh` builds locally; `packaging/release.sh` also tags, pushes and publishes. Never use it as a test.
