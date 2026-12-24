//! Version 2: an SQLite database whose first bytes were moved to the end of the
//! file, behind a header of PureRef's own.

use crate::{
    Affine, Bytes, DAMAGED, Entry, Found, IDENTITY, Image, MAX_ITEMS, Note, Skipped, TOO_MANY,
    file_name, mul, point_bounds, text::plain,
};
use anyhow::{Context, Result, ensure};
use refdesk_core::{MAX_IMAGE, Rect};
use rusqlite::{Connection, OpenFlags, Row, config::DbConfig, limits::Limit, types::ValueRef};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    io::{self, Read},
    sync::Arc,
};
use tempfile::{NamedTempFile, TempPath};

/// Parents followed for one item, which also ends loops.
const MAX_DEPTH: usize = 64;
/// Progress calls, a thousand instructions apart, before a query is stopped.
/// A real board needs a small fraction; a schema built to loop needs more.
const MAX_PROGRESS: u32 = 50_000;
const NOTE_COLOR: &str = "#383b40";

/// SQLite takes no database over 2 GiB from memory, so it reads each from a
/// temporary file, which is gone whatever comes of it.
fn store(mut image: impl Read) -> io::Result<TempPath> {
    let mut file = NamedTempFile::new()?;
    io::copy(&mut image, file.as_file_mut())?;
    Ok(file.into_temp_path())
}

/// The database, and how many more bytes may be taken out of it. Crafted
/// files can make a few pages yield gigabytes; real ones store what they give.
struct Database {
    db: Connection,
    budget: Cell<usize>,
    /// Removed after `db` is closed, as fields are dropped in this order.
    _file: TempPath,
}

impl Database {
    fn open(file: TempPath, size: usize) -> Result<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut db = Connection::open_with_flags(&file, flags)?;
        let longest = size.saturating_add(1 << 20).min(256 << 20);
        for (limit, value) in [
            (Limit::SQLITE_LIMIT_LENGTH, longest as i32),
            (Limit::SQLITE_LIMIT_SQL_LENGTH, 100_000),
            (Limit::SQLITE_LIMIT_EXPR_DEPTH, 32),
            (Limit::SQLITE_LIMIT_COLUMN, 100),
            (Limit::SQLITE_LIMIT_COMPOUND_SELECT, 4),
            (Limit::SQLITE_LIMIT_FUNCTION_ARG, 8),
            (Limit::SQLITE_LIMIT_ATTACHED, 0),
            (Limit::SQLITE_LIMIT_TRIGGER_DEPTH, 1),
            (Limit::SQLITE_LIMIT_WORKER_THREADS, 0),
        ] {
            db.set_limit(limit, value)?;
        }
        for (config, value) in [
            (DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true),
            (DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false),
            (DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false),
            (DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false),
        ] {
            db.set_db_config(config, value)?;
        }
        db.execute_batch("PRAGMA temp_store = MEMORY; PRAGMA cell_size_check = ON;")?;
        let mut calls = 0;
        db.progress_handler(
            1000,
            Some(move || {
                calls += 1;
                calls > MAX_PROGRESS
            }),
        )?;
        Ok(Self {
            db,
            budget: Cell::new(size.saturating_mul(2).saturating_add(16 << 20)),
            _file: file,
        })
    }

    /// Run `sql` over an ordinary table. A missing table or column means there
    /// is nothing of that kind; a failure while reading means damage.
    fn each(
        &self,
        table: &str,
        sql: &str,
        mut f: impl FnMut(Columns) -> Result<()>,
    ) -> Result<bool> {
        // Virtual tables and views run code chosen by whoever made the file.
        let ordinary: i64 = self.db.query_row(
            "SELECT count(*) FROM sqlite_schema \
             WHERE type = 'table' AND name = ?1 AND sql LIKE 'CREATE TABLE %'",
            [table],
            |row| row.get(0),
        )?;
        if ordinary == 0 {
            return Ok(false);
        }
        let Ok(mut statement) = self.db.prepare(sql) else {
            return Ok(false);
        };
        let mut rows = statement.query([])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            count += 1;
            ensure!(count <= MAX_ITEMS, TOO_MANY);
            f(Columns {
                row,
                budget: &self.budget,
            })?;
        }
        Ok(true)
    }
}

/// The values of one row, whatever types the file gave them.
struct Columns<'a> {
    row: &'a Row<'a>,
    budget: &'a Cell<usize>,
}

impl<'a> Columns<'a> {
    fn value(&self, column: usize) -> Result<ValueRef<'a>> {
        let value = self.row.get_ref(column)?;
        if let ValueRef::Text(b) | ValueRef::Blob(b) = value {
            let left = self.budget.get().checked_sub(b.len()).context(DAMAGED)?;
            self.budget.set(left);
        }
        Ok(value)
    }
    fn int(&self, column: usize) -> Result<Option<i64>> {
        Ok(match self.value(column)? {
            ValueRef::Integer(v) => Some(v),
            _ => None,
        })
    }
    fn number(&self, column: usize) -> Result<Option<f64>> {
        Ok(match self.value(column)? {
            ValueRef::Integer(v) => Some(v as f64),
            ValueRef::Real(v) => Some(v),
            _ => None,
        })
    }
    fn bytes(&self, column: usize) -> Result<&'a [u8]> {
        Ok(match self.value(column)? {
            ValueRef::Text(b) | ValueRef::Blob(b) => b,
            _ => &[],
        })
    }
}

