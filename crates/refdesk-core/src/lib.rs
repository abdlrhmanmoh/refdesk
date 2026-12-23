//! Board geometry, image decoding and read-only Refdesk projects.

pub mod archive;
mod assets;
mod board;
pub mod document;

pub use archive::PackedBoard;
pub use assets::{MAX_IMAGE, decode, valid_asset};
pub use board::*;
