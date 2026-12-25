//! Version 1: a header, the PNG files one after another, then the items.

use crate::{
    Affine, Bytes, DAMAGED, Entry, Found, Image, MAX_ITEMS, Note, Skipped, TOO_MANY, file_name,
    mul, point_bounds, text::plain, utf16,
};
use anyhow::{Context, Result, ensure};
use memchr::memmem::Finder;
use refdesk_core::{MAX_IMAGE, Rect};
use std::{collections::HashMap, sync::Arc};

const HEADER: usize = 224;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const IEND: &[u8] = b"\0\0\0\0IEND\xae\x42\x60\x82";
/// Pictures and references to them. A damaged file could claim one every four bytes.
const MAX_BLOCKS: usize = 1_000_000;
const MAX_CROP_POINTS: u32 = 100_000;
const NOTE_COLOR: &str = "#383b40";
/// The length in bytes of the UTF-16 class name that starts each kind of item.
const IMAGE_ITEM: u32 = 34;
const TEXT_ITEM: u32 = 32;

/// A stored PNG, or four bytes standing for a picture kept elsewhere.
struct Block<'a> {
    start: usize,
    /// For a reference: the id of the use whose file it shows, if not linked.
    link: u32,
    png: Option<&'a [u8]>,
    uses: Vec<usize>,
}

/// One place a picture is shown.
struct Use {
    id: u32,
    name: String,
    matrix: Affine,
    z: f64,
    crop: Option<Rect>,
}

struct Cursor<'a> {
    r: Bytes<'a>,
    at: usize,
}

impl<'a> Cursor<'a> {
    fn skip(&mut self, n: usize) -> Result<()> {
        self.at = self.at.checked_add(n).context(DAMAGED)?;
        Ok(())
    }
    fn u32(&mut self) -> Result<u32> {
        let v = self.r.u32(self.at)?;
        self.at += 4;
        Ok(v)
    }
    fn f64(&mut self) -> Result<f64> {
        let v = self.r.f64(self.at)?;
        self.at += 8;
        Ok(v)
    }
    fn string(&mut self) -> Result<&'a [u8]> {
        let n = self.u32()? as usize;
        let s = self.r.slice(self.at, n)?;
        self.at += n;
        Ok(s)
    }
    /// A string that may be absent.
    fn optional(&mut self) -> Result<Option<&'a [u8]>> {
        if self.r.u32(self.at)? == u32::MAX {
            self.at += 4;
            return Ok(None);
        }
        self.string().map(Some)
    }
    /// The linear part of a 3x3 matrix; the translation is stored apart.
    fn matrix(&mut self) -> Result<[f64; 4]> {
        let m = [0, 8, 24, 32].map(|o| self.r.f64(self.at + o));
        self.skip(48)?;
        let [a, b, c, d] = m;
        Ok([a?, b?, c?, d?])
    }
    /// Where a record ends: further on than `after`, and inside the file.
    fn end(&self, at: usize, after: usize) -> Result<usize> {
        let end = usize::try_from(self.r.u64(at)?)?;
        ensure!(end > after && end <= self.r.0.len(), DAMAGED);
        Ok(end)
    }
}

pub(crate) fn read(b: &[u8]) -> Result<(Vec<Found>, Skipped)> {
    let r = Bytes(b);
    let (mut blocks, after_pictures) = pictures(r)?;
    let mut c = Cursor {
        r,
        at: after_pictures,
    };
    let (mut uses, mut notes) = (Vec::new(), Vec::new());
    let mut note_count = 0;
    loop {
        match r.u32(c.at.checked_add(8).context(DAMAGED)?)? {
            TEXT_ITEM => read_notes(&mut c, None, 1, &mut notes, &mut note_count)?,
            IMAGE_ITEM => {
                ensure!(uses.len() < MAX_ITEMS, TOO_MANY);
                let (found, kids) = image_item(&mut c)?;
                let at = found.matrix;
                uses.push(found);
                read_notes(&mut c, Some(at), kids, &mut notes, &mut note_count)?;
            }
            _ => break,
        }
    }
    let skipped = place(&mut c, &mut blocks, &uses)?;
    emit(blocks, &uses, notes, skipped)
}