/// One row of `items`: what every kind of item has.
struct Node {
    name: String,
    z: f64,
    order: f64,
    opacity: f64,
    locked: bool,
    parent: Option<i64>,
    transform: Affine,
}

/// Qt values are kept as text with one character to a byte.
fn qt(raw: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(raw);
    text.strip_prefix('\u{feff}')
        .unwrap_or(&text)
        .chars()
        .map(|c| c.encode_utf16(&mut [0; 2])[0] as u8)
        .collect()
}

/// A serialized QTransform: its type number, then the nine values of the matrix.
fn transform(raw: &[u8]) -> Affine {
    let b = qt(raw);
    let r = Bytes(&b);
    if b.len() < 77 || r.u32(0).ok() != Some(80) {
        return IDENTITY;
    }
    [0, 1, 3, 4, 6, 7].map(|k| r.f64(5 + 8 * k).unwrap_or(f64::NAN))
}

/// The stacking order among equal `z`: a serialized BigRational.
fn order(raw: &[u8]) -> f64 {
    let b = qt(raw);
    if b.len() < 20 {
        return 0.;
    }
    fraction(Bytes(&b)).unwrap_or(0.)
}

fn fraction(r: Bytes) -> Result<f64> {
    // Skips the type name in front of the two numbers.
    let mut at = 9usize.checked_add(r.u32(5)? as usize).context(DAMAGED)?;
    let mut number = || -> Result<f64> {
        let sign = r.u32(at)? as i32;
        let limbs = r.u64(at + 4)?.min(999) as usize;
        let mut value = 0.;
        for k in (0..limbs).rev() {
            value = value * 4_294_967_296. + f64::from(r.u32(at + 12 + 4 * k)?);
        }
        at += 12 + 4 * limbs;
        Ok(if sign < 0 { -value } else { value })
    };
    let (a, b) = (number()?, number()?);
    Ok(if b != 0. { a / b } else { 0. })
}

/// The box around a serialized QPainterPath, which holds a picture's crop.
fn path_box(raw: &[u8]) -> Option<Rect> {
    let b = qt(raw);
    if b.len() < 13 {
        return None;
    }
    let r = Bytes(&b);
    let at = 9usize.checked_add(r.u32(5).ok()? as usize)?;
    let n = r.u32(at).ok()?;
    if !(1..=10_000).contains(&n) {
        return None;
    }
    let points = (0..n as usize)
        .map(|k| {
            Ok([
                r.f64(at.checked_add(8 + 20 * k).context(DAMAGED)?)?,
                r.f64(at.checked_add(16 + 20 * k).context(DAMAGED)?)?,
            ])
        })
        .collect::<Result<Vec<_>>>()
        .ok()?;
    point_bounds(&points)
}

/// `#rrggbb` or Qt's `#aarrggbb`, without the alpha.
fn color(value: &[u8]) -> String {
    match value.split_first() {
        Some((b'#', hex))
            if matches!(hex.len(), 6 | 8) && hex.iter().all(u8::is_ascii_hexdigit) =>
        {
            let rgb = String::from_utf8_lossy(&hex[hex.len() - 6..]);
            format!("#{}", rgb.to_ascii_lowercase())
        }
        _ => NOTE_COLOR.into(),
    }
}

/// Open the database hidden in the file.
fn database(b: &[u8]) -> Result<Database> {
    let r = Bytes(b);
    let length = |at: usize| -> Result<usize> {
        at.checked_add(4)
            .and_then(|v| v.checked_add(r.u32(at).ok()? as usize))
            .context(DAMAGED)
    };
    let mut at = length(0)?.checked_add(4).context(DAMAGED)?;
    let size = usize::try_from(r.u64(at)?)?;
    at = length(length(at.checked_add(8).context(DAMAGED)?)?)?;
    let cut = length(at)?;
    ensure!(
        size.checked_add(cut) == Some(b.len()) && size >= cut && size >= 512,
        DAMAGED
    );
    // The last `cut` bytes of the file are the start of the database.
    let file = store(b[size..].chain(&b[cut..size])).context("writing a temporary file")?;
    Database::open(file, size).context(DAMAGED)
}

pub(crate) fn read(b: &[u8]) -> Result<(Vec<Found>, Skipped)> {
    let db = database(b)?;
    // SQLite's own messages mean nothing to the person opening the board.
    query(&db).map_err(|e| {
        if e.is::<rusqlite::Error>() {
            e.context(DAMAGED)
        } else {
            e
        }
    })
}

