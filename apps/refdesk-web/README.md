# Refdesk on the web

The board of the desktop in a browser: add pictures, move, resize and crop them, draw, and write notes. The board stays in
the browser, on this computer; **Save** downloads it as a `.refdesk` file, the same as the desktop's, and **Open…** or
dropping one brings it back. Nothing is sent anywhere. What is missing is in [STATUS](../../docs/STATUS.md#on-the-web).

It needs WebGL 2 or WebGPU, and a browser from about 2023 on (WebAssembly with SIMD, Web Locks). The page says so when
something is missing. It has only been tested in Chromium.

## Build

```sh
rustup target add wasm32-unknown-unknown
cargo install trunk --locked --version 0.22.3   # once
cd apps/refdesk-web
trunk serve --release                           # or trunk build --release, into dist/
```

Python 3 is required for the post-build step. It puts Refdesk’s license and the dependency,
font and icon notices in `dist/licenses.zip`. Keep that archive alongside the page when hosting it.

Trunk downloads `wasm-bindgen`, at the version in `Cargo.lock`, and `wasm-opt`, at the one in `Trunk.toml`. If the second
takes too long, put `wasm-opt` from [binaryen](https://github.com/WebAssembly/binaryen/releases) on the `PATH`.

## Test

`cargo test -p refdesk-web` tests the board, the bar, and that the desktop's engine and the page open each other's files. The rest needs
the built page and a browser, with Node 20 or newer:

```sh
cd apps/refdesk-web/test
npm ci && npx playwright install chromium       # once
npm test                                        # with WebGL
REFDESK_GRAPHICS=webgpu npm test
```

The tests fail on any error in the console. Pictures of the page are left in `test/shots`. `desktop.refdesk` was written by the
desktop program (`refdesk -b … --import … --run …`), with fields and an item that it does not know.

## Host

Static files only. The address has to start with `https://` (or be `localhost`): browsers keep Web Locks and WebGPU from
others.

- Serve `.wasm` as `application/wasm` and `.js` as `text/javascript`, and compress both.
- The names of the files stay the same from one version to the next, so let browsers ask whether they are still current
  (`Cache-Control: no-cache`).
