//! Undo is separate: the person and each AI take back their own changes, and
//! never overwrite newer work by another.
mod common;

use common::*;
use refdesk_engine::board::{Board, By, HISTORY, Layer, Left, Op};
use std::collections::HashSet;
use tempfile::TempDir;

const A: Option<&str> = Some("a");
const B: Option<&str> = Some("b");

/// Make a change as this author.
fn by<T>(board: &mut Board, who: Option<&str>, change: impl FnOnce(&mut Board) -> T) -> T {
    match who {
        Some(ai) => board.as_ai(ai, change),
        None => change(board),
    }
}
fn edit(board: &mut Board, who: Option<&str>, op: Op) -> u64 {
    by(board, who, |b| b.edit(vec![op], By::PERSON).unwrap()[0])
}
fn add(board: &mut Board, who: Option<&str>, x: f64) -> u64 {
    edit(board, who, rect(x))
}
fn shift(board: &mut Board, who: Option<&str>, id: u64, dx: f64) {
    let x = board.get(id).unwrap().bounds[0] + dx;
    let op = Op::Transform {
        id,
        x: Some(x),
        y: None,
        scale: None,
    };
    edit(board, who, op);
}
fn undo(board: &mut Board, who: Option<&str>) -> Left {
    board.history_of(who, false).unwrap()
}
fn redo(board: &mut Board, who: Option<&str>) -> Left {
    board.history_of(who, true).unwrap()
}
fn ids(board: &Board) -> Vec<u64> {
    board.doc.items.iter().map(|i| i.id).collect()
}
fn x(board: &Board, id: u64) -> f64 {
    board.get(id).unwrap().bounds[0]
}
fn content(board: &Board) -> serde_json::Value {
    let doc = json(&board.doc);
    serde_json::json!([doc["items"], doc["navigation"]])
}
fn new() -> (Board, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    (common::board(&dir, false), dir)
}

#[test]
fn three_authors_each_take_back_only_their_own() {
    let (mut board, _dir) = new();
    let p = add(&mut board, None, 0.);
    let a = add(&mut board, A, 100.);
    let b = add(&mut board, B, 200.);
    shift(&mut board, None, p, 1.);
    shift(&mut board, A, a, 1.);
    let full = content(&board);

    assert!(undo(&mut board, A).is_empty());
    assert_eq!((x(&board, p), x(&board, a)), (1., 100.));
    board.history(false).unwrap();
    assert_eq!((x(&board, p), x(&board, a)), (0., 100.));
    assert!(undo(&mut board, B).is_empty());
    assert_eq!(ids(&board), [p, a]);
    assert!(!board.can_history(B, false) && board.can_history(B, true));
    assert!(!board.can_history(Some("c"), false));
    assert!(board.history_of(Some("c"), false).is_err());
    redo(&mut board, B);
    board.history(true).unwrap();
    redo(&mut board, A);
    assert_eq!(content(&board), full, "stacking order included");
    assert_eq!(ids(&board), [p, a, b]);
    assert_saved(&board);
    // A new change ends only its own author's redo.
    undo(&mut board, A);
    board.history(false).unwrap();
    add(&mut board, A, 300.);
    assert!(!board.can_history(A, true) && board.can_redo());
}

#[test]
fn what_another_changed_or_deleted_is_left_item_by_item() {
    let (mut board, _dir) = new();
    let p = add(&mut board, None, 0.);
    let q = add(&mut board, None, 100.);
    by(&mut board, None, |b| {
        b.select(&[p, q], false);
        assert!(b.move_selected(5., 0.));
        b.commit().unwrap()
    });
    shift(&mut board, A, q, 1.);
    board.history(false).unwrap();
    assert_eq!((x(&board, p), x(&board, q)), (0., 106.));
    let said = board.take_notice().unwrap();
    assert!(
        said.contains(&format!("item {q} (changed since)")),
        "{said}"
    );
    assert!(board.take_notice().is_none());
    // Redo does again only what was taken back.
    board.history(true).unwrap();
    assert_eq!((x(&board, p), x(&board, q)), (5., 106.));

    // The other deleted what one had changed.
    shift(&mut board, None, p, 1.);
    edit(&mut board, A, Op::Delete { id: p });
    let why = board.history(false).unwrap_err().to_string();
    assert!(why.contains("deleted since"), "{why}");
    // Each such step is used up by one press, so Ctrl+Z gets past them all.
    while board.can_undo() {
        let _ = board.history(false);
    }
    assert!(board.doc.items.is_empty() || ids(&board) == [q]);
}

