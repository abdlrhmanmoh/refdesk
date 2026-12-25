//! Damaged and hostile files: an error or less content, never a panic, a hang
//! or unbounded memory. More seeds with `REFDESK_FUZZ`, see `hostile_input`.

#[path = "../../refdesk-core/tests/hostile_input/mod.rs"]
mod hostile_input;

use hostile_input::{Counting, Random, alone, damage};
use refdesk_pur::{Board, Entry, Image, MAX_ITEMS, Note, is_pur, note_item, read, to_item};
use rusqlite::{Connection, MAIN_DB};
use std::{sync::Arc, time::Instant};

#[global_allocator]
static MEMORY: Counting = Counting;

const V1: &[u8] = include_bytes!("fixtures/v1.pur");
const V2: &[u8] = include_bytes!("fixtures/v2.pur");
const MADE1: &[u8] = include_bytes!("fixtures/made1.pur");
const MADE2: &[u8] = include_bytes!("fixtures/made2.pur");

/// Turn every entry into an item, as the app will, with awkward sizes.
fn items(board: &Board, pixels: [u32; 2]) {
    assert!(board.entries.len() <= MAX_ITEMS);
    for entry in &board.entries {
        let item = match entry {
            Entry::Image(i) => to_item(i, "a.png", pixels),
            Entry::Note(n) => note_item(n, |text, size| [text.len() as f64 * size, size]),
        };
        item.valid().unwrap_or_else(|e| panic!("{e}: {item:?}"));
    }
}

#[test]
fn other_files_are_not_boards() {
    let _alone = alone();
    for bytes in [
        &b""[..],
        b"\0\0\0",
        b"\x89PNG\r\n\x1a\n0000000000000000",
        b"PK\x03\x04 a zip",
        b"\0\0\0\x08\x001\x00.\x001",
        &[0; 400],
        &[0xff; 400],
    ] {
        assert!(!is_pur(bytes));
        assert!(read(bytes).is_err());
    }
    for bytes in [V1, V2, MADE1, MADE2] {
        assert!(is_pur(bytes));
    }
}

#[test]
fn every_truncation_is_survived() {
    let _alone = alone();
    for (file, step) in [(V1, 1), (MADE1, 1), (V2, 13), (MADE2, 13)] {
        for end in (0..file.len()).step_by(step) {
            if let Ok(board) = read(&file[..end]) {
                items(&board, [64, 48]);
            }
        }
    }
    assert!(read(&V2[..V2.len() - 1]).is_err());
    assert!(read(&MADE1[..MADE1.len() / 2]).is_err());
}

#[test]
fn any_transform_gives_a_valid_item() {
    let _alone = alone();
    let values = [
        0.,
        -0.,
        1.,
        -1.,
        1e-300,
        1e300,
        f64::INFINITY,
        f64::NAN,
        3e7,
    ];
    let mut matrix = [1., 0., 0., 1., 0., 0.];
    let data: Arc<[u8]> = Arc::from(&b"x"[..]);
    for i in 0..6 {
        for j in 0..6 {
            for &a in &values {
                for &b in &values {
                    matrix[i] = a;
                    matrix[j] = b;
                    let image = Image {
                        key: 0,
                        data: data.clone(),
                        name: "x".into(),
                        matrix,
                        centred: i % 2 == 0,
                        crop: Some([a, b, 10., b.abs()]),
                        opacity: a,
                        locked: false,
                        group: None,
                    };
                    let note = Note {
                        text: "x".into(),
                        color: "#000000".into(),
                        matrix,
                        group: None,
                    };
                    for pixels in [[0, 0], [1, u32::MAX], [64, 48]] {
                        to_item(&image, "a.png", pixels).valid().unwrap();
                    }
                    note_item(&note, |_, _| [a, b]).valid().unwrap();
                    matrix = [1., 0., 0., 1., 0., 0.];
                }
            }
        }
    }
}

/// A version 1 file that is a header and then `body`.
fn version1(body: &[u8]) -> Vec<u8> {
    let mut file = vec![0; 224];
    file[..12].copy_from_slice(b"\0\0\0\x08\x001\x00.\x001\x000");
    file.extend_from_slice(body);
    file
}

/// A text item with `kids` items after it; `at` is where it starts.
fn text_item(at: usize, kids: u32) -> Vec<u8> {
    let mut item = vec![0; 8]; // where it ends, filled in below
    item.extend(32u32.to_be_bytes());
    item.extend("GraphicsTextItem".encode_utf16().flat_map(u16::to_be_bytes));
    // An empty string, then the matrix, place and colour.
    item.extend([0; 4 + 48 + 16 + 12 + 8 + 11 + 11]);
    item.extend(kids.to_be_bytes());
    let end = (at + item.len()) as u64;
    item[..8].copy_from_slice(&end.to_be_bytes());
    item
}