/// The blocks before the items, and where the items start. PureRef gives no
/// count, so the files are found by their PNG signatures.
fn pictures(r: Bytes) -> Result<(Vec<Block>, usize)> {
    let b = r.0;
    let (png, iend) = (Finder::new(PNG), Finder::new(IEND));
    let mut blocks = Vec::new();
    let mut at = HEADER;
    let reference = |blocks: &mut Vec<Block>, at: usize| -> Result<()> {
        ensure!(blocks.len() < MAX_BLOCKS, TOO_MANY);
        blocks.push(Block {
            start: at,
            link: r.u32(at)?,
            png: None,
            uses: Vec::new(),
        });
        Ok(())
    };
    // Each byte is searched once: the next search starts after what was found.
    while let Some(start) = b.get(at..).and_then(|rest| png.find(rest)).map(|i| at + i) {
        while start - at >= 4 {
            reference(&mut blocks, at)?;
            at += 4;
        }
        let end = start + iend.find(&b[start..]).context(DAMAGED)? + IEND.len();
        ensure!(blocks.len() < MAX_BLOCKS, TOO_MANY);
        blocks.push(Block {
            start,
            link: 0,
            png: Some(&b[start..end]),
            uses: Vec::new(),
        });
        at = end;
    }
    // The references after the last file end where the first item starts. A
    // link to id 32 or 34 reads like an item's header, so look at the name too.
    while !is_item(r, at)? {
        reference(&mut blocks, at)?;
        at += 4;
    }
    Ok((blocks, at))
}

/// Does a record with PureRef's class name start at `at`?
fn is_item(r: Bytes, at: usize) -> Result<bool> {
    let name = match r.u32(at + 8)? {
        IMAGE_ITEM => "GraphicsImageItem",
        TEXT_ITEM => "GraphicsTextItem",
        _ => return Ok(false),
    };
    let found = r.slice(at + 12, 2 * name.len());
    Ok(found.is_ok_and(|b| utf16(b) == name))
}

fn image_item(c: &mut Cursor) -> Result<(Use, u32)> {
    let start = c.at;
    c.skip(12 + IMAGE_ITEM as usize)?;
    // Some files have an extra zero here, and then no name after the source.
    let bare = c.r.u32(c.at)? == 0;
    if bare {
        c.skip(4)?;
    }
    let source = c.optional()?.unwrap_or_default();
    let name = if bare {
        "image".into()
    } else {
        let own = c.optional()?.unwrap_or_default();
        file_name(&utf16(if own.is_empty() { source } else { own }))
    };
    c.skip(8)?;
    let m = c.matrix()?;
    let (x, y) = (c.f64()?, c.f64()?);
    c.skip(8)?;
    let id = c.u32()?;
    let z = c.f64()?;
    c.matrix()?;
    c.skip(24)?;
    let n = c.u32()?;
    ensure!(n <= MAX_CROP_POINTS, DAMAGED);
    let mut points = Vec::new();
    for _ in 0..n {
        c.skip(4)?;
        points.push([c.f64()?, c.f64()?]);
    }
    let kids = c.r.u32(c.at + 21)?;
    // Behind all of it, so that no two items go over the same bytes.
    c.at = c.end(start, c.at)?;
    let found = Use {
        id,
        name,
        matrix: [m[0], m[1], m[2], m[3], x, y],
        z,
        crop: point_bounds(&points),
    };
    Ok((found, kids))
}

