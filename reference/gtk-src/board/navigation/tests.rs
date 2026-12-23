use super::*;
use crate::board::{CORAL, Op};
use serde_json::json;
use std::fs;

fn rect(x: f64) -> Op {
    Op::Rect {
        bounds: [x, 10., 20., 30.],
        color: CORAL.into(),
        size: 2.,
    }
}

fn fixture() -> Result<(tempfile::TempDir, Board)> {
    let dir = tempfile::tempdir()?;
    let mut b = Board::open(dir.path().to_owned())?;
    b.edit(vec![rect(0.), rect(200.), rect(600.), rect(9000.)])?;
    Ok((dir, b))
}

#[test]
fn hierarchy_fits_only_the_union_in_board_order() -> Result<()> {
    let (_dir, mut b) = fixture()?;
    b.selection = vec![2, 1, 2];
    b.save_group(" Characters/Hands ")?;
    b.selection = vec![3, 2];
    b.save_group("Characters/Hands/Left")?;
    b.selection = vec![4];
    b.save_group("Characters/Handsome")?;
    let revision = b.doc.revision;
    let before = fs::read(b.root.join("board.json"))?;
    b.focus_group("Characters/Hands")?;
    assert_eq!(b.selection, [1, 2, 3]);
    let expected = View::fit([0., 10., 620., 30.], b.screen, 48.);
    assert_eq!(b.doc.view.center, expected.center);
    assert_eq!(b.doc.view.zoom, expected.zoom);
    b.focus_group("Characters")?;
    assert_eq!(b.selection, [1, 2, 3, 4]);
    assert_eq!(b.doc.revision, revision);
    assert_eq!(fs::read(b.root.join("board.json"))?, before);
    assert!(b.remove_group("Characters").is_err());
    b.remove_group("Characters/Hands")?;
    b.focus_group("Characters/Hands")?;
    assert_eq!(b.selection, [2, 3]);
    Ok(())
}

#[test]
fn directory_and_package_round_trip_exact_views_and_names_only_state() -> Result<()> {
    let (dir, mut b) = fixture()?;
    assert!(serde_json::to_value(&b.doc)?.get("navigation").is_none());
    let camera = View {
        center: [-42.125, 306.25],
        zoom: 1.75,
    };
    b.doc.view = camera;
    b.save_view("  Scene  ")?;
    b.doc.view = View::new();
    b.save_view("scene")?;
    b.selection = vec![3, 1];
    b.save_group("Scene")?;
    b.save_group("Art/色")?;
    let folder = Board::open(b.root.clone())?;
    let mut packed = crate::project::create(&dir.path().join("copy.refdesk"), Some(&folder))?;
    packed.save_view("Wide")?;
    let mut b = Board::open(packed.root)?;
    let state = b.state(0, 0, Some("no matches"));
    assert_eq!(state["items"], json!([]));
    assert_eq!(state["views"], json!(["Scene", "Wide", "scene"]));
    assert_eq!(state["groups"], json!(["Art/色", "Scene"]));
    let revision = b.doc.revision;
    b.focus_group("Art")?;
    b.recall_view("Scene")?;
    assert_eq!(b.selection, [1, 3]);
    assert_eq!(b.doc.view.center, camera.center);
    assert_eq!(b.doc.view.zoom, camera.zoom);
    assert_eq!(b.doc.revision, revision);
    assert!(b.undo.is_empty());
    assert_eq!(Board::open(b.root)?.doc.view.zoom, 1.);
    Ok(())
}

#[test]
fn metadata_history_shares_items_and_invalidates_redo() -> Result<()> {
    let (_dir, mut b) = fixture()?;
    let items = b.doc.items.clone();
    let revision = b.doc.revision;
    b.save_view("A")?;
    b.selection = vec![2];
    b.save_group("B")?;
    b.remove_view("A")?;
    b.remove_group("B")?;
    assert!(b.doc.navigation.is_empty());
    b.history(false)?;
    b.history(false)?;
    assert_eq!(b.doc.navigation.groups["B"], [2]);
    assert!(b.doc.navigation.views.contains_key("A"));
    b.history(true)?;
    assert!(b.doc.navigation.views.is_empty());
    b.save_view("C")?;
    assert!(b.redo.is_empty());
    assert_eq!(b.doc.revision, revision + 8);
    assert!(Arc::ptr_eq(&items, &b.doc.items));
    Ok(())
}

