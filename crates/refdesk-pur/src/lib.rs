//! Reads PureRef boards (`.pur`), versions 1 and 2. Read only.
//!
//! The knowledge of the file format comes from LazyRef (MIT,
//! <https://github.com/achrllrogia45/LazyRef>, itself after DroidRef), by way of
//! the web version's `pur.js`, which this is a port of.

mod item;
mod text;
mod v1;
#[cfg(not(target_arch = "wasm32"))]
mod v2;
#[cfg(target_arch = "wasm32")]
mod v2 {
    use super::{Found, Skipped};
    use anyhow::{Result, bail};

    pub(crate) fn read(_bytes: &[u8]) -> Result<(Vec<Found>, Skipped)> {
        bail!("PureRef 2 boards need SQLite, which this build does not have")
    }
}

pub use item::{note_item, to_item};

use anyhow::{Context, Result, ensure};
use refdesk_core::Rect;
use std::{collections::HashMap, sync::Arc};

/// Most pictures and notes read from one board.
pub const MAX_ITEMS: usize = 100_000;
/// Longest picture name kept, in characters.
const MAX_NAME: usize = 255;
const DAMAGED: &str = "This PureRef file is damaged";
const TOO_MANY: &str = "This PureRef file has too many items";

/// An affine transform `[a, b, c, d, e, f]`: `x' = ax + cy + e`, `y' = bx + dy + f`.
pub type Affine = [f64; 6];
const IDENTITY: Affine = [1., 0., 0., 1., 0., 0.];

/// What a PureRef board holds.
pub struct Board {
    /// Back to front.
    pub entries: Vec<Entry>,
    pub skipped: Skipped,
}

/// What was on the board but is not in [`Board::entries`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    /// Pictures whose files are not inside the board.
    pub linked: usize,
    /// Drawings made in PureRef.
    pub drawings: usize,
    /// Pictures and notes with data that is too large or makes no sense.
    pub damaged: usize,
}

pub enum Entry {
    Image(Image),
    Note(Note),
}

/// One picture on the board; [`to_item`] turns it into an item.
#[derive(Clone, Debug)]
pub struct Image {
    /// Entries with the same key show the same file and share `data`.
    pub key: i64,
    /// The encoded file as stored in the board. Its format is not checked.
    pub data: Arc<[u8]>,
    pub name: String,
    /// Places the picture's pixels on the board.
    pub matrix: Affine,
    /// The matrix places the middle of the picture, not its top left corner.
    pub centred: bool,
    /// The visible part, in picture pixels measured from the middle.
    pub crop: Option<Rect>,
    pub opacity: f64,
    pub locked: bool,
    pub group: Option<u64>,
}

/// One text note; [`note_item`] turns it into an item.
#[derive(Clone, Debug)]
pub struct Note {
    /// Plain text, never empty, short enough for a Refdesk note.
    pub text: String,
    /// The note's background, `#rrggbb`.
    pub color: String,
    pub matrix: Affine,
    pub group: Option<u64>,
}

/// Does this look like the start of a PureRef board? The file begins with its
/// version number as a length-prefixed UTF-16 string such as `1.10` or `2.1`.
pub fn is_pur(bytes: &[u8]) -> bool {
    let Ok(n) = Bytes(bytes).u32(0).map(|n| n as usize) else {
        return false;
    };
    if !(6..=20).contains(&n) || n % 2 != 0 {
        return false;
    }
    let Some(version) = bytes.get(4..4 + n) else {
        return false;
    };
    let (pairs, _) = version.as_chunks::<2>();
    pairs
        .iter()
        .all(|[high, low]| *high == 0 && (low.is_ascii_digit() || *low == b'.'))
        && version[1].is_ascii_digit()
        && pairs.iter().any(|c| c[1] == b'.')
}