/// `count` text items and everything hung on them, depth first. A stack of our
/// own, so that deep nesting cannot overflow the thread's.
fn read_notes(
    c: &mut Cursor,
    parent: Option<Affine>,
    count: u32,
    out: &mut Vec<Found>,
    total: &mut usize,
) -> Result<()> {
    let mut stack = vec![(parent, count)];
    while let Some((parent, left)) = stack.last_mut() {
        if *left == 0 {
            stack.pop();
            continue;
        }
        *left -= 1;
        let parent = *parent;
        *total += 1;
        ensure!(*total <= MAX_ITEMS, TOO_MANY);

        let start = c.at;
        c.skip(12)?;
        c.skip(c.r.u32(start + 8)? as usize)?;
        let source = c.string()?;
        let m = c.matrix()?;
        let (x, y) = (c.f64()?, c.f64()?);
        c.skip(12)?;
        let z = c.f64()?;
        c.skip(11)?;
        // The background: colour kind, alpha, red, green, blue.
        let spec = c.r.u8(c.at)?;
        let alpha = c.r.u16(c.at + 1)?;
        let mut color = [0; 3];
        for (i, v) in color.iter_mut().enumerate() {
            *v = c.r.u16(c.at + 3 + 2 * i)? >> 8;
        }
        let kids = c.r.u32(c.at + 11)?;
        c.at = c.end(start, c.at)?;

        let local = [m[0], m[1], m[2], m[3], x, y];
        let world = parent.map_or(local, |p| mul(p, local));
        let text = plain(&utf16(source));
        if !text.is_empty() {
            // Colour kind 2 is HSV, which these three numbers do not describe.
            let color = if alpha > 0 && spec != 2 {
                format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
            } else {
                NOTE_COLOR.into()
            };
            out.push(Found {
                z,
                order: 0.,
                entry: Entry::Note(Note {
                    text,
                    color,
                    matrix: world,
                    group: None,
                }),
            });
        }
        if kids > 0 {
            stack.push((Some(world), kids));
        }
    }
    Ok(())
}

/// The closing table says which block each use shows. References without a
/// file hand their uses to the block they link to.
fn place(c: &mut Cursor, blocks: &mut [Block], uses: &[Use]) -> Result<Skipped> {
    c.string()?;
    let mut by_id = HashMap::new();
    for (i, u) in uses.iter().enumerate() {
        by_id.entry(u.id).or_insert(i);
    }
    for _ in 0..uses.len() {
        let id = c.r.u32(c.at)?;
        let start = c.r.u64(c.at + 4)?;
        c.skip(20)?;
        // Blocks were found front to back, so their starts are sorted.
        let block = blocks.binary_search_by_key(&start, |b| b.start as u64);
        if let (Ok(block), Some(&u)) = (block, by_id.get(&id)) {
            blocks[block].uses.push(u);
        }
    }
    let mut owners = HashMap::new();
    for (i, b) in blocks.iter().enumerate() {
        if let (Some(_), Some(&u)) = (b.png, b.uses.first()) {
            owners.entry(uses[u].id).or_insert(i);
        }
    }
    let mut skipped = Skipped::default();
    for i in 0..blocks.len() {
        if blocks[i].png.is_some() {
            continue;
        }
        let link = blocks[i].link;
        match owners.get(&link).filter(|_| link != u32::MAX) {
            Some(&owner) => {
                let moved = std::mem::take(&mut blocks[i].uses);
                blocks[owner].uses.extend(moved);
            }
            None => skipped.linked += 1,
        }
    }
    Ok(skipped)
}

fn emit(
    blocks: Vec<Block>,
    uses: &[Use],
    notes: Vec<Found>,
    mut skipped: Skipped,
) -> Result<(Vec<Found>, Skipped)> {
    let mut out = Vec::new();
    for (key, block) in blocks.into_iter().enumerate() {
        let Some(png) = block.png else { continue };
        if block.uses.is_empty() {
            continue;
        }
        if png.len() as u64 > MAX_IMAGE {
            skipped.damaged += block.uses.len();
            continue;
        }
        let data: Arc<[u8]> = png.into();
        out.extend(block.uses.iter().map(|&u| {
            let u = &uses[u];
            Found {
                z: u.z,
                order: 0.,
                entry: Entry::Image(Image {
                    key: key as i64,
                    data: data.clone(),
                    name: u.name.clone(),
                    matrix: u.matrix,
                    centred: true,
                    crop: u.crop,
                    opacity: 1.,
                    locked: false,
                    group: None,
                }),
            }
        }));
    }
    out.extend(notes);
    Ok((out, skipped))
}