#[test]
fn version_1_counts_are_bounded() {
    let _alone = alone();
    let many_references = version1(&vec![0; 8 << 20]);
    let error = read(&many_references).err().unwrap().to_string();
    assert!(error.contains("too many"), "{error}");

    // Each note holds the next, far deeper than a thread's stack could follow.
    let mut nested = Vec::new();
    for _ in 0..MAX_ITEMS + 1 {
        nested.extend(text_item(224 + nested.len(), 1));
    }
    let error = read(&version1(&nested)).err().unwrap().to_string();
    assert!(error.contains("too many"), "{error}");

    // More children announced than the file holds.
    let greedy = text_item(224, u32::MAX);
    assert!(read(&version1(&greedy)).is_err());
}

#[test]
fn links_that_look_like_item_headers_are_still_links() {
    let _alone = alone();
    let mut body = b"\x89PNG\r\n\x1a\n\0\0\0\0IEND\xae\x42\x60\x82".to_vec();
    for link in 0..64u32 {
        body.extend(link.to_be_bytes());
    }
    body.extend(text_item(224 + body.len(), 0));
    body.extend([0; 16]); // the closing table's empty name
    let board = read(&version1(&body)).unwrap();
    assert_eq!(board.skipped.linked, 64);
}

#[test]
fn many_signatures_are_searched_once() {
    let _alone = alone();
    // Half a million pictures that are only a signature and an end, which a
    // search starting over for each would take minutes to get through.
    let mut body = Vec::new();
    for _ in 0..50_000 {
        body.extend(b"\x89PNG\r\n\x1a\n\0\0\0\0IEND\xae\x42\x60\x82");
        body.extend([1; 4000 / 10]);
    }
    let start = Instant::now();
    let _ = read(&version1(&body));
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

const SCHEMA: &str = "
CREATE TABLE items (name TEXT, z REAL, opacity REAL, locked INTEGER, parent INTEGER, sort_order BLOB, transform BLOB, id INTEGER PRIMARY KEY);
CREATE TABLE images (source TEXT, data BLOB, id INTEGER PRIMARY KEY);
CREATE TABLE items_images (image INTEGER, image_transform BLOB, image_bounds BLOB, id INTEGER PRIMARY KEY);
CREATE TABLE items_notes (text TEXT, background_color TEXT, id INTEGER PRIMARY KEY);
";

/// A version 2 file around the database `sql` makes.
fn version2(sql: &str) -> Vec<u8> {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(sql).unwrap();
    let mut db = db;
    let image = db.serialize(MAIN_DB).unwrap().to_vec();
    around(&image)
}

fn around(image: &[u8]) -> Vec<u8> {
    let mut header = b"\0\0\0\x06\x002\x00.\x001\0\0\0\0".to_vec();
    header.extend((image.len() as u64).to_be_bytes());
    header.extend([0; 4 + 4]);
    header.extend(100u32.to_be_bytes());
    header.extend([0; 100]);
    let cut = header.len();
    let mut file = header;
    file.extend(&image[cut..]);
    file.extend(&image[..cut]);
    file
}

/// SQLite takes no database of this size from memory.
#[test]
#[ignore = "takes 7 GB of memory; run with -- --ignored"]
fn a_board_of_more_than_2_gib_is_read() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(&format!(
        "{SCHEMA}
        INSERT INTO items (id) VALUES (1);
        INSERT INTO items_notes VALUES ('a', '#ffffff', 1);"
    ))
    .unwrap();
    let mut db = db;
    let mut image = db.serialize(MAIN_DB).unwrap().to_vec();
    // As after deleting pictures: pages at the end that nothing uses.
    image.resize((2 << 30) + 4096, 0);
    let file = around(&image);
    drop(image);
    assert_eq!(read(&file).unwrap().entries.len(), 1);
}

fn damaged(sql: &str) {
    let start = Instant::now();
    assert!(read(&version2(sql)).is_err(), "{sql}");
    assert!(
        start.elapsed().as_secs() < 5,
        "{:?}: {sql}",
        start.elapsed()
    );
}

#[test]
fn odd_values_are_skipped_or_read() {
    let _alone = alone();
    let board = read(&version2(&format!(
        "{SCHEMA}
        INSERT INTO items (id, parent, transform, sort_order, z, name) VALUES
            (1, 2, x'ff00', 7, 'high', x'00ff'), (2, 1, NULL, 'short', 1e999, NULL), (3, -1, 3.5, NULL, -1e999, 5);
        INSERT INTO images VALUES (NULL, zeroblob({}), 1), (7, 'text, not bytes', 2), (NULL, x'', 3), (x'ff', x'01', 4);
        INSERT INTO items_images VALUES (1, 'x', 'y', 1), (2, NULL, NULL, 2), (3, 1, 2, 3);
        INSERT INTO items_notes VALUES (12, 34, 1), (NULL, NULL, 2), ('a' || char(0) || 'b', '#zzzzzz', 3);",
        (64 << 20) + 1
    )))
    .unwrap();
    items(&board, [3, 3]);
    assert_eq!(board.entries.len(), 2, "the two notes with text");
    assert_eq!(board.skipped.damaged, 2);
    assert_eq!(board.skipped.linked, 1);
}