#[test]
fn an_addition_the_other_edited_stays() {
    let (mut board, _dir) = new();
    let first = add(&mut board, None, 0.);
    let p = add(&mut board, None, 100.);
    shift(&mut board, A, p, 1.);
    let why = board.history(false).unwrap_err().to_string();
    assert!(why.contains("changed since"), "{why}");
    assert_eq!(ids(&board), [first, p]);
    board.history(false).unwrap();
    assert_eq!(ids(&board), [p]);
}

#[test]
fn an_ai_leaves_what_the_person_locked() {
    let (mut board, _dir) = new();
    let v: Vec<u64> = (0..3).map(|n| add(&mut board, A, f64::from(n))).collect();
    edit(&mut board, A, Op::Front { id: v[0] });
    board
        .change(|items| {
            items[2].locked = true;
            Ok(())
        })
        .unwrap();
    let why = board.history_of(A, false).unwrap_err().to_string();
    assert!(why.contains("locked"), "{why}");
    assert_eq!(ids(&board), [v[1], v[2], v[0]]);
}

#[test]
fn a_deletion_comes_back_to_its_place_group_and_saved_sets() {
    let (mut board, _dir) = new();
    let v: Vec<u64> = (0..4)
        .map(|n| add(&mut board, None, f64::from(n) * 100.))
        .collect();
    edit(
        &mut board,
        None,
        Op::Group {
            ids: vec![v[1], v[2]],
        },
    );
    board.selection = vec![v[0], v[1]];
    board.save_group("both").unwrap();
    board.select(&[v[0]], false);
    board.save_group("one").unwrap();
    let whole = content(&board);
    by(&mut board, A, |b| {
        b.edit(
            vec![Op::Delete { id: v[0] }, Op::Delete { id: v[1] }],
            By::PERSON,
        )
        .unwrap()
    });
    assert!(!board.doc.navigation.groups.contains_key("one"));
    undo(&mut board, A);
    assert_eq!(content(&board), whole);
    assert_saved(&board);

    // With newer items around, it returns among its old neighbours.
    redo(&mut board, A);
    let new = add(&mut board, None, 900.);
    edit(&mut board, None, Op::Back { id: v[3] });
    board.remove_group("one").ok();
    assert!(undo(&mut board, A).is_empty());
    assert_eq!(ids(&board), [v[0], v[1], v[3], v[2], new]);
    assert_eq!(board.doc.navigation.groups["both"], [v[0], v[1]]);
    assert_eq!(
        board.get(v[1]).unwrap().group,
        board.get(v[2]).unwrap().group
    );

    // A set the person removed since is not brought back.
    board.select(&[v[0], v[3]], false);
    board.save_group("gone").unwrap();
    edit(&mut board, A, Op::Delete { id: v[0] });
    board.remove_group("gone").unwrap();
    undo(&mut board, A);
    assert!(board.get(v[0]).is_some());
    assert!(!board.doc.navigation.groups.contains_key("gone"));
    board.doc.validate().unwrap();
}

#[test]
fn restacking_by_the_other_is_kept() {
    let (mut board, _dir) = new();
    let v: Vec<u64> = (0..5)
        .map(|n| add(&mut board, None, f64::from(n)))
        .collect();
    let start = ids(&board);
    edit(&mut board, None, Op::Front { id: v[0] });
    edit(&mut board, A, Op::Front { id: v[2] });
    // Another item restacked since does not stand in the way.
    board.history(false).unwrap();
    assert_eq!(ids(&board), [v[0], v[1], v[3], v[4], v[2]]);
    undo(&mut board, A);
    assert_eq!(ids(&board), start);

    // The same item restacked since stays where the other put it.
    board.select(&[v[0]], false);
    board.reorder(Layer::Front).unwrap();
    edit(&mut board, A, Op::Back { id: v[0] });
    let why = board.history(false).unwrap_err().to_string();
    assert!(why.contains("restacked since"), "{why}");
    assert_eq!(ids(&board), start);
}

