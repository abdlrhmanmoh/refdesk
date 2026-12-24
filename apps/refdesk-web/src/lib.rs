//! Refdesk as a page: the board widget of the desktop over a board in memory,
//! which the browser keeps. See the README beside this folder.

// The page only exists on the web; elsewhere there are only the tests, which do
// not use all of it.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

#[cfg(target_arch = "wasm32")]
mod app;
#[cfg(any(target_arch = "wasm32", test))]
mod bars;
#[cfg(any(target_arch = "wasm32", test))]
mod icons;
#[cfg(target_arch = "wasm32")]
mod kept;
#[cfg(any(target_arch = "wasm32", test))]
mod look;
#[cfg(any(target_arch = "wasm32", test))]
mod memory;
#[cfg(target_arch = "wasm32")]
mod page;
#[cfg(any(target_arch = "wasm32", test))]
mod props;
