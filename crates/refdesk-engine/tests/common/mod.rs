//! Shared fixtures for the engine's tests.
#![allow(dead_code)]

use refdesk_core::{
    AssetKind, Assets, Item, Model, Picture, Shape,
    document::{Document, V2},
};
use refdesk_engine::{
    archive,
    board::{Board, By, Op},
};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
};
use tempfile::TempDir;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

pub const PERSON: By = By::PERSON;

/// A small picture whose bytes differ with `seed`.
pub fn png(seed: u8) -> Vec<u8> {
    let image = image::RgbImage::from_fn(8, 6, |x, y| image::Rgb([x as u8 * 30, y as u8, seed]));
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

pub fn note(x: f64, text: &str) -> Op {
    Op::Note {
        x,
        y: 0.,
        text: text.into(),
        width: None,
        height: None,
        color: "#ffe4a1".into(),
        size: 18.,
    }
}

pub fn rect(x: f64) -> Op {
    Op::Rect {
        bounds: [x, 10., 40., 30.],
        color: "#ff855e".into(),
        size: 3.,
    }
}

/// Add a picture from a file that is gone again afterwards.
pub fn add_picture(board: &mut Board, dir: &Path, seed: u8) -> u64 {
    let path = dir.join(format!("source-{seed}.png"));
    fs::write(&path, png(seed)).unwrap();
    let op = Op::Image {
        path: path.clone(),
        x: 0.1,
        y: 0.2,
        width: Some(100. / 3.),
    };
    let id = board.edit(vec![op], PERSON).unwrap()[0];
    fs::remove_file(path).unwrap();
    id
}

/// A video or model with stand-in bytes, which saving never decodes.
pub fn add_media(board: &mut Board, kind: AssetKind) -> u64 {
    let id = 0;
    let shape = match kind {
        AssetKind::Video => Shape::Video(Picture {
            asset: board.storage.add("mp4", b"a video").unwrap(),
            name: "clip.mp4".into(),
            pixels: Some([16, 9]),
            ..Picture::default()
        }),
        _ => Shape::Model(Box::new(Model {
            asset: board.storage.add("glb", b"a model").unwrap(),
            name: "cup.glb".into(),
            ..Model::default()
        })),
    };
    let item = Box::new(Item::new(
        id,
        shape,
        [0.3, 0.7, 160. / 7., 90. / 7.],
        "#ffe4a1",
        1.,
    ));
    board.edit(vec![Op::Put { item }], PERSON).unwrap()[0]
}

/// One of every kind of item, with coordinates that need all their digits.
pub fn add_everything(board: &mut Board, dir: &Path) {
    add_picture(board, dir, 1);
    let ops = vec![
        note(1. / 3., "Compare the edges"),
        Op::Stroke {
            points: (0..200)
                .map(|n| {
                    let t = f64::from(n);
                    [t * 0.7 + 1. / 3., (t * 0.1).sin() * 1234.567]
                })
                .collect(),
            pressure: (0..200).map(|n| 0.5 + n as f32 / 700.).collect(),
            color: "#ff855e".into(),
            size: 3.3,
        },
        Op::Arrow {
            points: [[690.1, 145.2], [510.3, 200.4]],
            color: "#ff855e".into(),
            size: 4.,
        },
        rect(1. / 7.),
        Op::Ellipse {
            bounds: [3.3, 4.4, 55.5, 66.6],
            color: "#ff855e".into(),
            size: 2.,
        },
    ];
    board.edit(ops, PERSON).unwrap();
    add_media(board, AssetKind::Video);
    add_media(board, AssetKind::Model);
    assert_eq!(board.doc.items.len(), 8);
    assert_eq!(board.doc.format, V2);
}

/// An empty packed board in `dir`, opened.
pub fn packed(dir: &Path) -> Board {
    let path = dir.join("Study.refdesk");
    let empty = Board::open(dir.join("empty")).unwrap();
    archive::create(&path, &empty).unwrap();
    Board::open(path).unwrap()
}

/// An empty board of the wanted kind.
pub fn board(dir: &TempDir, pack: bool) -> Board {
    if pack {
        packed(dir.path())
    } else {
        Board::open(dir.path().join("folder")).unwrap()
    }
}

/// What the disk holds, read without disturbing whoever edits it.
pub fn on_disk(board: &Board) -> Document {
    let fresh = Board::open_read_only(&board.root).unwrap();
    assert_eq!(fresh.lost, 0);
    fresh.doc.clone()
}

pub fn assert_saved(board: &Board) {
    assert_eq!(json(&on_disk(board)), json(&board.doc));
}

pub fn json(doc: &Document) -> serde_json::Value {
    serde_json::to_value(doc).unwrap()
}

/// The board without its id counter, which a refused edit may move on: numbers
/// are skipped, never used twice.
pub fn kept(board: &Board) -> serde_json::Value {
    let mut out = json(&board.doc);
    out.as_object_mut().unwrap().remove("next");
    out
}

/// The stored originals of every item, by asset key.
pub fn originals(board: &Board) -> Vec<(String, Vec<u8>)> {
    board
        .doc
        .items
        .iter()
        .filter_map(|i| i.asset())
        .map(|(kind, key)| (key.to_owned(), board.storage.bytes(kind, key).unwrap()))
        .collect()
}

/// Every file under `dir` that a save left unfinished.
pub fn leftovers(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(leftovers(&path));
        } else if path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".refdesk-save-")
        {
            out.push(path);
        }
    }
    out
}

pub fn files_in(dir: &Path) -> usize {
    fs::read_dir(dir).map_or(0, |d| d.count())
}

/// Hold the save thread where it is until the returned sender is used or dropped.
pub fn stall(board: &Board) -> mpsc::Sender<()> {
    let (go, wait) = mpsc::channel::<()>();
    board.after_save(move |_| {
        let _ = wait.recv();
    });
    go
}

/// Wait until the save thread has done everything queued so far.
pub fn fence(board: &Board) -> Option<String> {
    let (done, wait) = mpsc::channel();
    board.after_save(move |error| done.send(error).unwrap());
    wait.recv().unwrap()
}

/// Replace `board.json` in a packed board, keeping the layout Refdesk needs.
pub fn rewrite_document(path: &Path, change: impl FnOnce(&mut serde_json::Value)) {
    let mut zip = ZipArchive::new(Cursor::new(fs::read(path).unwrap())).unwrap();
    let mut change = Some(change);
    let mut out = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(&mut out);
    for n in 0..zip.len() {
        let mut entry = zip.by_index(n).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "board.json" {
            let mut doc = serde_json::from_slice(&data).unwrap();
            change.take().unwrap()(&mut doc);
            data = serde_json::to_vec(&doc).unwrap();
        }
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file(name, options).unwrap();
        writer.write_all(&data).unwrap();
    }
    writer.finish().unwrap();
    fs::write(path, out.into_inner()).unwrap();
}