fn query(db: &Database) -> Result<(Vec<Found>, Skipped)> {
    let mut nodes = HashMap::new();
    let has_items = db.each(
        "items",
        "SELECT id, name, z, opacity, parent, locked, \
         CAST(transform AS BLOB), CAST(sort_order AS BLOB) FROM items",
        |c| {
            if let Some(id) = c.int(0)? {
                let name = c.bytes(1)?;
                nodes.insert(
                    id,
                    Node {
                        name: String::from_utf8_lossy(name)
                            .chars()
                            .take(crate::MAX_NAME)
                            .collect(),
                        z: c.number(2)?.unwrap_or(0.),
                        opacity: c.number(3)?.unwrap_or(1.),
                        parent: c.int(4)?,
                        locked: c.number(5)?.is_some_and(|v| v != 0.),
                        transform: transform(c.bytes(6)?),
                        order: order(c.bytes(7)?),
                    },
                );
            }
            Ok(())
        },
    )?;
    ensure!(has_items, DAMAGED);

    let mut groups = HashSet::new();
    db.each("items_groups", "SELECT id FROM items_groups", |c| {
        groups.extend(c.int(0)?);
        Ok(())
    })?;
    let ancestors = |node: &Node| {
        std::iter::successors(
            node.parent.and_then(|id| nodes.get_key_value(&id)),
            |(_, n)| n.parent.and_then(|id| nodes.get_key_value(&id)),
        )
        .take(MAX_DEPTH)
    };
    let world = |node: &Node| {
        ancestors(node).fold(node.transform, |m, (_, parent)| mul(parent.transform, m))
    };
    let group = |node: &Node| {
        ancestors(node)
            .find(|(id, _)| groups.contains(*id))
            .map(|(&id, _)| id as u64)
    };

    let mut skipped = Skipped::default();
    db.each("items_drawings", "SELECT id FROM items_drawings", |_| {
        skipped.drawings += 1;
        Ok(())
    })?;

    let mut shown = Vec::new();
    db.each(
        "items_images",
        "SELECT id, image, CAST(image_transform AS BLOB), CAST(image_bounds AS BLOB) \
         FROM items_images",
        |c| {
            if let Some(node) = c.int(0)?.and_then(|id| nodes.get(&id)) {
                shown.push((
                    node,
                    c.int(1)?,
                    transform(c.bytes(2)?),
                    path_box(c.bytes(3)?),
                ));
            }
            Ok(())
        },
    )?;
    let files = files(db, shown.iter().filter_map(|s| s.1).collect())?;

    let mut out = Vec::new();
    for (node, image, placing, crop) in shown {
        let file = image.and_then(|key| Some((key, files.get(&key)?)));
        let (key, file) = match file {
            Some((key, File::Stored(data, source))) => (key, (data, source)),
            Some((_, File::Unusable)) => {
                skipped.damaged += 1;
                continue;
            }
            _ => {
                skipped.linked += 1;
                continue;
            }
        };
        let name = [&node.name, file.1]
            .into_iter()
            .find(|n| !n.is_empty())
            .map_or("image", String::as_str);
        out.push(Found {
            z: node.z,
            order: node.order,
            entry: Entry::Image(Image {
                key,
                data: file.0.clone(),
                name: name.into(),
                matrix: mul(world(node), placing),
                centred: false,
                crop,
                opacity: node.opacity,
                locked: node.locked,
                group: group(node),
            }),
        });
    }

    db.each(
        "items_notes",
        "SELECT id, CAST(text AS TEXT), CAST(background_color AS TEXT) FROM items_notes",
        |c| {
            let Some(node) = c.int(0)?.and_then(|id| nodes.get(&id)) else {
                return Ok(());
            };
            let text = plain(&String::from_utf8_lossy(c.bytes(1)?));
            if !text.is_empty() {
                out.push(Found {
                    z: node.z,
                    order: node.order,
                    entry: Entry::Note(Note {
                        text,
                        color: color(c.bytes(2)?),
                        matrix: world(node),
                        group: group(node),
                    }),
                });
            }
            Ok(())
        },
    )?;
    Ok((out, skipped))
}

/// A row of `images`. One with no data is a picture linked from outside.
enum File {
    /// The bytes, and the name of the file they came from.
    Stored(Arc<[u8]>, String),
    Linked,
    /// Too large, or not stored as bytes.
    Unusable,
}

/// The wanted pictures, in one pass so that no file is needed twice.
fn files(db: &Database, wanted: HashSet<i64>) -> Result<HashMap<i64, File>> {
    let mut files = HashMap::new();
    let sql = format!(
        "SELECT id, source, length(data), \
         CASE WHEN length(data) <= {MAX_IMAGE} THEN data END FROM images"
    );
    db.each("images", &sql, |c| {
        let Some(id) = c.int(0)?.filter(|id| wanted.contains(id)) else {
            return Ok(());
        };
        let file = match (c.int(2)?, c.value(3)?) {
            (None | Some(0), _) => File::Linked,
            (_, ValueRef::Blob(data)) => File::Stored(
                data.into(),
                file_name(&String::from_utf8_lossy(c.bytes(1)?)),
            ),
            _ => File::Unusable,
        };
        files.insert(id, file);
        Ok(())
    })?;
    Ok(files)
}
