//! Boards that a newer version has written to: what this one does not know goes
//! through everything that can be done here and comes out as it was.
mod common;

use common::*;
use refdesk_core::{AssetKind, Assets, archive::Index};
use refdesk_engine::{
    archive,
    board::{Board, Clip, Layer, Op},
    versions::Versions,
};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

fn field() -> Value {
    json!({"a": [1, 2.5, null, {"b": "ü\n"}], "id": 1, "far": 0.1234567890123456})
}

fn hologram(id: u64) -> Value {
    json!({"id": id, "kind": "hologram", "bounds": "everywhere", "depth": 0.30000000000000004})
}

fn file_of(root: &Path) -> PathBuf {
    if root.is_file() {
        root.to_owned()
    } else {
        root.join("board.json")
    }
}

/// board.json as it is on disk.
fn stored(root: &Path) -> Value {
    let bytes = if root.is_file() {
        Index::parse(File::open(root).unwrap()).unwrap().document
    } else {
        fs::read(root.join("board.json")).unwrap()
    };
    serde_json::from_slice(&bytes).unwrap()
}

/// Change the closed board at `root` as a newer version would.
fn upgrade(root: &Path, change: impl FnOnce(&mut Value)) {
    if root.is_file() {
        return rewrite_document(root, change);
    }
    let mut doc = stored(root);
    change(&mut doc);
    fs::write(root.join("board.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
}

/// Copies of an original that a save put aside.
fn copies(dir: &Path) -> Vec<String> {
    let names = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name());
    let names = names.map(|n| n.to_string_lossy().into_owned());
    names.filter(|n| n.contains(" copy")).collect()
}

fn item(doc: &Value, id: u64) -> Option<&Value> {
    let mut items = doc["items"].as_array().unwrap().iter();
    items.find(|i| i["id"] == id)
}

fn order(doc: &Value) -> Vec<u64> {
    let items = doc["items"].as_array().unwrap();
    items.iter().map(|i| i["id"].as_u64().unwrap()).collect()
}

/// Items 1 (a picture), 3 (a note) and 4 (a rectangle) with unknown fields, and
/// items 8 and 9 of an unknown kind, under and between them. The file of
/// `mask`, which only the picture's unknown field names, is returned too.
fn newer(dir: &Path, pack: bool) -> (PathBuf, String) {
    let mut board = if pack {
        packed(dir)
    } else {
        Board::open(dir.join("folder")).unwrap()
    };
    add_picture(&mut board, dir, 1);
    add_picture(&mut board, dir, 2);
    board
        .edit(vec![note(200., "words"), rect(300.)], PERSON)
        .unwrap();
    board.selection = vec![1];
    board.save_view("Desk").unwrap();
    board.save_group("Set").unwrap();
    board
        .add_comment(Some(3), [210., 5.], "look", PERSON)
        .unwrap();
    board.checkpoint().unwrap();
    let root = board.root.clone();
    let mask = board.get(2).unwrap().asset().unwrap().1.to_owned();
    drop(board);
    upgrade(&root, |doc| {
        doc["items"].as_array_mut().unwrap().remove(1);
        for place in [
            "",
            "/view",
            "/navigation",
            "/navigation/views/Desk",
            "/comments/0",
            "/comments/0/thread/0",
            "/items/0",
            "/items/1",
            "/items/2",
        ] {
            doc.pointer_mut(place).unwrap()["glow"] = field();
        }
        doc["items"][0]["mask"] = json!({"file": mask});
        doc["items"][2]["text"] = json!("a label");
        let items = doc["items"].as_array_mut().unwrap();
        items.insert(0, hologram(8));
        items.insert(2, hologram(9));
        doc["navigation"]["groups"]["Set"] = json!([1, 8]);
        doc["next"] = json!(10);
    });
    (root, mask)
}

fn through_everything(pack: bool, background: bool) {
    let dir = tempfile::tempdir().unwrap();
    let (root, mask) = newer(dir.path(), pack);
    let original = stored(&root);
    let same = |doc: &Value, places: &[&str]| {
        for place in places {
            assert_eq!(doc.pointer(place), original.pointer(place), "{place}");
        }
        for id in [8, 9] {
            assert_eq!(item(doc, id), Some(&hologram(id)));
        }
    };
    let rest = [
        "/glow",
        "/view/glow",
        "/navigation/glow",
        "/navigation/views",
        "/comments",
    ];

    let mut board = Board::open(root.clone()).unwrap();
    assert_eq!((board.lost, board.newer), (0, 0));
    assert_eq!(board.doc.unknown_items(), 2);
    if background {
        board.background_saves().unwrap();
    }
    // Looking around and closing is a save as well.
    board.doc.view.center = [77., 88.];
    board.checkpoint().unwrap();
    let saved = stored(&root);
    same(&saved, &rest);
    same(&saved, &["/items", "/navigation", "/next", "/format"]);

    // Selecting, moving and restacking everything there is.
    board.select_all();
    assert_eq!(board.selection, [1, 3, 4]);
    board.move_selected(5., 6.);
    board.commit().unwrap();
    board.selection = vec![1];
    board.reorder(Layer::Front).unwrap();
    board.checkpoint().unwrap();
    let saved = stored(&root);
    assert_eq!(order(&saved), [8, 9, 3, 4, 1]);
    same(&saved, &rest);
    let glowing = |doc: &Value, id: u64| {
        let item = item(doc, id).unwrap();
        assert_eq!(item["glow"], field(), "{id}");
    };
    for id in [1, 3, 4] {
        glowing(&saved, id);
    }
    assert_eq!(item(&saved, 4).unwrap()["text"], "a label");

    // Copies have the fields too, and unknown items keep out of it.
    board.selection = vec![1, 3, 4, 8, 9];
    let twins = board.duplicate([10., 10.]).unwrap();
    assert_eq!(twins.len(), 3);
    assert!(twins[0] > 9);
    board.selection = vec![1, 3, 4, 8, 9];
    let clip = board.copy().unwrap();
    assert_eq!(clip.items.len(), 3);
    let pasted = board.paste(&clip, Some([500., 500.])).unwrap();
    board.checkpoint().unwrap();
    let saved = stored(&root);
    for &id in twins.iter().chain(&pasted) {
        glowing(&saved, id);
    }

    // Deleting an item deletes them; undo and redo go both ways.
    for id in [1, 8] {
        let gone = board.edit(vec![Op::Delete { id }], PERSON);
        assert_eq!(gone.is_ok(), id == 1);
    }
    board.checkpoint().unwrap();
    assert!(item(&stored(&root), 1).is_none());
    board.history(false).unwrap();
    board.checkpoint().unwrap();
    glowing(&stored(&root), 1);
    while board.can_undo() {
        board.history(false).unwrap();
    }
    board.checkpoint().unwrap();
    let saved = stored(&root);
    same(&saved, &["/items", "/navigation"]);
    while board.can_redo() {
        board.history(true).unwrap();
    }
    board.checkpoint().unwrap();
    same(&stored(&root), &rest);
    assert_eq!(item(&stored(&root), 1), None);
    board.history(false).unwrap();

    // Tidying up leaves the file alone that only an unknown field names.
    board.checkpoint().unwrap();
    assert_eq!(
        board.storage.bytes(AssetKind::Image, &mask).unwrap(),
        png(2)
    );

    // Save as, save a copy and pack are all this.
    let copy = dir.path().join("Copy.refdesk");
    archive::create(&copy, &board).unwrap();
    let packed = Board::open(copy.clone()).unwrap();
    assert_eq!((packed.lost, packed.newer), (0, 0));
    assert_eq!(stored(&copy), json(&board.doc));
    let bytes = packed.storage.bytes(AssetKind::Image, &mask);
    assert_eq!(bytes.unwrap(), png(2));

    assert!(board.rescue_copy().is_none());
    assert!(copies(file_of(&root).parent().unwrap()).is_empty());
}

#[test]
fn folder() {
    through_everything(false, false);
}
#[test]
fn packed_board() {
    through_everything(true, false);
}
#[test]
fn folder_in_the_background() {
    through_everything(false, true);
}
#[test]
fn packed_in_the_background() {
    through_everything(true, true);
}

/// A file named by an unknown field goes along to another board, and the field
/// follows it when the name is taken there.
#[test]
fn pasting_brings_the_files_of_unknown_fields() {
    for pack in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (root, mask) = newer(dir.path(), pack);
        let mut from = Board::open(root).unwrap();
        from.selection = vec![1];
        let clip: Clip = from.copy().unwrap();
        for taken in [false, true] {
            let other = tempfile::tempdir().unwrap();
            let mut board = board(&other, pack);
            if taken {
                board
                    .storage
                    .put(AssetKind::Image, &mask, b"another")
                    .unwrap();
            }
            let id = board.paste(&clip, None).unwrap()[0];
            let saved = stored(&board.root);
            let here = item(&saved, id).unwrap()["mask"]["file"].as_str().unwrap();
            assert_eq!(here != mask, taken);
            let bytes = on_disk_file(&board, here);
            assert_eq!(bytes, png(2));
        }
    }
}