/// Read a whole board. Fails on anything that is not a PureRef board or is
/// damaged beyond reading; a board with nothing usable on it has no entries.
pub fn read(bytes: &[u8]) -> Result<Board> {
    ensure!(is_pur(bytes), "This is not a PureRef board");
    let r = Bytes(bytes);
    let n = r.u32(0)? as usize;
    let version = utf16(r.slice(4, n)?);
    let major = version
        .split('.')
        .next()
        .and_then(|v| v.parse::<u32>().ok());
    let (found, skipped) = if major.is_some_and(|v| v >= 2) {
        v2::read(bytes)?
    } else {
        v1::read(bytes)?
    };
    ensure!(found.len() <= MAX_ITEMS, TOO_MANY);
    Ok(finish(found, skipped))
}

/// An entry with its place in the stacking order.
struct Found {
    z: f64,
    /// Breaks ties between entries with the same `z`.
    order: f64,
    entry: Entry,
}

fn finish(mut found: Vec<Found>, mut skipped: Skipped) -> Board {
    found.retain(|f| {
        let matrix = match &f.entry {
            Entry::Image(i) => i.matrix,
            Entry::Note(n) => n.matrix,
        };
        let usable = matrix.iter().all(|v| v.is_finite());
        skipped.damaged += usize::from(!usable);
        usable
    });
    // Adding zero makes -0 and 0 equal; NaN must not upset the sort.
    let key = |v: f64| if v.is_finite() { v + 0. } else { 0. };
    found.sort_by(|a, b| {
        key(a.z)
            .total_cmp(&key(b.z))
            .then(key(a.order).total_cmp(&key(b.order)))
    });
    // PureRef's group ids are item ids; number them as the web version does.
    let mut groups = HashMap::new();
    let entries = found
        .into_iter()
        .map(|mut f| {
            let group = match &mut f.entry {
                Entry::Image(i) => &mut i.group,
                Entry::Note(n) => &mut n.group,
            };
            if let Some(g) = group {
                let next = 900_000 + groups.len() as u64;
                *g = *groups.entry(*g).or_insert(next);
            }
            f.entry
        })
        .collect();
    Board { entries, skipped }
}

/// Big-endian values at any position, never out of bounds.
#[derive(Clone, Copy)]
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn slice(self, at: usize, n: usize) -> Result<&'a [u8]> {
        at.checked_add(n)
            .and_then(|end| self.0.get(at..end))
            .context(DAMAGED)
    }
    fn array<const N: usize>(self, at: usize) -> Result<[u8; N]> {
        Ok(self.slice(at, N)?.try_into()?)
    }
    fn u8(self, at: usize) -> Result<u8> {
        Ok(self.array::<1>(at)?[0])
    }
    fn u16(self, at: usize) -> Result<u16> {
        self.array(at).map(u16::from_be_bytes)
    }
    fn u32(self, at: usize) -> Result<u32> {
        self.array(at).map(u32::from_be_bytes)
    }
    fn u64(self, at: usize) -> Result<u64> {
        self.array(at).map(u64::from_be_bytes)
    }
    fn f64(self, at: usize) -> Result<f64> {
        self.array(at).map(f64::from_be_bytes)
    }
}

fn utf16(bytes: &[u8]) -> String {
    let (pairs, _) = bytes.as_chunks::<2>();
    char::decode_utf16(pairs.iter().map(|&c| u16::from_be_bytes(c)))
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// The last part of a path written on any system, cut to a sensible length.
fn file_name(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    name.chars().take(MAX_NAME).collect()
}

/// `p` applied after `q`.
fn mul(p: Affine, q: Affine) -> Affine {
    [
        p[0] * q[0] + p[2] * q[1],
        p[1] * q[0] + p[3] * q[1],
        p[0] * q[2] + p[2] * q[3],
        p[1] * q[2] + p[3] * q[3],
        p[0] * q[4] + p[2] * q[5] + p[4],
        p[1] * q[4] + p[3] * q[5] + p[5],
    ]
}

/// The upright box around some points, or nothing if one of them is not a number.
fn point_bounds(points: &[[f64; 2]]) -> Option<Rect> {
    if !points.iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    refdesk_core::bounds(points.iter().map(|&[x, y]| [x, y, 0., 0.]))
}
