//! Every kind of item survives moving, saving and reopening.
mod common;

use common::*;
use refdesk_core::{Item, Shape};
use refdesk_engine::board::{Board, Op};

fn points(item: &Item) -> Vec<[f64; 2]> {
    match &item.shape {
        Shape::Stroke { points, .. } => points.clone(),
        Shape::Arrow { points } => points.to_vec(),
        _ => vec![],
    }
}

fn drag(board: &mut Board) {
    board.select_all();
    board.begin();
    // Many small steps, as a pointer makes them.
    for _ in 0..37 {
        assert!(board.move_selected(0.1, -0.7 / 3.));
    }
    assert!(board.commit().unwrap());
}

fn roundtrip(pack: bool, background: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut board = board(&dir, pack);
    if background {
        board.background_saves().unwrap();
    }
    add_everything(&mut board, dir.path());
    // Turned items too.
    let ids: Vec<u64> = board.doc.items.iter().map(|i| i.id).collect();
    let turns = ids.iter().map(|&id| Op::Rotate {
        id,
        degrees: Some(33.3),
    });
    board.edit(turns.collect(), PERSON).unwrap();
    let before = board.doc.items.clone();
    drag(&mut board);
    for (old, new) in before.iter().zip(board.doc.items.iter()) {
        assert!((new.bounds[0] - old.bounds[0] - 3.7).abs() < 1e-9);
        assert_eq!(new.bounds[2..], old.bounds[2..]);
        assert_eq!(points(new).len(), points(old).len());
    }
    let files = originals(&board);
    let moved = board.doc.items.clone();
    board.checkpoint().unwrap();
    assert_saved(&board);
    let root = board.root.clone();
    drop(board);

    let mut board = Board::open(root).unwrap();
    assert_eq!(board.lost, 0);
    assert_eq!(board.doc.items.len(), moved.len());
    for (old, new) in moved.iter().zip(board.doc.items.iter()) {
        assert_eq!(new.bounds, old.bounds, "item {}", old.id);
        assert_eq!(points(new), points(old), "item {}", old.id);
    }
    assert_eq!(board.doc.items, moved);
    assert_eq!(originals(&board), files);
    // And once more, from the reopened board.
    drag(&mut board);
    board.checkpoint().unwrap();
    assert_eq!(on_disk(&board).items, board.doc.items);
}

#[test]
fn folder() {
    roundtrip(false, false);
}
#[test]
fn packed_board() {
    roundtrip(true, false);
}
#[test]
fn folder_in_the_background() {
    roundtrip(false, true);
}
#[test]
fn packed_in_the_background() {
    roundtrip(true, true);
}
