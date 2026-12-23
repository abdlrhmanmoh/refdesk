# Refdesk on the web (spike)

The shared `refdesk-ui` widget over a memory document: drop pictures
anywhere to put them on the board, pan/zoom/drag as on the desktop.
Nothing persists yet — no OPFS and no file handles; a reload
starts empty. This shell proves `refdesk-core`, `refdesk-canvas` and
`refdesk-ui` run in a browser; persistence is the next step.

## Build

```sh
cargo install trunk --locked   # once
cd apps/refdesk-web
trunk build --release          # -> dist/
```

Trunk drives `wasm-bindgen` at the version pinned in `Cargo.lock`.
`wasm-opt` is currently off (`data-wasm-opt="0"` in `index.html`)
because trunk's download of binaryen timed out here; re-enable with
`data-wasm-opt="z"` once it is installed. Serve `dist/` over http(s)
or localhost —
`file://` cannot work (wasm streaming compilation and workers need a
secure context).

## Hosting

Static files only; no server code. Requirements, as in the Craft
suite's hosting notes:

- Serve `.wasm` as `application/wasm` and `.js` as `text/javascript`,
  or streaming compilation is disabled.
- Compress `.wasm`/`.js` (gzip or brotli) at the server or CDN.
- `Cross-Origin-Opener-Policy: same-origin` and
  `Cross-Origin-Embedder-Policy: require-corp` are forwarded for
  parity with threaded builds; this build uses no `SharedArrayBuffer`
  and works without them.