#[test]
fn redo_does_not_overwrite_and_color_and_comments_stay_out() {
    let (mut board, _dir) = new();
    let p = add(&mut board, None, 0.);
    let q = add(&mut board, None, 100.);
    shift(&mut board, None, p, 5.);
    board.history(false).unwrap();
    shift(&mut board, A, p, 50.);
    assert!(board.history(true).is_err());
    assert_eq!(x(&board, p), 50.);
    assert!(!board.can_redo());

    // Redoing a deletion spares what was edited since.
    edit(&mut board, None, Op::Delete { id: q });
    board.history(false).unwrap();
    shift(&mut board, A, q, 1.);
    assert!(board.history(true).is_err());
    assert_eq!(x(&board, q), 101.);

    board.set_background(Some("#123456")).unwrap();
    board.add_comment(Some(q), [0., 0.], "hm", PERSON).unwrap();
    shift(&mut board, None, q, 1.);
    board.history(false).unwrap();
    assert_eq!(board.doc.background.as_deref(), Some("#123456"));
    assert_eq!(board.doc.comments.len(), 1);
}

#[test]
fn undo_ai_is_the_persons_own_change() {
    let (mut board, _dir) = new();
    let p = add(&mut board, None, 0.);
    assert!(!board.can_undo_ai());
    let a = add(&mut board, A, 100.);
    let b = add(&mut board, B, 200.);
    board.undo_ai().unwrap();
    assert_eq!(ids(&board), [p, a], "the latest of any AI");
    board.undo_ai().unwrap();
    assert_eq!(ids(&board), [p]);
    assert!(!board.can_undo_ai() && !board.can_history(A, false));
    board.history(false).unwrap();
    board.history(false).unwrap();
    assert_eq!(ids(&board), [p, a, b]);
    assert!(board.can_history(A, false) && board.can_history(B, false));
    board.history(true).unwrap();
    assert_eq!(ids(&board), [p, a]);
    assert!(!board.can_history(B, false));
    board.history(false).unwrap();
    undo(&mut board, B);
    assert_eq!(ids(&board), [p, a]);

    // Nothing to take back: said, and the next press moves on.
    let c = add(&mut board, B, 300.);
    shift(&mut board, None, c, 1.);
    let why = board.undo_ai().unwrap_err().to_string();
    assert!(why.contains("changed since"), "{why}");
    board.undo_ai().unwrap();
    assert_eq!(ids(&board), [p, c]);
    assert_saved(&board);
}

#[test]
fn each_author_has_its_own_limit() {
    let (mut board, _dir) = new();
    for n in 0..HISTORY + 3 {
        add(&mut board, None, n as f64);
        add(&mut board, A, n as f64);
    }
    for who in [None, A] {
        for _ in 0..HISTORY {
            assert!(undo(&mut board, who).is_empty());
        }
        assert!(!board.can_history(who, false));
    }
    assert_eq!(board.doc.items.len(), 6);
}

