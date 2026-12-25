# Working on Refdesk

For any AI or person who changes this repository. Read this first, then:

1. [docs/STATUS.md](docs/STATUS.md): where things stand, what is next, what is known to be wrong.
2. [docs/ROADMAP.md](docs/ROADMAP.md): plans, and what was decided against.
3. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#rules): the crates and the rules of the code.
4. [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md): building, testing, downloads, how AIs reach a board.

Notes and briefs outside this repository are history. Where they differ, these files count.

## Decided

- **No chat in Refdesk.** People talk with an AI in its own app; on the board they point at things with comments.
  [Why](docs/ROADMAP.md#working-with-an-ai-comments-not-a-chat).
- **Everything is built and tested on the owner's computer.** Do not start or plan GitHub workflows.
- **Minimal.** No new button, setting or option "in case someone wants it". A new button needs the owner's word.
- **No behavior that depends on the name of an AI app.**
- **Few, plain words** on screen and in these files.

## Before a commit

```sh
cargo fmt --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo xtask ci        # needs the target wasm32-unknown-unknown
```

- A fixed bug gets a test that failed before. Where the window changed, look at a picture of it as well.
- Set `REFDESK_HOME` to a temporary folder for any Refdesk you run: the owner's own window may be open.
- Push, install, tag or publish only when asked. `packaging/release.sh` publishes.

## Before you stop

When a decision was made or work was finished, update `STATUS.md` ("Now"), `ROADMAP.md` and, for what a person notices,
`CHANGELOG.md` in the same commit. A plan that was dropped is written down as dropped, with the reason.
