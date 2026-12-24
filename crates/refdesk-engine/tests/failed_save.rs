//! A save that fails leaves the board and the disk in step, cleans up after
//! itself, and a later save works once the cause is gone.
mod common;

use common::*;
use refdesk_core::document::Document;
use refdesk_engine::{
    archive::{self, Storage},
    assets,
    board::{Board, By, Op},
};
use std::{
    fs,
    sync::{Arc, Mutex},
};

fn picture_op(dir: &std::path::Path) -> Op {
    let path = dir.join("drop.png");
    fs::write(&path, png(9)).unwrap();
    Op::Image {
        path,
        x: 0.,
        y: 0.,
        width: None,
    }
}

/// Every way of changing a board, while saving is impossible.
fn all_refused(board: &mut Board, dir: &std::path::Path) {
    let before = kept(board);
    let files = files_in(&board.storage.staging().join("images"));
    let id = board.doc.items[0].id;
    assert!(board.edit(vec![note(5., "lost?")], PERSON).is_err());
    assert!(board.edit(vec![picture_op(dir)], PERSON).is_err());
    assert!(board.edit(vec![Op::Delete { id }], PERSON).is_err());
    board.select(&[id], false);
    assert!(board.delete_selected().is_err());
    assert!(board.duplicate([5., 5.]).is_err());
    let clip = board.copy().unwrap();
    assert!(board.paste(&clip, None).is_err());
    assert!(board.set_background(Some("#112233")).is_err());
    assert!(
        board
            .add_comment(None, [1., 1.], "look", By::PERSON)
            .is_err()
    );
    assert!(board.save_view("Here").is_err());
    assert!(board.history(false).is_err());
    assert!(board.move_selected(40., 0.));
    assert!(board.commit().is_err());
    assert!(!board.is_live());
    // A dropped file is read first and added second.
    let dropped = assets::import(&board.storage, &dir.join("drop.png"), None).unwrap();
    assert!(board.add_new(dropped, None).is_err());
    assert_eq!(kept(board), before);
    assert_eq!(files_in(&board.storage.staging().join("images")), files);
}

/// Saving works again, and nothing from the refused attempts came along.
fn works_again(board: &mut Board, dir: &std::path::Path) {
    assert!(board.can_undo());
    board.edit(vec![note(7., "after")], PERSON).unwrap();
    assert_saved(board);
    board.history(false).unwrap();
    assert_saved(board);
    board.history(true).unwrap();
    board.edit(vec![picture_op(dir)], PERSON).unwrap();
    assert_saved(board);
    board.checkpoint().unwrap();
    assert_saved(board);
}

/// A folder board without its lock, so that the folder can be moved away.
fn unlocked(root: &std::path::Path) -> Board {
    fs::create_dir_all(root.join("images")).unwrap();
    let stamp = Arc::new(Mutex::new(None));
    let storage = Storage::Folder(root.to_owned(), stamp, false);
    Board::from_document(storage, Document::empty())
}

/// Something else takes the folder's place. This also fails as root and on
/// Windows.
#[test]
fn a_folder_that_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("folder");
    let mut board = unlocked(&root);
    board.edit(vec![rect(0.)], PERSON).unwrap();
    let saved = fs::read(root.join("board.json")).unwrap();
    let away = dir.path().join("away");
    fs::rename(&root, &away).unwrap();
    fs::write(&root, b"in the way").unwrap();
    let before = kept(&board);
    assert!(board.edit(vec![note(5., "lost?")], PERSON).is_err());
    assert!(board.history(false).is_err());
    assert!(board.set_background(Some("#112233")).is_err());
    assert!(
        board
            .add_comment(None, [1., 1.], "look", By::PERSON)
            .is_err()
    );
    assert!(board.checkpoint().is_err());
    assert_eq!(kept(&board), before);
    assert!(leftovers(dir.path()).is_empty());
    assert_eq!(fs::read(away.join("board.json")).unwrap(), saved);
    fs::remove_file(&root).unwrap();
    fs::rename(&away, &root).unwrap();
    works_again(&mut board, dir.path());
}