#[test]
fn any_history_keeps_its_files_through_saving_and_compaction() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = packed(dir.path());
    let mine = add_picture(&mut board, dir.path(), 1);
    let theirs = by(&mut board, A, |b| add_picture(b, dir.path(), 2));
    let files = originals(&board);
    board.background_saves().unwrap();
    edit(&mut board, A, Op::Delete { id: theirs });
    edit(&mut board, None, Op::Delete { id: mine });
    let settle = |board: &Board| {
        board.checkpoint().unwrap();
        board.idle();
        assert!(fence(board).is_none());
        assert_saved(board);
    };
    settle(&board);
    // The person's Undo AI holds the step it took.
    board.undo_ai().unwrap();
    settle(&board);
    board.history(false).unwrap();
    board.history(false).unwrap();
    undo(&mut board, A);
    settle(&board);
    assert_eq!(originals(&board), files);
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// One random change, noting the items it was aimed at.
fn random(board: &mut Board, who: Option<&str>, rng: &mut Rng, aimed: &mut HashSet<u64>) {
    let all = ids(board);
    let pick = |rng: &mut Rng| all[rng.below(all.len())];
    let op = if all.len() < 3 {
        rect(rng.below(500) as f64)
    } else {
        match rng.below(10) {
            0 => rect(rng.below(500) as f64),
            1 => Op::Delete { id: pick(rng) },
            2 => Op::Front { id: pick(rng) },
            3 => Op::Back { id: pick(rng) },
            4 => Op::Group {
                ids: vec![pick(rng), pick(rng)],
            },
            5 => {
                let id = pick(rng);
                let name = format!("s{}", rng.below(1_000_000));
                aimed.insert(id);
                by(board, who, |b| {
                    b.selection = vec![id];
                    b.save_group(&name).ok();
                });
                return;
            }
            6 => {
                let (one, two) = (pick(rng), pick(rng));
                aimed.extend([one, two]);
                let to = [Layer::Front, Layer::Back, Layer::Forward, Layer::Backward][rng.below(4)];
                by(board, who, |b| {
                    b.selection = vec![one, two];
                    b.reorder(to).unwrap();
                });
                return;
            }
            _ => Op::Transform {
                id: pick(rng),
                x: Some(rng.below(500) as f64),
                y: None,
                scale: None,
            },
        }
    };
    match &op {
        Op::Delete { id } | Op::Front { id } | Op::Back { id } | Op::Transform { id, .. } => {
            aimed.insert(*id);
        }
        Op::Group { ids } => aimed.extend(ids),
        _ => {}
    }
    aimed.insert(edit(board, who, op));
}

#[test]
fn random_changes_by_one_author_undo_and_redo_exactly() {
    for seed in 1..=20 {
        let (mut board, _dir) = new();
        board.defer_saves(true);
        let mut rng = Rng(seed * 0x9e37_79b9);
        let mut states = vec![content(&board)];
        for _ in 0..60 {
            random(&mut board, A, &mut rng, &mut HashSet::new());
            if content(&board) != *states.last().unwrap() {
                states.push(content(&board));
            }
        }
        for state in states.iter().rev().skip(1) {
            assert!(undo(&mut board, A).is_empty());
            assert_eq!(&content(&board), state, "seed {seed}");
        }
        for state in &states[1..] {
            assert!(redo(&mut board, A).is_empty());
            assert_eq!(&content(&board), state, "seed {seed}");
        }
    }
}

#[test]
fn random_changes_by_two_then_each_undoes_everything() {
    for seed in 1..=60 {
        let (mut board, _dir) = new();
        board.defer_saves(true);
        let mut rng = Rng(seed * 0x2545_f491);
        let mut aimed = [HashSet::new(), HashSet::new()];
        for _ in 0..50 {
            let n = rng.below(2);
            random(&mut board, [None, A][n], &mut rng, &mut aimed[n]);
        }
        let order = if seed % 2 == 0 { [0, 1] } else { [1, 0] };
        for n in order {
            // What this author never aimed at is not theirs to change.
            let others: Vec<_> = board
                .doc
                .items
                .iter()
                .filter(|i| !aimed[n].contains(&i.id))
                .cloned()
                .collect();
            while board.can_history([None, A][n], false) {
                // Nothing to take back is an answer too.
                let _ = board.history_of([None, A][n], false);
                board.doc.validate().unwrap();
            }
            for item in &others {
                assert_eq!(board.get(item.id), Some(item), "seed {seed}");
            }
        }
        while board.can_redo() {
            let _ = board.history(true);
            board.doc.validate().unwrap();
        }
        board.defer_saves(false);
        board.save().unwrap();
        assert_saved(&board);
    }
}
