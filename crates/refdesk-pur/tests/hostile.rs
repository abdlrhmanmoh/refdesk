//! Damaged and hostile files: an error or less content, never a panic, a hang
//! or unbounded memory.

use refdesk_pur::{Board, Entry, Image, MAX_ITEMS, Note, is_pur, note_item, read, to_item};
use rusqlite::{Connection, MAIN_DB};
use std::{sync::Arc, time::Instant};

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
    let file = version2(&format!(
        "{SCHEMA}
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i <= {MAX_ITEMS})
        INSERT INTO items (id) SELECT i FROM n;"
    ));
    let error = read(&file).err().unwrap().to_string();
    assert!(error.contains("too many"), "{error}");
}

/// Xorshift, so that a failure can be repeated.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

fn overwrite(file: &mut [u8], random: &mut Random) {
    let len = file.len();
    // Half of the changes go to the start of the file, where version 2 keeps
    // its own header and version 1 its first picture.
    let at = if random.below(4) == 0 {
        random.below(200.min(len))
    } else {
        random.below(len)
    };
    let value: u64 = [
        0,
        1,
        0x7f,
        0xff,
        0xffff,
        0x7fff_ffff,
        0xffff_ffff,
        u64::MAX,
        len as u64,
        len as u64 - 1,
        0x7ff0_0000_0000_0000,
        0x7fef_ffff_ffff_ffff,
        random.below(100_000) as u64,
    ][random.below(13)];
    match random.below(5) {
        0 => file[at] ^= 1 << random.below(8),
        1 => file[at] = random.below(256) as u8,
        n => {
            let width = [2, 4, 8][n - 2];
            let end = (at + width).min(len);
            file[at..end].copy_from_slice(&value.to_be_bytes()[8 - width..][..end - at]);
        }
    }
}

fn mutate(seed: &[u8], random: &mut Random) -> Vec<u8> {
    let mut file = seed.to_vec();
    for _ in 0..1 + random.below(6) {
        if file.len() < 16 {
            break;
        }
        match random.below(12) {
            0 => file.truncate(random.below(file.len())),
            1 => {
                let at = random.below(file.len());
                let end = (at + 1 + random.below(64)).min(file.len());
                file.drain(at..end);
            }
            2 => {
                let from = random.below(file.len());
                let part = file[from..(from + 1 + random.below(300)).min(file.len())].to_vec();
                let at = random.below(file.len());
                file.splice(at..at, part);
            }
            _ => overwrite(&mut file, random),
        }
    }
    file
}

fn fuzz(rounds: usize) {
    let seeds = [V1, V2, MADE1, MADE2];
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let (mut opened, mut slowest) = ([0; 4], std::time::Duration::ZERO);
    for round in 0..rounds {
        let which = round % seeds.len();
        let file = mutate(seeds[which], &mut random);
        let start = Instant::now();
        if let Ok(board) = read(&file) {
            items(&board, [1 + random.below(5000) as u32, 48]);
            opened[which] += 1;
        }
        slowest = slowest.max(start.elapsed());
    }
    println!("{rounds} inputs, opened {opened:?} of each seed, slowest {slowest:?}");
    // Enough must get through for the deeper code to have been reached.
    assert!(opened.iter().all(|&n| n > rounds / 100), "{opened:?}");
}

#[test]
fn mutated_boards_are_survived() {
    fuzz(4_000);
}

#[test]
#[ignore = "long; run with --release -- --ignored"]
fn many_mutated_boards_are_survived() {
    fuzz(400_000);
}
