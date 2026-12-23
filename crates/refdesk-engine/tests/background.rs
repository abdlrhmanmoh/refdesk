//! The save thread. Every test holds it back with `stall` or waits for it with
//! `fence`, never for a length of time.
mod common;

use common::*;
use refdesk_engine::{board::Board, lock};
use std::{fs, thread};

fn quick_edits(pack: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut board = common::board(&dir, pack);
    add_picture(&mut board, dir.path(), 1);
    board.background_saves().unwrap();
    let before = json(&board.doc);
    let go = stall(&board);
    for n in 0..50 {
        board.edit(vec![rect(f64::from(n))], PERSON).unwrap();
    }
    board.history(false).unwrap();
    board.doc.view.zoom = 2.5;
    board.save().unwrap();
    assert!(board.save_pending());
    assert!(board.poll_save().is_none());
    assert_eq!(json(&on_disk(&board)), before);
    go.send(()).unwrap();
    assert_eq!(fence(&board), None);
    // One snapshot covered all of them.
    assert!(!board.poll_save().unwrap().unwrap());
    assert!(board.poll_save().is_none());
    assert!(!board.save_pending());
    assert_saved(&board);
    board.edit(vec![rect(999.)], PERSON).unwrap();
    board.flush_saves().unwrap();
    assert!(!board.save_pending());
    assert_saved(&board);
}

#[test]
fn quick_edits_collapse_folder() {
    quick_edits(false);
}
#[test]
fn quick_edits_collapse_packed() {
    quick_edits(true);
}

fn failure_is_reported(pack: bool) {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("work");
    fs::create_dir(&parent).unwrap();
    let mut board = if pack {
        packed(&parent)
    } else {
        Board::open(parent.join("folder")).unwrap()
    };
    add_picture(&mut board, dir.path(), 1);
    board.background_saves().unwrap();
    let file = if pack {
        board.root.clone()
    } else {
        board.root.join("board.json")
    };
    // The file is moved away, as by a program or a sync tool, then put back.
    let away = dir.path().join("away");
    fs::rename(&file, &away).unwrap();
    board.edit(vec![note(0., "kept")], PERSON).unwrap();
    assert!(fence(&board).is_some());
    assert!(board.poll_save().unwrap().is_err());
    assert!(board.flush_saves().is_err());
    assert!(board.checkpoint().is_err());
    assert_eq!(board.doc.items.len(), 2);
    assert!(board.can_undo());
    assert!(leftovers(dir.path()).is_empty());
    assert!(!file.exists());
    fs::rename(&away, &file).unwrap();
    board.save().unwrap();
    board.flush_saves().unwrap();
    assert_saved(&board);
    assert_eq!(originals(&board).len(), 1);
}

// Windows cannot rename a packed file away while it is open without sharing,
// but it can here: Rust opens files with delete sharing.
#[test]
fn a_failure_is_reported_and_nothing_is_lost_folder() {
    failure_is_reported(false);
}
#[test]
fn a_failure_is_reported_and_nothing_is_lost_packed() {
    failure_is_reported(true);
}

fn dropping(pack: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut board = common::board(&dir, pack);
    add_picture(&mut board, dir.path(), 1);
    board.background_saves().unwrap();
    for n in 0..20 {
        board.edit(vec![rect(f64::from(n))], PERSON).unwrap();
    }
    let root = board.root.clone();
    let expected = json(&board.doc);
    drop(board);
    // A program may exit right here.
    let fresh = Board::open(root).unwrap();
    assert_eq!(json(&fresh.doc), expected);
}

#[test]
fn dropping_the_board_finishes_queued_saves_folder() {
    dropping(false);
}
#[test]
fn dropping_the_board_finishes_queued_saves_packed() {
    dropping(true);
}

#[test]
fn a_drop_waiting_for_its_saves_keeps_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = common::board(&dir, false);
    board.background_saves().unwrap();
    let go = stall(&board);
    board.edit(vec![rect(1.)], PERSON).unwrap();
    let expected = json(&board.doc);
    let root = board.root.clone();
    let closing = thread::spawn(move || drop(board));
    assert!(lock::project(&root).is_err());
    go.send(()).unwrap();
    closing.join().unwrap();
    let fresh = Board::open(root).unwrap();
    assert_eq!(json(&fresh.doc), expected);
}

#[test]
fn a_save_callback_may_drop_the_last_owner_of_the_board() {
    use std::sync::{Arc, Mutex, mpsc};
    let dir = tempfile::tempdir().unwrap();
    let mut board = common::board(&dir, false);
    board.background_saves().unwrap();
    let shared = Arc::new(Mutex::new(board));
    let owner = shared.clone();
    let (done, wait) = mpsc::channel();
    let (go, held) = mpsc::channel::<()>();
    shared.lock().unwrap().after_save(move |_| {
        held.recv().unwrap();
        drop(owner);
        done.send(()).unwrap();
    });
    drop(shared);
    go.send(()).unwrap();
    wait.recv().unwrap();
}

#[test]
fn a_read_only_board_is_not_tidied_in_the_background() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = packed(dir.path());
    add_picture(&mut board, dir.path(), 1);
    let root = board.root.clone();
    drop(board);
    // The preview is stale, so there is something to tidy.
    let before = fs::read(&root).unwrap();
    let mut reader = Board::open_read_only(&root).unwrap();
    reader.background_saves().unwrap();
    reader.idle();
    reader.flush_saves().unwrap();
    assert!(fs::read(&root).unwrap() == before);
}
