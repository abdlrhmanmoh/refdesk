//! Undo and redo across saves, and earlier versions.
mod common;

use common::*;
use refdesk_engine::board::{Board, HISTORY, Op};

/// Everything on the board that undo is about.
fn content(board: &Board) -> serde_json::Value {
    let doc = json(&board.doc);
    serde_json::json!([doc["items"], doc["navigation"]])
}

fn up_to_the_limit(pack: bool, background: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut board = common::board(&dir, pack);
    add_picture(&mut board, dir.path(), 1);
    let files = originals(&board);
    if background {
        board.background_saves().unwrap();
    }
    let check = |board: &Board| {
        board.flush_saves().unwrap();
        assert_saved(board);
    };
    let mut states = vec![content(&board)];
    for n in 0..HISTORY + 5 {
        let x = n as f64;
        match n % 7 {
            0 => board.edit(vec![rect(x)], PERSON).map(drop),
            1 => board
                .edit(vec![Op::Front { id: 1 }, note(x, "n")], PERSON)
                .map(drop),
            2 => {
                board.select(&[1], false);
                assert!(board.move_selected(1.5, 2.5));
                board.commit().map(drop)
            }
            3 => board.save_view(&format!("v{n}")),
            4 => {
                board.select(&[1], false);
                board.save_group(&format!("g{n}"))
            }
            5 => board.duplicate([3., 3.]).map(drop),
            _ => board.edit(vec![Op::Back { id: 1 }], PERSON).map(drop),
        }
        .unwrap();
        states.push(content(&board));
    }
    check(&board);
    let top = states.len() - 1;
    let mut revision = board.doc.revision;
    for step in 1..=HISTORY {
        board.history(false).unwrap();
        assert_eq!(content(&board), states[top - step], "undo {step}");
        assert_eq!(board.doc.revision, revision + 1);
        revision += 1;
        if step % 9 == 0 {
            check(&board);
        }
    }
    assert!(!board.can_undo());
    assert!(board.history(false).is_err());
    check(&board);
    for step in (0..HISTORY).rev() {
        board.history(true).unwrap();
        assert_eq!(content(&board), states[top - step], "redo {step}");
        if step % 9 == 0 {
            check(&board);
        }
    }
    assert!(!board.can_redo());
    assert!(board.history(true).is_err());
    check(&board);
    let kept = originals(&board);
    assert!(kept.iter().all(|f| *f == files[0]));
    // A new change ends what could be redone.
    board.history(false).unwrap();
    board.edit(vec![rect(1.)], PERSON).unwrap();
    assert!(!board.can_redo());
    check(&board);
}

#[test]
fn folder() {
    up_to_the_limit(false, false);
}
#[test]
fn packed_board() {
    up_to_the_limit(true, false);
}
#[test]
fn folder_in_the_background() {
    up_to_the_limit(false, true);
}

#[test]
fn restoring_a_version_keeps_the_board_as_it_was_including_its_color() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = common::board(&dir, false);
    board.set_background(Some("#111111")).unwrap();
    board.edit(vec![rect(0.)], PERSON).unwrap();
    board.keep_versions(&dir.path().join("data"));
    board.edit(vec![rect(100.)], PERSON).unwrap();
    let first = board.versions()[0].id;
    board.set_background(Some("#222222")).unwrap();
    board.edit(vec![rect(200.)], PERSON).unwrap();
    let now = board.doc.items.clone();
    assert_eq!(board.restore_version(first).unwrap(), 0);
    assert_eq!(board.doc.items.len(), 1);
    assert_eq!(board.doc.background.as_deref(), Some("#111111"));
    assert_saved(&board);
    // The board as it was before can be brought back whole.
    let kept = board.versions()[0].id;
    assert_eq!(board.restore_version(kept).unwrap(), 0);
    assert_eq!(board.doc.items, now);
    assert_eq!(board.doc.background.as_deref(), Some("#222222"));
    assert_saved(&board);
}

#[test]
fn restoring_only_a_color_keeps_the_old_one_as_a_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = common::board(&dir, false);
    board.set_background(Some("#111111")).unwrap();
    board.edit(vec![rect(0.)], PERSON).unwrap();
    board.keep_versions(&dir.path().join("data"));
    board.edit(vec![rect(100.)], PERSON).unwrap();
    board.history(false).unwrap();
    let first = board.versions()[0].id;
    board.set_background(Some("#222222")).unwrap();
    board.restore_version(first).unwrap();
    assert_eq!(board.doc.background.as_deref(), Some("#111111"));
    let kept = board.versions()[0].id;
    board.restore_version(kept).unwrap();
    assert_eq!(board.doc.background.as_deref(), Some("#222222"));
}