/// A picture of the board, read from a fresh look at the disk.
fn on_disk_file(board: &Board, key: &str) -> Vec<u8> {
    let fresh = Board::open_read_only(&board.root).unwrap();
    fresh.storage.bytes(AssetKind::Image, key).unwrap()
}

/// A model's look by an unknown name has no place here. The original is put
/// aside, and nobody calls it damaged.
#[test]
fn what_cannot_be_kept_puts_the_original_aside() {
    for (pack, background) in [(false, false), (true, false), (false, true), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let mut made = board(&dir, pack);
        add_media(&mut made, AssetKind::Model);
        made.checkpoint().unwrap();
        let root = made.root.clone();
        drop(made);
        upgrade(&root, |doc| doc["items"][0]["look"] = json!("toon"));
        let original = fs::read(file_of(&root)).unwrap();

        let mut board = Board::open(root.clone()).unwrap();
        assert_eq!((board.lost, board.newer), (0, 1));
        let told = board.state(0, 10, None);
        assert_eq!(told["lost"], 0);
        assert_eq!(
            told["from_newer_refdesk"],
            json!({"items_not_shown": 0, "details_lost": 1})
        );
        if background {
            board.background_saves().unwrap();
        }
        board.doc.view.zoom = 2.;
        board.checkpoint().unwrap();
        let copy = board.rescue_copy().unwrap().to_owned();
        assert!(fs::read(&copy).unwrap() == original);
        let names = copies(copy.parent().unwrap());
        let expected = if pack {
            "Study (newer copy).refdesk"
        } else {
            "board (newer copy).json"
        };
        assert_eq!(names, [expected]);
        board.edit(vec![note(5., "more")], PERSON).unwrap();
        board.checkpoint().unwrap();
        assert_eq!(copies(copy.parent().unwrap()).len(), 1);
        drop(board);
        let again = Board::open(root).unwrap();
        assert_eq!((again.lost, again.newer), (0, 0));
    }
}

