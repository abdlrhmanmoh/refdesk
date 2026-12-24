//! Writing the container, to a file or to memory: the immutable files first and
//! the four entries of [`TAIL`] at the end.
use super::{CLOSED, FORMAT, FORMAT_2, Index, MAX_DOC, MIME, TAIL};
use crate::{
    AssetKind, Assets, Extra, Item, Shape, decode,
    document::{Document, V2},
    thumbnail,
};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    collections::{BTreeSet, HashSet},
    io::{Seek, Write},
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

/// Files a board refers to, sorted so that the same board packs the same way.
pub type Files = BTreeSet<(AssetKind, String)>;

/// Every file the items need, including originals behind cut-outs.
pub fn files_of<'a>(items: impl IntoIterator<Item = &'a Item>) -> Files {
    items
        .into_iter()
        .flat_map(Item::assets)
        .map(|(kind, key)| (kind, key.to_owned()))
        .collect()
}

/// Every file of a board: what its items need, and what a newer version's fields
/// name. Which of the latter are really files is not known, so they may be
/// missing.
pub fn files_of_board(doc: &Document) -> Files {
    let mut files = files_of(doc.items.iter());
    let named = doc.extras().flat_map(Extra::files);
    files.extend(named.map(|(kind, key)| (kind, key.to_owned())));
    files
}

/// Leaves out missing files that no item shows. Originals behind cut-outs only
/// matter for touching them up again, so a missing one does not make the board
/// unsavable.
pub fn keep_available(files: &mut Files, doc: &Document, has: impl Fn(AssetKind, &str) -> bool) {
    let main: HashSet<&str> = doc
        .items
        .iter()
        .filter_map(|i| i.asset())
        .map(|(_, key)| key)
        .collect();
    files.retain(|(kind, key)| main.contains(key.as_str()) || has(*kind, key));
}

/// Ids of items whose stills belong in the project.
pub fn poster_ids(doc: &Document) -> BTreeSet<u64> {
    if doc.format != V2 {
        return BTreeSet::new();
    }
    doc.items
        .iter()
        .filter(|i| matches!(i.asset(), Some((AssetKind::Video | AssetKind::Model, _))))
        .map(|i| i.id)
        .collect()
}

fn put<W: Write + Seek>(w: &mut ZipWriter<W>, name: &str, data: &[u8]) -> Result<()> {
    w.start_file(
        name,
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .unix_permissions(0o644),
    )?;
    w.write_all(data)?;
    Ok(())
}

/// A new archive with only its type in it.
pub fn start<W: Write + Seek>(out: W) -> Result<ZipWriter<W>> {
    let mut w = ZipWriter::new(out);
    put(&mut w, "mimetype", MIME)?;
    Ok(w)
}

/// Add a file, and the preview of a picture.
pub fn add_file<W: Write + Seek>(
    w: &mut ZipWriter<W>,
    src: &dyn Assets,
    kind: AssetKind,
    key: &str,
    original: &[u8],
) -> Result<()> {
    put(w, &format!("{}{key}", kind.folder()), original)?;
    // A picture that cannot be decoded must not stop the board from saving.
    if kind == AssetKind::Image
        && let Some(t) = src
            .thumb(key)
            .or_else(|| thumbnail(&decode(original).ok()?).ok())
    {
        put(w, &format!("thumbnails/{key}.png"), &t)?;
    }
    Ok(())
}

/// Copy a file and its preview as they are stored in `old`. A damaged picture then
/// does not stop the board from saving, and stays for whoever can repair it.
pub fn copy_file<W: Write + Seek>(
    w: &mut ZipWriter<W>,
    old: &Index,
    kind: AssetKind,
    key: &str,
) -> Result<()> {
    let mut reader = old.reader.lock().unwrap();
    let zip = reader.as_mut().context(CLOSED)?;
    let file = format!("{}{key}", kind.folder());
    let preview = (kind == AssetKind::Image).then(|| format!("thumbnails/{key}.png"));
    for name in [Some(file), preview].into_iter().flatten() {
        if let Some(n) = zip.index_for_name(&name) {
            w.raw_copy_file(zip.by_index_raw(n)?)?;
        }
    }
    Ok(())
}

pub fn add_posters<W: Write + Seek>(
    w: &mut ZipWriter<W>,
    src: &dyn Assets,
    doc: &Document,
    ids: &BTreeSet<u64>,
) -> Result<()> {
    for item in doc.items.iter().filter(|i| ids.contains(&i.id)) {
        if let Some(png) = src.poster(item, 0) {
            put(w, &format!("posters/{}.png", item.id), &png)?;
        }
    }
    Ok(())
}

/// `data` is the document as JSON and `png` its preview.
pub fn add_tail<W: Write + Seek>(
    w: &mut ZipWriter<W>,
    doc: &Document,
    data: &[u8],
    png: &[u8],
    preview_revision: u64,
) -> Result<()> {
    ensure!(data.len() as u64 <= MAX_DOC, "board.json exceeds 128 MiB");
    let format = if doc.format == V2 { FORMAT_2 } else { FORMAT };
    let info = json!({"format":format,"document":"board.json","revision":doc.revision,"preview":"preview.png","preview_revision":preview_revision,"images":"images/","thumbnails":"thumbnails/","sketch_index":"sketches/paths.json"});
    let paths = doc
        .items
        .iter()
        .filter(|i| i.is_path() || matches!(i.shape, Shape::Rect))
        .collect::<Vec<_>>();
    put(w, TAIL[0], &serde_json::to_vec_pretty(&info)?)?;
    put(w, TAIL[1], data)?;
    put(w, TAIL[2], &serde_json::to_vec(&paths)?)?;
    put(w, TAIL[3], png)
}

/// A whole new archive with only the files the board uses, and `preview` of what
/// is on it. Items whose file is missing or damaged are left out, and how many is
/// returned.
pub fn create<W: Write + Seek>(
    out: W,
    src: &dyn Assets,
    mut doc: Document,
    preview: impl FnOnce(&Document) -> Vec<u8>,
) -> Result<(W, usize)> {
    let mut w = start(out)?;
    let mut lost = HashSet::new();
    for (kind, key) in files_of_board(&doc) {
        match src.bytes(kind, &key) {
            Ok(original) => add_file(&mut w, src, kind, &key, &original)?,
            Err(_) => drop(lost.insert(key)),
        }
    }
    let lost = doc.leave_out(&lost);
    doc.format = doc.needed_format().into();
    add_posters(&mut w, src, &doc, &poster_ids(&doc))?;
    let data = serde_json::to_vec(&doc)?;
    add_tail(&mut w, &doc, &data, &preview(&doc), doc.revision)?;
    Ok((w.finish()?, lost))
}