#[test]
fn a_schema_cannot_run_code() {
    let _alone = alone();
    // Views and virtual tables standing in for tables are not read.
    damaged(
        "CREATE VIEW items AS WITH RECURSIVE n(id) AS (SELECT 1 UNION ALL SELECT id + 1 FROM n) SELECT * FROM n;",
    );
    damaged(
        "CREATE VIRTUAL TABLE items USING fts5(name, z, opacity, parent, locked, sort_order, transform, id);",
    );
    damaged("CREATE TABLE other (id);");
    // Computed columns that would fill memory out of a tiny file.
    damaged(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, z, opacity, parent, locked, sort_order, transform,
             name AS (printf('%.*c', 3000000, 'x')));
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000)
         INSERT INTO items (id) SELECT i FROM n;",
    );
    damaged(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, z, opacity, parent, locked, sort_order, transform,
             name AS (zeroblob(1000000000)));
         INSERT INTO items (id) VALUES (1);",
    );
}

#[test]
fn rows_are_bounded() {
    let _alone = alone();
    let file = version2(&format!(
        "{SCHEMA}
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i <= {MAX_ITEMS})
        INSERT INTO items (id) SELECT i FROM n;"
    ));
    let error = read(&file).err().unwrap().to_string();
    assert!(error.contains("too many"), "{error}");
}

/// SQLite is no Rust and has an allocator of its own, which counts by itself.
fn sqlite_peak(reset: bool) -> usize {
    // SAFETY: a plain question, and no connection changes how it is counted.
    let bytes = unsafe { rusqlite::ffi::sqlite3_memory_highwater(reset.into()) };
    (bytes >> 20) as usize
}

#[test]
fn damaged_boards() {
    let test = alone();
    let files = [V1, V2, MADE1, MADE2];
    let damage = |file: &&[u8], random: &mut Random| hostile_input::damage(file, &[], random);
    sqlite_peak(true);
    test.survive("PureRef boards", 64, &files, 2000, damage, |_, file| {
        let Ok(board) = read(file) else {
            return false;
        };
        items(&board, [1 + file[file.len() / 2] as u32 * 90, 48]);
        true
    });
    assert!(sqlite_peak(true) < 16);
}

/// The database of a version 2 board, as it is before PureRef takes it apart.
fn database(file: &[u8]) -> Vec<u8> {
    let word = |at: usize| u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    let mut at = 4 + word(0) + 4 + 8;
    for _ in 0..3 {
        at += 4 + word(at);
    }
    let size = file.len() - at;
    [&file[size..], &file[at..size]].concat()
}

/// Damage inside the database, behind a header that is right.
#[test]
fn damaged_databases() {
    let test = alone();
    let files = [V2, MADE2].map(database);
    assert_eq!(read(&around(&files[0])).unwrap().entries.len(), {
        read(V2).unwrap().entries.len()
    });
    let damage = |file: &Vec<u8>, random: &mut Random| {
        let mut out = damage(file, &[16, 28, 100], random);
        // SQLite takes nothing shorter.
        out.resize(out.len().max(512), 0);
        around(&out)
    };
    sqlite_peak(true);
    test.survive("databases", 64, &files, 1500, damage, |_, file| {
        let board = read(file);
        board.is_ok_and(|board| {
            items(&board, [64, 48]);
            true
        })
    });
    assert!(sqlite_peak(true) < 16);
}

/// Picture items that end where the next one begins, while the name of each goes
/// on to the end of the file. To read them all is to read it once for each.
#[test]
fn version_1_items_do_not_share_their_bytes() {
    let test = alone();
    const LONG: usize = 50;
    let count = 60_000;
    let tail = 224 + count * LONG;
    let mut body = Vec::new();
    for n in 0..count {
        let start = 224 + n * LONG;
        body.extend(((start + LONG) as u64).to_be_bytes());
        body.extend(34u32.to_be_bytes());
        body.extend(
            "GraphicsImageItem"
                .encode_utf16()
                .flat_map(u16::to_be_bytes),
        );
        body.extend(((tail - start - LONG) as u32).to_be_bytes());
    }
    body.extend([0; 400]);
    let file = version1(&body);
    let read = test.bounded("shared bytes", 64, || read(&file));
    assert!(read.is_err());
}

/// One small picture that is on the board as often as anything can be.
#[test]
fn one_picture_used_very_often() {
    let test = alone();
    let file = version2(&format!(
        "{SCHEMA}
        INSERT INTO images VALUES ('a.png', zeroblob(1000000), 1);
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {MAX_ITEMS})
        INSERT INTO items (id, parent, name) SELECT i, i + 1, 'x' FROM n;
        INSERT INTO items_images (id, image) SELECT id, 1 FROM items WHERE id % 2 = 0;
        INSERT INTO items_notes (id, text) SELECT id, 'x' FROM items WHERE id % 2;"
    ));
    let board = test
        .bounded("one picture", 128, || read(&file))
        .unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(board.entries.len(), MAX_ITEMS);
}
