//! Turning a PureRef board into `NAME.refdesk`, all or nothing.

use anyhow::{Context, Result, bail};
use refdesk_core::{AssetKind, Item, MAX_IMAGE};
use refdesk_engine::{archive, assets, board::Board, lock};
use std::{
    collections::HashMap,
    fmt, fs, io,
    path::{Path, PathBuf},
};

/// What was on the PureRef board and is not on the converted one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// Places that showed a picture which cannot be decoded.
    pub unreadable: usize,
    /// Pictures and notes the reader could make no sense of.
    pub damaged: usize,
    /// Pictures whose files are not inside the board.
    pub linked: usize,
    pub drawings: usize,
}

impl LeftOut {
    /// For the person; `None` when everything came over.
    pub fn sentence(&self) -> Option<String> {
        (*self != Self::default()).then(|| format!("Left out of the PureRef board: {self}"))
    }
}

impl fmt::Display for LeftOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts = [
            (self.unreadable, "unreadable picture", ""),
            (self.damaged, "damaged picture or note", ""),
            (
                self.linked,
                "linked picture",
                " (their files are not inside the board)",
            ),
            (self.drawings, "drawing", ""),
        ];
        let parts: Vec<String> = parts
            .iter()
            .filter(|(n, ..)| *n > 0)
            .map(|&(n, what, why)| match n {
                1 => format!("1 {what}{}", why.replace("their files are", "its file is")),
                _ => format!("{n} {what}s{why}"),
            })
            .collect();
        f.write_str(&parts.join(", "))
    }
}

/// Why a PureRef board was not converted.
#[derive(Debug)]
pub enum Refused {
    /// The name the new board would get is taken.
    Exists(PathBuf),
    /// Not a board the reader understands.
    BadPur,
    /// Nothing on it could be brought over.
    Nothing(LeftOut),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exists(dest) => write!(f, "{} already exists", dest.display()),
            Self::BadPur => f.write_str("Cannot read this PureRef board"),
            Self::Nothing(left) => write!(f, "Nothing could be converted: {left}"),
        }
    }
}

impl std::error::Error for Refused {}

/// Convert `path` into the packed file `NAME.refdesk` beside it, which must not
/// exist, and open that. The board is built in a private temporary folder, so a
/// failure leaves nothing behind. Pictures that cannot be read are left out.
pub fn convert(path: &Path) -> Result<(Board, LeftOut)> {
    let dest = path.with_extension("refdesk");
    // Only to fail early; `archive::create` is what never overwrites.
    if fs::symlink_metadata(&dest).is_ok() {
        bail!(Refused::Exists(dest));
    }
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let pur = refdesk_pur::read(&bytes).map_err(|e| match e.root_cause().is::<io::Error>() {
        // The board may be fine, and saving it again would not help.
        true => e,
        false => e.context(Refused::BadPur),
    })?;
    drop(bytes);

    let stage = tempfile::tempdir()?;
    let mut fresh = Board::open(stage.path().to_path_buf())?;
    let mut left = LeftOut {
        damaged: pur.skipped.damaged,
        linked: pur.skipped.linked,
        drawings: pur.skipped.drawings,
        ..LeftOut::default()
    };
    let mut items = Vec::new();
    // Its key and size, once for each file. `None` for one that could not be read.
    let mut stored: HashMap<i64, Option<(String, [u32; 2])>> = HashMap::new();
    for entry in &pur.entries {
        match entry {
            refdesk_pur::Entry::Image(image) => {
                if let std::collections::hash_map::Entry::Vacant(e) = stored.entry(image.key) {
                    let pixels = || image_dimensions(&image.data).unwrap_or([1, 1]);
                    e.insert(store(&fresh, image)?.map(|key| (key, pixels())));
                }
                match &stored[&image.key] {
                    Some((key, pixels)) => {
                        items.push(refdesk_pur::to_item(image, key, *pixels));
                    }
                    None => left.unreadable += 1,
                }
            }
            refdesk_pur::Entry::Note(note) => {
                items.push(refdesk_pur::note_item(note, |text, size| {
                    let layout = refdesk_text::layout(text, 400.);
                    let scale = size / 18.;
                    [f64::from(layout.w) * scale, f64::from(layout.h) * scale]
                }));
            }
        }
    }
    if items.is_empty() && left != LeftOut::default() {
        bail!(Refused::Nothing(left));
    }
    for item in &mut items {
        item.id = fresh.alloc();
    }
    let count = items.len();
    *fresh.doc.items_mut() = items;

    let lock = lock::project(&dest)?;
    // Sets the format the items need and never replaces anything.
    archive::create(&dest, &fresh).with_context(|| format!("creating {}", dest.display()))?;
    let board = Board::open_locked(lock)?;
    eprintln!(
        "converted {count} pictures and notes into {}",
        dest.display()
    );
    if let Some(sentence) = left.sentence() {
        eprintln!("{sentence}");
    }
    Ok((board, left))
}

/// Put one picture's file into the board and return its key, or `None` when the
/// picture is at fault. Other failures, such as a full disk, are errors.
fn store(board: &Board, image: &refdesk_pur::Image) -> Result<Option<String>> {
    let why = match assets::import_bytes(&board.storage, &image.name, &image.data, None) {
        Ok(items) => match items.first().and_then(Item::asset) {
            Some((AssetKind::Image, key)) => return Ok(Some(key.to_owned())),
            _ => "it is not a picture".to_owned(),
        },
        Err(e)
            if image.data.len() as u64 <= MAX_IMAGE
                && refdesk_core::decode(&image.data).is_ok() =>
        {
            return Err(e).with_context(|| format!("importing pur picture {}", image.name));
        }
        Err(e) => format!("{e:#}"),
    };
    eprintln!("left out picture {}: {why}", image.name);
    Ok(None)
}

pub(crate) fn image_dimensions(bytes: &[u8]) -> Option<[u32; 2]> {
    let reader = image::ImageReader::new(io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.into_dimensions().ok().map(|(w, h)| [w, h])
}