/// Permissions only stop ordinary users, so this does nothing as root.
#[cfg(unix)]
fn unwritable(pack: bool) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("work");
    fs::create_dir(&parent).unwrap();
    let mut board = if pack {
        packed(&parent)
    } else {
        Board::open(parent.join("folder")).unwrap()
    };
    add_picture(&mut board, dir.path(), 1);
    let locked = if pack {
        parent.clone()
    } else {
        board.root.clone()
    };
    let set = |mode| fs::set_permissions(&locked, fs::Permissions::from_mode(mode)).unwrap();
    set(0o555);
    if fs::write(locked.join("probe"), b"").is_ok() {
        eprintln!("skipped: permissions do not apply to this user");
        fs::remove_file(locked.join("probe")).unwrap();
        set(0o755);
        return;
    }
    all_refused(&mut board, dir.path());
    let failed = board.checkpoint();
    set(0o755);
    assert!(failed.is_err());
    assert!(leftovers(dir.path()).is_empty());
    board.checkpoint().unwrap();
    assert_saved(&board);
    works_again(&mut board, dir.path());
}

#[cfg(unix)]
#[test]
fn an_unwritable_folder_board() {
    unwritable(false);
}
#[cfg(unix)]
#[test]
fn an_unwritable_packed_board() {
    unwritable(true);
}

/// Another program's work is never overwritten, and the refused edit can still
/// be saved elsewhere.
fn changed_by_another_program(pack: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut board = common::board(&dir, pack);
    add_picture(&mut board, dir.path(), 1);
    board.edit(vec![rect(0.)], PERSON).unwrap();
    let file = if pack {
        board.root.clone()
    } else {
        board.root.join("board.json")
    };
    let mut theirs = fs::read(&file).unwrap();
    theirs.extend_from_slice(b"\n");
    fs::write(&file, &theirs).unwrap();
    all_refused(&mut board, dir.path());
    let error = board.edit(vec![rect(9.)], PERSON).unwrap_err();
    assert!(
        format!("{error:#}").contains("changed outside"),
        "{error:#}"
    );
    assert_eq!(fs::read(&file).unwrap(), theirs);
    assert!(leftovers(dir.path()).is_empty());
    let other = dir.path().join("Recovered.refdesk");
    archive::create(&other, &board).unwrap();
    let recovered = Board::open(other).unwrap();
    assert_eq!(recovered.doc.items, board.doc.items);
    assert_eq!(originals(&recovered), originals(&board));
}

#[test]
fn a_folder_board_changed_by_another_program() {
    changed_by_another_program(false);
}
#[test]
fn a_packed_board_changed_by_another_program() {
    // A trailing byte leaves a ZIP readable, so this is only about the change.
    changed_by_another_program(true);
}

