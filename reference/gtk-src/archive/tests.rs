use super::*;
use crate::{board::Op, bridge::handle, project};
use refdesk_core::PackedBoard;
use std::{
    thread,
    time::{Duration, Instant},
};
use zip::ZipArchive;

const IMAGE: &[u8] = include_bytes!("../../examples/camera.png");
fn fixture() -> (TempDir, Board) {
    let dir = tempfile::tempdir().unwrap();
    let mut b = project::create(&dir.path().join("My board.refdesk"), None).unwrap();
    let image = dir.path().join("camera.png");
    fs::write(&image, IMAGE).unwrap();
    b.edit(vec![Op::Image {
        path: image.clone(),
        x: 10.,
        y: 20.,
        width: Some(540.),
    }])
    .unwrap();
    fs::remove_file(image).unwrap();
    (dir, b)
}
fn package(b: &Board) -> &Arc<Package> {
    let Storage::Packed(p) = &b.storage else {
        panic!("expected packed board")
    };
    p
}
fn maintain(b: &mut Board) {
    b.background_saves().unwrap();
    b.idle();
    b.flush_saves().unwrap();
    assert_eq!(package(b).index().preview_revision, b.doc.revision);
}
#[test]
fn tail_update_and_offline_roundtrip() {
    let (dir, mut b) = fixture();
    let start = package(&b).index().tail as usize;
    let original = fs::read(&b.root).unwrap();
    assert_eq!(&original[..4], b"PK\x03\x04");
    for text in ["صورة camera".repeat(150), "short".into()] {
        let op = if b.doc.items.len() == 1 {
            json!({"op":"note","x":1,"y":2,"text":text})
        } else {
            json!({"op":"update","id":2,"text":text})
        };
        handle(&mut b, "board_edit", &json!({"ops":[op]})).unwrap();
        assert_eq!(&fs::read(&b.root).unwrap()[..start], &original[..start]);
    }
    handle(
        &mut b,
        "board_edit",
        &json!({"ops":[{"op":"stroke","points":[[10,20],[200,280]]}]}),
    )
    .unwrap();
    b.checkpoint().unwrap();
    let mut zip = ZipArchive::new(File::open(&b.root).unwrap()).unwrap();
    assert!(!zip.has_duplicate_names());
    assert_eq!(zip.len(), 7);
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        assert_eq!(f.compression(), CompressionMethod::Stored);
        std::io::copy(&mut f, &mut std::io::sink()).unwrap();
    }
    let index = package(&b).index();
    assert_eq!(index.preview_revision, b.doc.revision);
    let packed = PackedBoard::open(&b.root).unwrap();
    assert_eq!(&packed.items, b.doc.items.as_ref());
    assert_eq!(packed.revision, b.doc.revision);
    let key = keys(&b.doc).into_iter().next().unwrap();
    assert_eq!(packed.image(&key).unwrap(), IMAGE);
    assert!(packed.thumb(&key).unwrap().starts_with(b"\x89PNG"));
    assert!(
        index
            .read("preview.png", 8 << 20)
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    let strokes: Vec<crate::board::Item> =
        serde_json::from_slice(&index.read("sketches/paths.json", MAX_DOC).unwrap()).unwrap();
    assert_eq!(strokes[0].id, 3);
    let folder = dir.path().join("editable");
    project::convert(&b.root, &folder, true).unwrap();
    let copy = dir.path().join("repacked.refdesk");
    project::convert(&folder, &copy, false).unwrap();
    assert_eq!(project::open(&copy).unwrap().doc.items, b.doc.items);
    assert!(project::convert(&folder, &copy, false).is_err());
    assert!(project::convert(&copy, &folder, true).is_err());
    assert_eq!(
        fs::read_dir(b.storage.staging().join("images"))
            .unwrap()
            .count(),
        0
    );
}
#[test]
fn interrupted_and_conflicting_saves_keep_previous_commit() {
    let (_dir, mut b) = fixture();
    let mut stale = project::open(&b.root).unwrap();
    let p = package(&b);
    let old = p.index();
    let pending = p
        .update(&old, &b.storage, &b.doc, &old.document, None)
        .unwrap();
    let before = fs::read(&b.root).unwrap();
    pending.as_file().set_len(40).unwrap();
    assert!(p.publish(&old, pending).is_err());
    assert_eq!(fs::read(&b.root).unwrap(), before);
    b.edit(vec![Op::Mirror { id: 1 }]).unwrap();
    let saved = fs::read(&b.root).unwrap();
    assert!(stale.edit(vec![Op::Delete { id: 1 }]).is_err());
    assert_eq!(stale.doc.items.len(), 1);
    assert_eq!(fs::read(&b.root).unwrap(), saved);
    assert_eq!(project::open(&b.root).unwrap().doc.items, b.doc.items);
}
#[test]
fn compaction_respects_undo_then_reclaims_unused_images() {
    let (_dir, mut b) = fixture();
    b.edit(vec![Op::Delete { id: 1 }]).unwrap();
    maintain(&mut b);
    assert_eq!(package(&b).index().images.len(), 1);
    b.history(false).unwrap();
    assert_eq!(
        b.storage
            .image(keys(&b.doc).iter().next().unwrap())
            .unwrap(),
        IMAGE
    );
    b.history(true).unwrap();
    b.flush_saves().unwrap();
    let mut clean = project::open(&b.root).unwrap();
    maintain(&mut clean);
    assert!(package(&clean).index().images.is_empty());
    assert_eq!(
        ZipArchive::new(File::open(&clean.root).unwrap())
            .unwrap()
            .len(),
        5
    );
}
#[test]
fn reject_unsafe_zip_names_and_corrupt_archives() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.refdesk");
    let mut out = File::create(&path).unwrap();
    let mut w = ZipWriter::new(&mut out);
    put(&mut w, "mimetype", MIME).unwrap();
    put(&mut w, "images/../../oops.png", IMAGE).unwrap();
    let doc = Board::empty();
    tail(&mut w, &doc, &serde_json::to_vec(&doc).unwrap(), IMAGE, 0).unwrap();
    w.finish().unwrap();
    assert!(project::open(&path).is_err());
    assert!(!dir.path().join("oops.png").exists());
    out.set_len(50).unwrap();
    assert!(project::open(&path).is_err());
    assert_eq!(path.metadata().unwrap().len(), 50);
}

mod background;
