//! The pause after a save that had to copy the whole board. Tests set a pause
//! that only a mistake would sit out.
mod common;

use common::*;
use refdesk_engine::{board::Board, platform};
use std::{
    fs,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const PAUSE: Duration = Duration::from_secs(20);
/// Far more than a save of these small boards takes.
const SOON: Duration = Duration::from_secs(8);

/// A board that has just been saved in the background, so that the next
/// automatic save pauses.
fn just_saved(dir: &tempfile::TempDir, pack: bool) -> Board {
    let mut board = common::board(dir, pack);
    board.background_saves_with(|_, _| PAUSE).unwrap();
    board.edit(vec![rect(0.)], PERSON).unwrap();
    assert_eq!(fence(&board), None);
    while board.poll_save().is_some() {}
    board
}

/// Wait for what is queued without asking it to hurry; `None` if it pauses.
fn saved_soon(board: &Board) -> Option<Option<String>> {
    let (done, wait) = mpsc::channel();
    board.after_save(move |error| {
        let _ = done.send(error);
    });
    wait.recv_timeout(SOON).ok()
}

#[test]
fn changes_during_the_pause_stay_unsaved_and_go_in_one_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = just_saved(&dir, true);
    let before = json(&on_disk(&board));
    for n in 1..20 {
        board.edit(vec![rect(f64::from(n))], PERSON).unwrap();
        thread::sleep(Duration::from_millis(10));
    }
    assert!(board.save_pending());
    assert!(board.poll_save().is_none());
    assert_eq!(json(&on_disk(&board)), before);
    board.hurry_saves();
    assert_eq!(saved_soon(&board), Some(None));
    assert!(board.poll_save().unwrap().is_ok());
    assert!(board.poll_save().is_none(), "one save for all");
    assert!(!board.save_pending());
    assert_saved(&board);
}

#[test]
fn the_save_goes_by_itself_when_the_pause_is_over() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = common::board(&dir, true);
    let pause = Duration::from_millis(200);
    let (ended, end) = mpsc::channel();
    board
        .background_saves_with(move |_, _| {
            let _ = ended.send(Instant::now());
            pause
        })
        .unwrap();
    for n in 0..2 {
        board.edit(vec![rect(f64::from(n))], PERSON).unwrap();
        assert_eq!(saved_soon(&board), Some(None));
    }
    assert_saved(&board);
    let [first, second] = [end.recv().unwrap(), end.recv().unwrap()];
    assert!(second - first >= pause);
}

#[test]
fn what_someone_waits_for_does_not_pause() {
    for pack in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let start = Instant::now();
        let mut board = just_saved(&dir, pack);
        // Ctrl+S, also when an automatic save is pausing already.
        board.edit(vec![rect(1.)], PERSON).unwrap();
        board.request_save().unwrap();
        assert_eq!(saved_soon(&board), Some(None));
        assert_saved(&board);
        // Going on to something else.
        board.edit(vec![rect(2.)], PERSON).unwrap();
        board.flush_saves().unwrap();
        assert_saved(&board);
        // Letting go of the board.
        board.edit(vec![rect(3.)], PERSON).unwrap();
        let (root, expected) = (board.root.clone(), json(&board.doc));
        drop(board);
        assert!(start.elapsed() < PAUSE);
        assert_eq!(json(&Board::open(root).unwrap().doc), expected);
    }
}

#[test]
fn after_a_failed_save_the_next_one_does_not_pause() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = just_saved(&dir, true);
    let away = dir.path().join("away");
    fs::rename(&board.root, &away).unwrap();
    board.edit(vec![rect(1.)], PERSON).unwrap();
    board.hurry_saves();
    assert!(saved_soon(&board).unwrap().is_some());
    assert!(board.poll_save().unwrap().is_err());
    fs::rename(&away, &board.root).unwrap();
    board.edit(vec![rect(2.)], PERSON).unwrap();
    assert_eq!(saved_soon(&board), Some(None));
    assert_saved(&board);
}

#[test]
fn only_a_packed_board_that_cannot_be_cloned_counts_as_copied() {
    for pack in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut board = common::board(&dir, pack);
        let (say, said) = mpsc::channel();
        board
            .background_saves_with(move |copied, _| {
                say.send(copied).unwrap();
                Duration::ZERO
            })
            .unwrap();
        board.edit(vec![rect(1.)], PERSON).unwrap();
        board.flush_saves().unwrap();
        let copies = pack && platform::clone_beside(&board.root).unwrap().1;
        assert_eq!(said.recv().unwrap(), copies);
        // Nothing to write, so nothing was copied.
        board.save().unwrap();
        board.flush_saves().unwrap();
        assert!(!said.recv().unwrap());
    }
}
