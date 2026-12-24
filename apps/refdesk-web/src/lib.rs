//! The web shell: the shared board widget over a memory document.
//!
//! `?store=memory` in effect: dropped pictures live in RAM only, nothing
//! persists yet. Importing files by handle (IndexedDB) and OPFS thumbnails
//! come next; this shell exists to prove core/canvas/ui run in a browser.

// The page only exists on the web; elsewhere there are only the tests.
#[cfg(target_arch = "wasm32")]
mod app;
#[cfg(any(target_arch = "wasm32", test))]
mod memory;
