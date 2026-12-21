use crate::{board::*, bridge::handle};
use serde_json::json;
use std::{fs, path::PathBuf};

struct Temp(PathBuf);
impl Temp {
    fn new(test: &str) -> Self {
        Self(std::env::temp_dir().join(format!("refdesk-{}-{test}", std::process::id())))
    }
    fn open(&self) -> Board {
        Board::open(self.0.clone()).unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn atomic_batch_and_revision_guard() {
    let t = Temp::new("batch");
    let mut b = t.open();
    let rect = json!({"op":"rect","bounds":[10,20,30,40]});
    assert!(
        handle(
            &mut b,
            "board_edit",
            &json!({"ops":[rect,{"op":"delete","id":999}]})
        )
        .is_err()
    );
    assert!(b.doc.items.is_empty());
    assert_eq!(b.doc.revision, 0);
    assert!(b.undo.is_empty());
    let args = json!({"revision":0,"ops":[rect,{"op":"arrow","points":[[10,20],[50,60]]}]});
    handle(&mut b, "board_edit", &args).unwrap();
    assert!(handle(&mut b, "board_edit", &args).is_err());
    assert_eq!(b.doc.items.len(), 2);
    assert_eq!(b.doc.revision, 1);
    b.history(false).unwrap();
    assert_eq!(t.open().doc.items.len(), 0);
    b.history(true).unwrap();
    assert_eq!(t.open().doc.items.len(), 2);
}
#[test]
fn image_survives_original_removal() {
    let t = Temp::new("image");
    let mut b = t.open();
    let path = t.0.join("input.png");
    fs::write(&path, include_bytes!("../examples/camera.png")).unwrap();
    let ids = b
        .edit(vec![Op::Image {
            path: path.clone(),
            x: 0.,
            y: 0.,
            width: Some(540.),
        }])
        .unwrap();
    fs::remove_file(path).unwrap();
    let mut b = t.open();
    let id = ids[0];
    b.edit(vec![Op::Rotate { id }, Op::Mirror { id }]).unwrap();
    assert_eq!(b.doc.items[0].bounds, [40., -40., 460., 540.]);
    let view = handle(&mut b, "board_view", &json!({"all":true,"width":600})).unwrap();
    assert!(view["png"].as_str().unwrap().starts_with("iVBOR"));
    assert_eq!(b.images.len(), 1);
}
#[test]
fn strokes_move_and_pick_by_geometry() {
    let mut i = Item::path(
        1,
        Shape::Stroke {
            points: vec![[0., 0.], [20., 20.]],
        },
        CORAL.into(),
        2.,
    );
    i.transform(4., 6., 3.);
    assert_eq!(i.bounds, [4., 6., 60., 60.]);
    assert!(i.hit([34., 36.], 2.));
    assert!(!i.hit([50., 10.], 2.));
}
#[test]
fn note_width_wraps_without_scaling_and_persists() {
    let t = Temp::new("notes");
    let mut b = t.open();
    let create = json!({"ops":[{"op":"note","x":1,"y":2,"text":"Raised grip with a recessed thumb pad and a wider base.","width":540,"height":130,"size":16}]});
    let id = handle(&mut b, "board_edit", &create).unwrap()["ids"][0]
        .as_u64()
        .unwrap();
    let initial = b.doc.items[0].clone();
    assert_eq!(initial.bounds, [1., 2., 540., 130.]);
    handle(
        &mut b,
        "board_edit",
        &json!({"ops":[{"op":"update","id":id,"width":100}]}),
    )
    .unwrap();
    let i = &b.doc.items[0];
    assert_eq!(i.size, 16.);
    assert_eq!(i.bounds[2], 100.);
    assert!(i.bounds[3] > 130.);
    handle(
        &mut b,
        "board_edit",
        &json!({"ops":[{"op":"update","id":id,"text":"Grip"}]}),
    )
    .unwrap();
    assert_eq!(t.open().doc.items[0].bounds, [1., 2., 100., 130.]);
    b.history(false).unwrap();
    b.history(false).unwrap();
    assert_eq!(b.doc.items, [initial]);
    b.history(true).unwrap();
    b.history(true).unwrap();
    assert_eq!(b.doc.items[0].bounds[2], 100.);
}
#[test]
fn portable_board_paging_and_individual_view() {
    let t = Temp::new("paging");
    let mut b = t.open();
    let path = t.0.join("original.png");
    fs::write(&path, include_bytes!("../examples/camera.png")).unwrap();
    let ops = json!({"ops":[{"op":"image","path":path,"x":0,"y":0},{"op":"rect","bounds":[15,15,130,140]}]});
    handle(&mut b, "board_edit", &ops).unwrap();
    let copied = crate::project::create(&t.0.join("Copy.refdesk"), Some(&b)).unwrap();
    let mut copy = crate::project::open(&copied.root).unwrap();
    let page = handle(&mut copy, "board_read", &json!({"offset":1,"limit":1})).unwrap();
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"][0]["kind"], "rect");
    let single = handle(&mut copy, "board_view", &json!({"id":1,"width":480})).unwrap();
    let both = handle(
        &mut copy,
        "board_view",
        &json!({"region":[0,0,480,408.8888888889],"width":480}),
    )
    .unwrap();
    assert_ne!(single["png"], both["png"]);
    assert_eq!(copy.doc.items, b.doc.items);
}
#[test]
fn history_restores_reordered_and_deleted_items() {
    let t = Temp::new("history");
    let mut b = t.open();
    let rect = json!({"op":"rect","bounds":[1,2,3,4]});
    handle(&mut b, "board_edit", &json!({"ops":[rect,rect,rect,rect]})).unwrap();
    let initial = b.doc.items.clone();
    b.edit(vec![Op::Front { id: 2 }, Op::Delete { id: 3 }])
        .unwrap();
    let changed = b.doc.items.clone();
    b.history(false).unwrap();
    assert_eq!(b.doc.items, initial);
    b.history(true).unwrap();
    assert_eq!(b.doc.items, changed);
}
#[test]
fn repeated_filenames_keep_source_paths_and_select_exactly() {
    let tmp = Temp::new("revisions");
    let mut b = tmp.open();
    let root = tmp.0.join("input");
    for rev in ["R01", "R02"] {
        fs::create_dir_all(root.join(rev)).unwrap();
        fs::write(
            root.join(rev).join("Review.png"),
            include_bytes!("../examples/camera.png"),
        )
        .unwrap();
    }
    let mut batch = crate::project::Batch::start(&b.root, vec![root], [0., 0.], 1.).unwrap();
    let start = std::time::Instant::now();
    while !batch.poll() {
        assert!(start.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(3))
    }
    assert_eq!(batch.finish(&mut b).unwrap(), 2);
    let mut b = tmp.open();
    let page = handle(&mut b, "board_read", &json!({"search":"r02/review"})).unwrap();
    assert_eq!(page["total"], 1);
    assert_eq!(page["items"][0]["source"], "R02/Review.png");
    assert_eq!(page["items"][0]["pixels"], json!([1080, 920]));
    // At overview scale a 5-pixel halo would overlap the next thumbnail.
    let hit = b
        .doc
        .items
        .iter()
        .rposition(|i| i.hit([160., 0.], 5. / 0.09));
    assert_eq!(hit, Some(0));
    let views = crate::bridge::Views::start();
    let (reply, rx) = std::sync::mpsc::channel();
    views.submit(
        &b,
        crate::bridge::Request {
            name: "board_view".into(),
            args: json!({"id":2,"width":190}),
            reply,
        },
    );
    let v = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert!(v["png"].as_str().unwrap().starts_with("iVBOR"));
    assert_eq!(
        b.images.len(),
        0,
        "MCP image views must not displace UI thumbnails"
    );
}
#[test]
fn importing_an_empty_folder_reports_an_error() {
    let t = Temp::new("empty-import");
    let mut b = t.open();
    let dir = t.0.join("nothing");
    fs::create_dir_all(&dir).unwrap();
    let mut batch = crate::project::Batch::start(&b.root, vec![dir], [0., 0.], 1.).unwrap();
    let start = std::time::Instant::now();
    while !batch.poll() {
        assert!(start.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(3))
    }
    let error = batch.finish(&mut b).unwrap_err().to_string();
    assert!(error.contains("No supported images"), "{error}");
    assert!(b.doc.items.is_empty());
}
#[test]
fn stored_paths_are_portable() {
    let path: PathBuf = ["R02", "views", "Side.png"].iter().collect();
    assert_eq!(crate::platform::portable(&path), "R02/views/Side.png");
}
#[test]
fn unpack_never_overwrites_a_folder() {
    let t = Temp::new("move");
    let (from, to) = (t.0.join("from"), t.0.join("to"));
    fs::create_dir_all(&from).unwrap();
    fs::create_dir_all(&to).unwrap();
    assert!(crate::platform::move_new(&from, &to).is_err());
    fs::remove_dir(&to).unwrap();
    crate::platform::move_new(&from, &to).unwrap();
    assert!(to.is_dir() && !from.exists());
}
#[test]
fn pixel_to_world_round_trip() {
    let s = [1118., 719.];
    let v = View::fit([-450., -117., 729., 423.], s, 32.);
    let p = [-72.5, 191.2];
    assert!(dist(v.world(v.screen(p, s), s), p) < 1e-6)
}
