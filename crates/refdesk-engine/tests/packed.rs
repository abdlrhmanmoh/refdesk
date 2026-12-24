//! Packed boards keep every original byte for byte, and an interrupted save
//! never harms the last good board.
mod common;

use common::*;
use refdesk_core::{AssetKind, Assets, PackedBoard};
use refdesk_engine::{
    archive::{self, Package},
    board::{Board, Op},
};
use std::{fs, path::Path};

/// Every picture ever added is on the board as it was, or not on it at all.
fn check(board: &Board, expected: &[(String, Vec<u8>)]) {
    let images = |files: Vec<(String, Vec<u8>)>| {
        let mut out: Vec<_> = files
            .into_iter()
            .filter(|(key, _)| AssetKind::Image.valid(key))
            .collect();
        out.sort();
        out
    };
    assert_eq!(images(originals(board)), images(expected.to_vec()));
    let disk = PackedBoard::open(&board.root).unwrap();
    for (key, bytes) in images(expected.to_vec()) {
        assert!(disk.image(&key).unwrap() == bytes, "{key} on disk");
        assert!(disk.thumb(&key).is_some());
    }
}

fn members(path: &Path) -> (usize, usize) {
    let (storage, ..) = Package::open(path.to_owned()).unwrap();
    let images = fs::File::open(storage.path()).unwrap();
    let zip = zip::ZipArchive::new(images).unwrap();
    let count = |prefix: &str| {
        zip.file_names()
            .filter(|n| n.as_ref().is_ok_and(|n| n.starts_with(prefix)))
            .count()
    };
    (count("images/"), count("videos/"))
}

/// As when the board is let go of.
fn tidy(board: &mut Board) {
    board.background_saves().unwrap();
    board.checkpoint().unwrap();
}

#[test]
fn update_rewrite_compaction_and_undo_keep_originals() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = packed(dir.path());
    let first = add_picture(&mut board, dir.path(), 1);
    add_picture(&mut board, dir.path(), 2);
    let both = originals(&board);
    assert_eq!(both[0].1, png(1));
    assert_eq!(both[1].1, png(2));
    // An update leaves the files in front where they were.
    let before = fs::read(&board.root).unwrap();
    board.edit(vec![note(0., "beside them")], PERSON).unwrap();
    let after = fs::read(&board.root).unwrap();
    let tail = |bytes: &[u8]| {
        bytes
            .windows(13)
            .position(|w| w == b"manifest.json")
            .unwrap()
            - 30
    };
    assert_eq!(after[..tail(&before)], before[..tail(&before)]);
    check(&board, &both);

    // A video that leaves the board makes it version 1 again: a full rewrite.
    add_media(&mut board, AssetKind::Video);
    board.history(false).unwrap();
    assert_eq!(members(&board.root), (2, 0));
    check(&board, &both);
    board.history(true).unwrap();
    assert_eq!(members(&board.root), (2, 1));
    let video = originals(&board)
        .into_iter()
        .find(|(key, _)| key.ends_with(".mp4"))
        .unwrap();
    assert_eq!(video.1, b"a video");
    board.history(false).unwrap();

    // The last save takes out what only undo needs, and undo still has it.
    board.edit(vec![Op::Delete { id: first }], PERSON).unwrap();
    tidy(&mut board);
    assert_eq!(members(&board.root).0, 1);
    check(&board, &both[1..]);
    board.history(false).unwrap();
    board.flush_saves().unwrap();
    check(&board, &both);
    board.history(true).unwrap();
    board.checkpoint().unwrap();

    // An autosave leaves it in the file; an earlier session may have ended so.
    board.history(false).unwrap();
    board.flush_saves().unwrap();
    board.edit(vec![Op::Delete { id: first }], PERSON).unwrap();
    board.flush_saves().unwrap();
    assert_eq!(members(&board.root).0, 2);
    let root = board.root.clone();
    drop(board);
    let mut board = Board::open(root).unwrap();
    tidy(&mut board);
    assert_eq!(members(&board.root).0, 1);
    check(&board, &both[1..]);
}