/// Damage beside new things is handled as damage, and costs none of them.
#[test]
fn damage_beside_new_things() {
    for pack in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (root, _) = newer(dir.path(), pack);
        let whole = stored(&root);
        upgrade(&root, |doc| {
            let items = doc["items"].as_array_mut().unwrap();
            items.push(json!({"id": 7, "kind": "note"}));
        });
        let mut board = Board::open(root.clone()).unwrap();
        assert_eq!((board.lost, board.newer), (1, 0));
        board.doc.view.center = [1., 1.];
        board.checkpoint().unwrap();
        let copy = board.rescue_copy().unwrap().to_string_lossy();
        assert!(copy.contains("(damaged copy)"), "{copy}");
        let saved = stored(&root);
        for place in ["/items", "/comments", "/navigation", "/glow"] {
            assert_eq!(saved.pointer(place), whole.pointer(place), "{place}");
        }
    }
}

/// An older editor must not open a version 2 board as less than it is, so
/// removing the last known part that needs version 2 does not change it back.
#[test]
fn new_parts_of_a_version_2_board_keep_it_one() {
    for pack in [false, true] {
        for new in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut made = board(&dir, pack);
            let video = add_media(&mut made, AssetKind::Video);
            made.edit(vec![note(5., "stays")], PERSON).unwrap();
            let root = made.root.clone();
            drop(made);
            if new {
                upgrade(&root, |doc| doc["items"][1]["glow"] = field());
            }
            let mut board = Board::open(root.clone()).unwrap();
            board.edit(vec![Op::Delete { id: video }], PERSON).unwrap();
            board.checkpoint().unwrap();
            let format = if new { "refdesk/2" } else { "refdesk/1" };
            assert_eq!(stored(&root)["format"], format);
            if pack {
                let index = Index::parse(File::open(&root).unwrap()).unwrap();
                assert_eq!(index.version_2, new);
            }

            // It also holds for a copy on a version 1 board.
            board.select_all();
            let clip = board.copy().unwrap();
            let other = tempfile::tempdir().unwrap();
            let mut target = common::board(&other, pack);
            target.paste(&clip, None).unwrap();
            assert_eq!(stored(&target.root)["format"], format);
        }
    }
}

#[test]
fn earlier_versions_bring_unknown_parts_back() {
    let dir = tempfile::tempdir().unwrap();
    let (root, mask) = newer(dir.path(), true);
    let before = stored(&root);
    let mut board = Board::open(root.clone()).unwrap();
    board.keep_versions(&dir.path().join("data"));
    board.edit(vec![Op::Delete { id: 1 }], PERSON).unwrap();
    let version = board.versions()[0].id;
    assert_eq!(board.restore_version(version).unwrap(), 0);
    assert_eq!(stored(&root)["items"], before["items"]);
    assert_eq!(on_disk_file(&board, &mask), png(2));
}