#[test]
fn mixed_edits_prune_and_restore_membership_in_the_same_patch() -> Result<()> {
    let (_dir, mut b) = fixture()?;
    b.selection = vec![1, 2];
    b.save_group("All")?;
    b.selection = vec![2];
    b.save_group("All/Only")?;
    let saved = b.doc.navigation.clone();
    b.edit(vec![Op::Front { id: 1 }])?;
    assert!(Arc::ptr_eq(&saved, &b.doc.navigation));
    let revision = b.doc.revision;
    b.edit(vec![Op::Delete { id: 2 }, rect(42.)])?;
    assert_eq!(b.doc.revision, revision + 1);
    assert_eq!(b.doc.navigation.groups.len(), 1);
    assert_eq!(b.doc.navigation.groups["All"], [1]);
    b.history(false)?;
    assert!(Arc::ptr_eq(&saved, &b.doc.navigation));
    Board::open(b.root.clone())?.focus_group("All/Only")?;
    b.history(true)?;
    assert!(b.index(2).is_err());
    assert_eq!(Board::open(b.root)?.doc.navigation.groups.len(), 1);
    Ok(())
}

#[test]
fn invalid_requests_preserve_camera_selection_and_history() -> Result<()> {
    let (_dir, mut b) = fixture()?;
    assert!(b.save_group("None").is_err());
    b.selection = vec![1];
    b.save_view("Scene")?;
    b.save_group("Scene")?;
    let revision = b.doc.revision;
    let history = b.undo.len();
    for name in ["", "   ", "x\ny", "x\0", "\tname", " Scene "] {
        assert!(b.save_view(name).is_err());
        assert!(b.save_group(name).is_err());
    }
    assert!(b.save_group(&"x".repeat(161)).is_err());
    for path in ["/x", "x/", "x//y", "x/ /y", "A /B", "A/ B"] {
        assert!(b.save_group(path).is_err());
    }
    b.selection = vec![4];
    b.doc.view.zoom = 2.;
    assert!(b.focus_group("scene").is_err());
    assert!(b.recall_view(" Scene ").is_err());
    assert!(b.remove_view("scene").is_err());
    assert!(b.remove_group("scene").is_err());
    assert_eq!(b.selection, [4]);
    assert_eq!(b.doc.view.zoom, 2.);
    assert_eq!(b.doc.revision, revision);
    assert_eq!(b.undo.len(), history);
    Ok(())
}

#[test]
fn failed_saves_roll_back_navigation_items_and_history() -> Result<()> {
    let (_dir, mut b) = fixture()?;
    b.selection = vec![1];
    b.save_group("Group")?;
    let previous = b.doc.navigation.clone();
    let revision = b.doc.revision;
    let history = b.undo.len();
    fs::remove_file(b.root.join("board.json"))?;
    assert!(b.remove_group("Group").is_err());
    assert!(b.edit(vec![Op::Delete { id: 1 }]).is_err());
    assert!(b.history(false).is_err());
    assert_eq!(b.undo.len(), history);
    assert_eq!(b.doc.revision, revision);
    assert!(Arc::ptr_eq(&previous, &b.doc.navigation));
    assert_eq!(b.index(1)?, 0);
    Ok(())
}

#[test]
fn open_defaults_missing_fields_and_rejects_invalid_navigation() -> Result<()> {
    let (_dir, b) = fixture()?;
    let path = b.root.join("board.json");
    let mut doc = serde_json::to_value(&b.doc)?;
    assert!(Board::open(b.root.clone())?.doc.navigation.is_empty());
    doc["navigation"] = json!({"groups": {"A": [1]}});
    fs::write(&path, serde_json::to_vec(&doc)?)?;
    assert!(Board::open(b.root.clone())?.doc.navigation.views.is_empty());
    for invalid in [
        json!({"groups": {"A": []}}),
        json!({"groups": {"A": [5]}}),
        json!({"groups": {"A": [2, 2]}}),
        json!({"groups": {"A//B": [1]}}),
        json!({"groups": {" A": [1]}}),
        json!({"views": {"": View::new()}}),
        json!({"views": {"x\ny": View::new()}}),
        json!({"views": {"A": {"center": [0, 0], "zoom": 0}}}),
    ] {
        doc["navigation"] = invalid;
        fs::write(&path, serde_json::to_vec(&doc)?)?;
        assert!(
            Board::open(b.root.clone()).is_err(),
            "{}",
            doc["navigation"]
        );
    }
    Ok(())
}
