//! Moving and deleting the selection, with locks, hidden items and groups.
mod common;

use common::*;
use refdesk_engine::board::{Board, Op};
use tempfile::TempDir;

/// Rectangles 1 to 5. 1 is free, 2 locked, 3 hidden, 4 and 5 form a group with
/// 5 hidden.
fn board() -> (Board, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut board = common::board(&dir, false);
    let ops = (0..5).map(|n| rect(f64::from(n) * 100.));
    board.edit(ops.collect(), PERSON).unwrap();
    board
        .edit(vec![Op::Group { ids: vec![4, 5] }], PERSON)
        .unwrap();
    board
        .change(|items| {
            items[1].locked = true;
            items[2].hidden = true;
            items[4].hidden = true;
            Ok(())
        })
        .unwrap();
    board.selection = vec![1, 2, 3, 4, 5];
    (board, dir)
}

fn lefts(board: &Board) -> Vec<f64> {
    board.doc.items.iter().map(|i| i.bounds[0]).collect()
}

#[test]
fn a_drag_leaves_locked_and_lone_hidden_items_and_is_one_undo_step() {
    let (mut board, _dir) = board();
    let revision = board.doc.revision;
    board.begin();
    assert!(board.move_selected(3., 0.));
    assert!(board.move_selected(2., 0.));
    assert_eq!(lefts(&board), [5., 100., 200., 305., 405.]);
    // Nothing reaches the disk before the drag ends.
    assert_eq!(on_disk(&board).items[0].bounds[0], 0.);
    assert!(board.commit().unwrap());
    assert_eq!(board.doc.revision, revision + 1);
    assert_saved(&board);
    board.history(false).unwrap();
    assert_eq!(lefts(&board), [0., 100., 200., 300., 400.]);
}

#[test]
fn a_move_outside_a_drag_can_still_be_cancelled() {
    let (mut board, _dir) = board();
    assert!(board.move_selected(3., 0.));
    assert!(board.is_live());
    board.cancel();
    assert_eq!(lefts(&board), [0., 100., 200., 300., 400.]);
}

#[test]
fn nothing_moves_past_the_limits_or_when_there_is_nothing_to_move() {
    let (mut board, _dir) = board();
    assert!(!board.move_selected(1e30, 0.));
    assert!(!board.move_selected(f64::NAN, 0.));
    assert!(!board.move_selected(0., 0.));
    board.selection = vec![2, 3];
    assert!(!board.move_selected(5., 5.));
    board.selection.clear();
    assert!(!board.move_selected(5., 5.));
    assert!(!board.is_live());
    assert_eq!(lefts(&board), [0., 100., 200., 300., 400.]);
}

#[test]
fn delete_keeps_hidden_and_locked_items() {
    let (mut board, _dir) = board();
    assert_eq!(board.delete_selected().unwrap(), 2);
    let left: Vec<u64> = board.doc.items.iter().map(|i| i.id).collect();
    assert_eq!(left, [2, 3, 5]);
    assert_eq!(board.selection, [3, 5], "what is locked is let go of");
    assert_saved(&board);
    let revision = board.doc.revision;
    assert_eq!(board.delete_selected().unwrap(), 0);
    assert_eq!(board.doc.revision, revision);
    board.history(false).unwrap();
    assert_eq!(board.doc.items.len(), 5);
    board.begin();
    assert!(board.delete_selected().is_err());
}