/// New items never get the number of an unknown one, and a comment pinned to
/// one stays where it was put.
#[test]
fn numbers_and_pins_respect_unknown_items() {
    let dir = tempfile::tempdir().unwrap();
    let (root, _) = newer(dir.path(), false);
    upgrade(&root, |doc| {
        doc["items"][0]["id"] = json!(50);
        doc["navigation"]["groups"]["Set"] = json!([1, 50]);
        doc["comments"][0]["on"] = json!(50);
        doc["next"] = json!(51);
    });
    let mut board = Board::open(root).unwrap();
    assert_eq!(board.edit(vec![rect(0.)], PERSON).unwrap(), [51]);
    let comment = &board.doc.comments[0];
    assert_eq!(comment.spot(&board.doc.items), comment.at);
    board.focus_group("Set").unwrap();
    assert_eq!(board.selection, [1]);
    for op in [
        Op::Front { id: 50 },
        Op::Delete { id: 50 },
        Op::Mirror {
            id: 50,
            vertical: false,
        },
        Op::Group { ids: vec![1, 50] },
    ] {
        let error = board.edit(vec![op], PERSON).unwrap_err();
        let error = format!("{error:#}");
        assert!(error.contains("newer Refdesk"), "{error}");
    }
    let shown = board.state(0, 50, None);
    assert_eq!((&shown["total"], &shown["lost"]), (&json!(4), &json!(0)));
    assert_eq!(shown["items"].as_array().unwrap().len(), 4);
    assert_eq!(shown["from_newer_refdesk"]["items_not_shown"], 2);
    assert!(shown["comments"][0]["thread"][0].get("glow").is_none());
}

/// Whoever changes a model's camera keeps what they do not know of it.
#[test]
fn an_update_keeps_the_unknown_part_of_a_setting() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = board(&dir, false);
    let id = add_media(&mut made, AssetKind::Model);
    let root = made.root.clone();
    drop(made);
    upgrade(&root, |doc| {
        for part in ["camera", "light"] {
            doc["items"][0][part]["roll"] = json!(5);
        }
        doc["items"][0]["pose"] = json!({"joints": {}, "roll": 5});
    });
    let mut board = Board::open(root.clone()).unwrap();
    let op = json!({"op": "update", "id": id, "camera": {"yaw": 1.0, "zoom": 2.0, "other": 1},
                    "light": {"yaw": 1.0}, "pose": {"joints": {"a": [1, 2, 3]}, "other": 1}});
    board
        .edit(vec![serde_json::from_value(op).unwrap()], PERSON)
        .unwrap();
    let saved = stored(&root);
    for part in ["camera", "light", "pose"] {
        let part = &saved["items"][0][part];
        assert_eq!(part["roll"], 5);
        assert!(part.get("other").is_none());
    }
    assert_eq!(saved["items"][0]["camera"]["yaw"], 1.0);
}

/// A version 1 board can only hold pictures, whatever an unknown field names,
/// and has to stay possible to save.
#[test]
fn a_version_1_board_packs_without_the_video_a_field_names() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = board(&dir, false);
    made.edit(vec![note(0., "words")], PERSON).unwrap();
    made.storage
        .put(AssetKind::Video, "clip-1.mp4", b"a video")
        .unwrap();
    let root = made.root.clone();
    drop(made);
    upgrade(&root, |doc| doc["clip"] = json!("clip-1.mp4"));
    let copy = dir.path().join("Copy.refdesk");
    archive::create(&copy, &Board::open(root).unwrap()).unwrap();
    let copy = Board::open(copy).unwrap();
    assert_eq!(copy.doc.format, "refdesk/1");
    assert_eq!(stored(&copy.root)["clip"], "clip-1.mp4");
}

/// The last save takes the files of deleted items out of the board, but an
/// earlier version that shows them still needs them.
#[test]
fn an_earlier_version_keeps_the_files_that_left_the_board() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = board(&dir, true);
    let video = add_media(&mut board, AssetKind::Video);
    let picture = add_picture(&mut board, dir.path(), 1);
    let files = originals(&board);
    let root = board.root.clone();
    let data = dir.path().join("data");
    Versions::new(&data, &root)
        .keep(&board.doc, &board.storage)
        .unwrap();
    board.keep_versions(&data);
    let version = board.versions()[0].id;
    let gone = [video, picture].map(|id| Op::Delete { id });
    board.edit(gone.into(), PERSON).unwrap();
    board.checkpoint().unwrap();
    drop(board);
    // Without its undo steps, only the version still has the files.
    let mut board = Board::open(root).unwrap();
    board.keep_versions(&data);
    assert_eq!(board.restore_version(version).unwrap(), 0);
    assert_eq!(originals(&board), files);
}
