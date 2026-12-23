//! A damaged board's original is copied aside before the first save over it.
mod common;

use common::*;
use refdesk_engine::board::Board;
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// A saved board with one good note and one item no version can read, and the
/// file that holds it.
fn damaged(dir: &Path, pack: bool) -> (PathBuf, PathBuf) {
    let mut board = if pack {
        packed(dir)
    } else {
        Board::open(dir.join("folder")).unwrap()
    };
    board.edit(vec![note(0., "good")], PERSON).unwrap();
    let root = board.root.clone();
    drop(board);
    let break_it = |doc: &mut serde_json::Value| {
        doc["items"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": 9, "kind": "hologram"}));
    };
    let file = if pack {
        rewrite_document(&root, break_it);
        root.clone()
    } else {
        let file = root.join("board.json");
        let mut doc = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        break_it(&mut doc);
        fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
        file
    };
    (root, file)
}

fn copied_before_the_first_save(pack: bool, background: bool) {
    let dir = tempfile::tempdir().unwrap();
    let (root, file) = damaged(dir.path(), pack);
    let original = fs::read(&file).unwrap();
    // A copy from last time is not overwritten.
    let ext = file.extension().unwrap().to_string_lossy().into_owned();
    let stem = file.file_stem().unwrap().to_string_lossy().into_owned();
    let earlier = file.with_file_name(format!("{stem} (damaged copy).{ext}"));
    fs::write(&earlier, b"earlier").unwrap();

    let mut board = Board::open(root).unwrap();
    assert_eq!(board.lost, 1);
    if background {
        board.background_saves().unwrap();
        // Tidying up is not a save and must not touch the damaged file.
        board.idle();
        board.flush_saves().unwrap();
    }
    assert!(board.rescue_copy().is_none());
    assert!(fs::read(&file).unwrap() == original);
    board.edit(vec![note(50., "new")], PERSON).unwrap();
    board.checkpoint().unwrap();
    let copy = board.rescue_copy().unwrap().to_owned();
    assert_eq!(
        copy.file_name().unwrap(),
        &*format!("{stem} (damaged copy 2).{ext}")
    );
    assert!(fs::read(&copy).unwrap() == original);
    assert_eq!(fs::read(&earlier).unwrap(), b"earlier");
    board.edit(vec![note(90., "more")], PERSON).unwrap();
    board.history(false).unwrap();
    board.checkpoint().unwrap();
    assert!(fs::read(&copy).unwrap() == original);
    let copies = fs::read_dir(copy.parent().unwrap())
        .unwrap()
        .filter(|e| {
            let name = e.as_ref().unwrap().file_name();
            name.to_string_lossy().contains("(damaged copy")
        })
        .count();
    assert_eq!(copies, 2);
    assert_saved(&board);
}

/// When the copy cannot be kept, the damaged original is not saved over.
#[cfg(unix)]
#[test]
fn no_copy_means_no_save() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (root, file) = damaged(dir.path(), false);
    let original = fs::read(&file).unwrap();
    let mut board = Board::open(root.clone()).unwrap();
    let set = |mode| fs::set_permissions(&root, fs::Permissions::from_mode(mode)).unwrap();
    set(0o555);
    // Root may write anyway, and then there is nothing to test.
    if fs::write(root.join("probe"), b"").is_err() {
        assert!(board.edit(vec![note(50., "new")], PERSON).is_err());
        assert!(board.rescue_copy().is_none());
        assert!(fs::read(&file).unwrap() == original);
    }
    set(0o755);
}

#[test]
fn folder() {
    copied_before_the_first_save(false, false);
}
#[test]
fn packed_board() {
    copied_before_the_first_save(true, false);
}
#[test]
fn folder_in_the_background() {
    copied_before_the_first_save(false, true);
}
#[test]
fn packed_in_the_background() {
    copied_before_the_first_save(true, true);
}
