//! The board model shared by every part of Refdesk: items, geometry, the
//! document and reading packed projects. No window, renderer or text layout.

pub mod archive;
pub mod arrange;
mod assets;
mod board;
pub mod document;
mod edit;
mod extra;
mod files;
mod json;
pub mod look;
pub mod selection;

pub use archive::PackedBoard;
pub use assets::{Assets, IMPORT_WIDTH, MAX_IMAGE, decode, picture_item, thumbnail, valid_asset};
pub(crate) use board::parse;
pub use board::*;
pub use edit::*;
pub use extra::Extra;
pub use files::*;
pub use json::json_fits;