#[test]
fn a_new_poster_rewrites_everything_and_keeps_originals() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = packed(dir.path());
    add_picture(&mut board, dir.path(), 1);
    let video = add_media(&mut board, AssetKind::Video);
    let files = originals(&board);
    let poster = |board: &Board| board.storage.poster(board.get(video).unwrap(), 0);
    board.storage.set_poster(video, &png(10)).unwrap();
    board.edit(vec![rect(0.)], PERSON).unwrap();
    assert_eq!(poster(&board).unwrap(), png(10));
    // A newer still survives an autosave and lands with the next manual save.
    board.storage.set_poster(video, &png(11)).unwrap();
    board.edit(vec![rect(1.)], PERSON).unwrap();
    assert_eq!(poster(&board).unwrap(), png(11));
    board.request_save().unwrap();
    assert_eq!(poster(&board).unwrap(), png(11));
    let reopened = Board::open_read_only(&board.root).unwrap();
    assert_eq!(poster(&reopened).unwrap(), png(11));
    check(&board, &files);
    assert_eq!(originals(&reopened), files);
}

/// A paste that reuses a file the board no longer shows, while the save thread
/// is about to drop that file.
#[test]
fn a_paste_during_compaction_keeps_its_picture() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = packed(dir.path());
    let id = add_picture(&mut board, dir.path(), 1);
    board.select(&[id], false);
    let clip = board.copy().unwrap();
    assert_eq!(board.delete_selected().unwrap(), 1);
    let root = board.root.clone();
    drop(board);
    let mut board = Board::open(root).unwrap();
    board.background_saves().unwrap();
    let go = stall(&board);
    board.request_last_save().unwrap();
    board.paste(&clip, None).unwrap();
    go.send(()).unwrap();
    board.flush_saves().unwrap();
    check(&board, &[(clip.files[0].key.clone(), png(1))]);
    assert_saved(&board);
}

/// Offsets worth cutting at: around every member boundary and all through.
fn offsets(bytes: &[u8]) -> Vec<usize> {
    let mut out: Vec<usize> = (0..bytes.len()).step_by(bytes.len() / 97 + 1).collect();
    for (at, _) in bytes
        .windows(4)
        .enumerate()
        .filter(|(_, w)| matches!(*w, b"PK\x03\x04" | b"PK\x01\x02" | b"PK\x05\x06"))
    {
        out.extend([at.saturating_sub(1), at, at + 4, at + 30]);
    }
    out.extend((1..=30).map(|n| bytes.len() - n));
    out.retain(|&n| n < bytes.len());
    out.sort_unstable();
    out.dedup();
    out
}

/// A save writes a copy beside the board and renames it into place, so cutting it
/// short at any byte leaves that copy half written and the board as it was. A
/// board that was itself cut short is refused and left alone.
#[test]
fn a_save_cut_short_anywhere_never_harms_the_last_good_board() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = packed(dir.path());
    add_picture(&mut board, dir.path(), 1);
    let root = board.root.clone();
    let old = fs::read(&root).unwrap();
    let old_doc = json(&board.doc);
    add_picture(&mut board, dir.path(), 2);
    let new = fs::read(&root).unwrap();
    let new_doc = json(&board.doc);
    let files = originals(&board);
    drop(board);

    let cut = dir.path().join("cut");
    fs::create_dir(&cut).unwrap();
    let path = cut.join("Study.refdesk");
    let half = cut.join(".refdesk-save-interrupted");
    for n in offsets(&new) {
        fs::write(&path, &old).unwrap();
        fs::write(&half, &new[..n]).unwrap();
        let board = Board::open_read_only(&path).unwrap();
        assert_eq!(json(&board.doc), old_doc, "cut at {n}");
        assert!(originals(&board) == files[..1], "cut at {n}");

        fs::write(&path, &new[..n]).unwrap();
        assert!(Board::open(path.clone()).is_err(), "cut at {n}");
        assert!(fs::read(&path).unwrap() == new[..n], "cut at {n}");
    }
    // The next save works with the half-written copy still there.
    fs::write(&path, &old).unwrap();
    let mut board = Board::open(path.clone()).unwrap();
    board.edit(vec![rect(0.)], PERSON).unwrap();
    assert_saved(&board);
    fs::write(&path, &new).unwrap();
    assert_eq!(json(&Board::open_read_only(&path).unwrap().doc), new_doc);
}