fn zip(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    use std::io::Write;
    let mut out = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in files {
        zip.start_file(*name, options).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
    out.into_inner()
}

#[test]
fn a_model_in_a_zip_gets_the_files_it_names_and_no_others() {
    let dir = tempfile::tempdir().unwrap();
    let board = common::board(&dir, false);
    let model = |uri: &str| format!(r#"{{"images": [{{"uri": "{uri}"}}]}}"#).into_bytes();
    let [ours, theirs] = [png(1), png(2)];
    let add = |files: &[(&str, Vec<u8>)]| {
        let items = assets::import_bytes(&board.storage, "m.zip", &zip(files), None)?;
        let (_, key) = items[0].assets().next().unwrap();
        anyhow::Ok(fs::read(board.root.join("models").join(key)).unwrap())
    };
    let holds = |glb: &[u8], png: &[u8]| glb.windows(png.len()).any(|w| w == png);
    for (uri, at) in [
        ("textures/a.png", "chair/textures/a.png"),
        ("./textures/../a.png", "chair/a.png"),
        ("../a.png", "a.png"),
    ] {
        let glb = add(&[
            ("chair/m.gltf", model(uri)),
            (at, ours.clone()),
            ("table/textures/a.png", theirs.clone()),
        ]);
        let glb = glb.unwrap();
        assert!(holds(&glb, &ours) && !holds(&glb, &theirs), "{uri}");
    }
    // Not where it says: only taken if there is no doubt which one is meant.
    let lost = ("chair/m.gltf", model("textures/a.png"));
    let glb = add(&[lost.clone(), ("a.png", ours.clone())]).unwrap();
    assert!(holds(&glb, &ours));
    let why = add(&[lost, ("x/a.png", ours), ("y/a.png", theirs)]).unwrap_err();
    assert!(
        format!("{why:#}").contains("needs another file: a.png"),
        "{why:#}"
    );
}

/// Files made to fill the memory or to never end.
#[test]
fn a_hostile_zip_is_refused_or_costs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let board = common::board(&dir, false);
    let add = |bytes: &[u8]| assets::import_bytes(&board.storage, "x.zip", bytes, None);
    let stored = |files: &[(&str, Vec<u8>)]| zip(files);
    let squeezed = |files: &[(String, usize)]| {
        use std::io::Write;
        let mut out = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("a.png", options).unwrap();
        zip.write_all(&png(1)).unwrap();
        let zeros = vec![0; 1 << 20];
        for (name, megabytes) in files {
            zip.start_file(name.as_str(), options).unwrap();
            for _ in 0..*megabytes {
                zip.write_all(&zeros).unwrap();
            }
        }
        zip.finish().unwrap();
        out.into_inner()
    };
    // 3 GB of what is no picture is never looked at.
    let texts: Vec<_> = (0..30).map(|n| (format!("{n}.txt"), 100)).collect();
    let bomb = squeezed(&texts);
    assert!(bomb.len() < 5 << 20);
    assert_eq!(add(&bomb).unwrap().len(), 1);
    // One picture that is too large, whatever its ZIP says.
    let why = add(&squeezed(&[("b.png".into(), 100)])).unwrap_err();
    assert!(why.to_string().contains("too large"), "{why:#}");

    // ZIPs that call themselves pictures or models, some levels deep.
    for name in ["a.png", "a.gltf", "a.glb"] {
        let mut inner = stored(&[(name, png(1))]);
        for _ in 0..50 {
            inner = stored(&[(name, inner)]);
        }
        let why = add(&inner).unwrap_err();
        assert!(why.to_string().contains("another ZIP inside"), "{why:#}");
    }
    let before = files_in(&board.root.join("images"));
    assert_eq!(before, 1, "only the picture that was added");
}

#[test]
fn a_zip_of_pictures_that_fails_halfway_leaves_no_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = common::board(&dir, false);
    let both = zip(&[
        ("a.png", png(1)),
        ("b.png", b"\x89PNG\r\n\x1a\ncut".to_vec()),
    ]);
    let path = dir.path().join("two.zip");
    fs::write(&path, both).unwrap();
    assert!(assets::import(&board.storage, &path, None).is_err());
    assert_eq!(files_in(&board.root.join("images")), 0);
    assert_eq!(files_in(&board.root.join(".previews")), 0);
    assert!(
        board
            .edit(
                vec![Op::Image {
                    path,
                    x: 0.,
                    y: 0.,
                    width: None
                }],
                PERSON
            )
            .is_err()
    );
    assert_eq!(files_in(&board.root.join("images")), 0);
}

#[test]
fn a_picture_that_cannot_be_an_item_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let board = common::board(&dir, false);
    // So wide that the height passes the board's limits.
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(1, 4000)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    let result = assets::import_bytes(&board.storage, "tall.png", &out.into_inner(), Some(1e6));
    assert!(result.is_err());
    assert_eq!(files_in(&board.root.join("images")), 0);
}

/// An edit that reorders items must be checked like any other.
#[test]
fn a_reordering_edit_cannot_slip_in_an_item_that_cannot_be_reopened() {
    let dir = tempfile::tempdir().unwrap();
    let mut board = common::board(&dir, false);
    board
        .edit(vec![rect(0.), rect(100.), rect(200.)], PERSON)
        .unwrap();
    let before = json(&board.doc);
    let result = board.change(|items| {
        items[0].size = f64::NAN;
        let bad = items.remove(0);
        items.push(bad);
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(json(&board.doc), before);
    assert_saved(&board);
}