/// The overwrite of a packed board while this process, and another reader,
/// have it open. On Windows this needs a rename with POSIX semantics, so the
/// test is what shows that `platform::replace` works on NTFS.
#[test]
fn saving_replaces_a_file_that_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = packed(dir.path());
    add_picture(&mut board, dir.path(), 1);
    let files = originals(&board);
    let reader = PackedBoard::open(&board.root).unwrap();
    let plain = fs::File::open(&board.root).unwrap();
    for n in 0..5 {
        // The board's own index holds the file the last save renamed into place.
        board.edit(vec![rect(f64::from(n))], PERSON).unwrap();
        board.request_save().unwrap();
        assert_saved(&board);
    }
    // A full rewrite replaces it too.
    add_media(&mut board, AssetKind::Video);
    board.history(false).unwrap();
    assert_saved(&board);
    tidy(&mut board);
    check(&board, &files);
    assert!(leftovers(dir.path()).is_empty());
    // Readers still see the file they opened.
    assert!(reader.image(&files[0].0).unwrap() == files[0].1);
    drop(plain);

    let copy = dir.path().join("Copy.refdesk");
    archive::create(&copy, &board).unwrap();
    assert!(archive::create(&copy, &board).is_err());
}

/// Change one byte of the first member that starts with `magic`, after it.
fn damage(root: &Path, magic: &[u8]) {
    let mut bytes = fs::read(root).unwrap();
    let mut found = bytes.windows(magic.len());
    let at = found.position(|w| w == magic).unwrap();
    bytes[at + magic.len()] ^= 1;
    fs::write(root, bytes).unwrap();
}

#[test]
fn a_damaged_preview_does_not_stop_saving() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = packed(dir.path());
    add_picture(&mut board, dir.path(), 1);
    board.checkpoint().unwrap();
    let root = board.root.clone();
    drop(board);
    damage(&root, b"preview.png\x89PNG");
    let mut board = Board::open(root.clone()).unwrap();
    // Only looked around, as when a window is closed.
    board.doc.view.zoom = 3.;
    board.checkpoint().unwrap();
    assert_saved(&board);
    drop(board);

    damage(&root, b"preview.png\x89PNG");
    let mut board = Board::open(root).unwrap();
    board.edit(vec![note(0., "x")], PERSON).unwrap();
    let mut zip = zip::ZipArchive::new(fs::File::open(&board.root).unwrap()).unwrap();
    let mut preview = Vec::new();
    std::io::Read::read_to_end(&mut zip.by_name("preview.png").unwrap(), &mut preview).unwrap();
    image::load_from_memory(&preview).unwrap();
}

/// A picture whose file is gone or damaged costs that picture, not the copy.
#[test]
fn a_lost_picture_does_not_stop_save_as() {
    for pack in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut board = common::board(&dir, pack);
        for seed in 1..=2 {
            add_picture(&mut board, dir.path(), seed);
        }
        board.edit(vec![note(0., "saves")], PERSON).unwrap();
        let root = board.root.clone();
        let first = board.doc.items[0].asset().unwrap().1.to_owned();
        drop(board);
        if pack {
            damage(&root, &[b"images/", first.as_bytes(), b"\x89PNG"].concat());
        } else {
            fs::remove_file(root.join("images").join(first)).unwrap();
        }
        let board = Board::open(root).unwrap();
        let copy = dir.path().join("Copy.refdesk");
        archive::create(&copy, &board).unwrap();
        let copy = Board::open(copy).unwrap();
        assert_eq!((copy.lost, copy.doc.items.len()), (0, 2));
        assert_eq!(originals(&copy)[0].1, png(2));
    }
}

/// Taking a deleted picture out writes all others anew, a damaged one as it is.
#[test]
fn a_damaged_picture_does_not_stop_the_last_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = packed(dir.path());
    let ids = [1, 2, 3].map(|seed| add_picture(&mut board, dir.path(), seed));
    let files = originals(&board);
    let root = board.root.clone();
    drop(board);
    let magic = [b"images/", files[0].0.as_bytes(), b"\x89PNG"].concat();
    damage(&root, &magic);
    let mut board = Board::open(root.clone()).unwrap();
    board.edit(vec![Op::Delete { id: ids[1] }], PERSON).unwrap();
    board.checkpoint().unwrap();
    assert_eq!(members(&root).0, 2);
    let last = files[2].clone();
    assert_eq!(
        board.storage.bytes(AssetKind::Image, &last.0).unwrap(),
        last.1
    );
    let mut kept = png(1);
    kept[4] ^= 1;
    let stored = fs::read(&root).unwrap();
    assert!(stored.windows(kept.len()).any(|w| w == kept));
}
