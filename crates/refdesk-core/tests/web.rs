//! Geometry, files and damaged input, checked against answers computed by the
//! web version's `core.js` (`fixtures/core-js.json`, `fixtures/web-v2.refdesk`).
use refdesk_core::{
    AssetKind, Assets, FileKind, Item, PackedBoard, Pose, Shape, align, arrange, clean_ink,
    clean_pose, document::Comment, document::Document, ellipse, exif_orientation, simplify, sniff,
};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

fn expected() -> Value {
    serde_json::from_str(include_str!("fixtures/core-js.json")).unwrap()
}
fn read<T: serde::de::DeserializeOwned>(v: &Value) -> T {
    serde_json::from_value(v.clone()).unwrap()
}
#[track_caller]
fn near(got: &Value, want: &Value, path: &str) {
    match (got, want) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            assert!((a - b).abs() < 1e-6, "{path}: {a} is not {b}");
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path}: {got} is not {want}");
            for (n, (a, b)) in a.iter().zip(b).enumerate() {
                near(a, b, &format!("{path}/{n}"));
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            let keys: HashSet<_> = a.keys().chain(b.keys()).collect();
            for k in keys {
                near(&got[k], &want[k], &format!("{path}/{k}"));
            }
        }
        _ => assert_eq!(got, want, "{path}"),
    }
}

#[test]
fn moving_turning_and_mirroring_match_the_web() {
    let js = expected();
    let items: Vec<Item> = read(&js["items"]);
    for case in js["transforms"].as_array().unwrap() {
        let op = case["op"].as_str().unwrap();
        for (n, item) in items.iter().enumerate() {
            let mut i = item.clone();
            match op {
                "scale" => i.scale_about([10., 20.], 1.7),
                "rotate" => i.rotate_about([100., 50.], 37.),
                "unrotate" => {
                    i.rotate_about([100., 50.], 200.);
                    i.rotate_about([100., 50.], 160.);
                }
                "quarter" => i.quarter_turn(),
                "flip" => i.flip(false, None),
                "flip_vertical" => i.flip(true, None),
                "flip_about" => i.flip(false, Some([70., 33.])),
                "flip_vertical_about" => i.flip(true, Some([70., 33.])),
                _ => panic!("{op}"),
            }
            near(&json!(i), &case["out"][n], &format!("{op} item {}", i.id));
        }
    }
}

#[test]
fn cropping_a_rotated_picture_matches_the_web() {
    for case in expected()["crops"].as_array().unwrap() {
        let item: Item = read(&case["item"]);
        let mut i = item.clone();
        i.crop_to(Some(read(&case["keep"]))).unwrap();
        near(&json!(i), &case["out"], "crop");
        // The remaining pixels stay put.
        let [a, _, _, d] = item.corners();
        i.crop_to(None).unwrap();
        near(&json!(i), &case["restored"], "restored");
        near(&json!(i.corners()[0]), &json!(a), "corner");
        near(&json!(i.corners()[3]), &json!(d), "corner");
    }
}

#[test]
fn pins_lines_and_snapping_match_the_web() {
    let js = expected();
    let items: Vec<Item> = read(&js["items"]);
    for case in js["spots"].as_array().unwrap() {
        let c: Comment = read(&case["comment"]);
        near(&json!(c.spot(&items)), &case["at"], "spot");
    }
    near(
        &json!(ellipse([10., 20., 30., 40.])),
        &js["ellipse"],
        "ellipse",
    );
    let s = &js["simplify"];
    let (points, pressure) = simplify(
        &read::<Vec<_>>(&s["points"]),
        &read::<Vec<f32>>(&s["pressure"]),
        s["tolerance"].as_f64().unwrap(),
    );
    near(&json!(points), &s["kept"], "kept");
    near(&json!(pressure), &s["kept_pressure"], "pressure");
    let items: Vec<Item> = read(&js["snap"]["items"]);
    for case in js["snap"]["cases"].as_array().unwrap() {
        let snap = align(
            &items,
            &HashSet::from([3]),
            read(&case["rect"]),
            [-100., -100., 800., 600.],
            case["zoom"].as_f64().unwrap(),
        );
        near(&json!(snap.shift), &case["shift"], "shift");
        near(&json!(snap.guides), &case["guides"], "guides");
    }
}

#[test]
fn every_arrangement_matches_the_web() {
    let js = &expected()["arrange"];
    let items: Vec<Item> = read(&js["items"]);
    let refs: Vec<&Item> = items.iter().collect();
    let cases = js["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 16);
    for case in cases {
        let how: arrange::How = read(&case["how"]);
        let out: Vec<Value> = arrange::plan(&refs, how, js["seed"].as_u64().unwrap())
            .into_iter()
            .zip(&items)
            .map(|(([x, y], k), item)| {
                let mut i = item.clone();
                i.transform(x, y, k);
                i.valid().unwrap();
                json!({"bounds": i.bounds, "size": i.size})
            })
            .collect();
        near(&json!(out), &case["out"], &case["how"].to_string());
    }
}

#[test]
fn names_sort_as_people_expect() {
    let js = &expected()["names"];
    let mut names: Vec<String> = read(&js["names"]);
    names.sort_by(|a, b| arrange::natural_cmp(a, b));
    assert_eq!(json!(names), js["sorted"]);
}

#[test]
fn damaged_boards_keep_what_can_be_read() {
    let js = &expected()["damaged"];
    let bytes = serde_json::to_vec(&js["doc"]).unwrap();
    let (doc, lost) = Document::parse_loose(&bytes).unwrap();
    let want = &js["out"];
    // The web counts the five items. Here every other record and value that
    // goes or changes counts too, and a comment with a taken number stays. The
    // item of an unknown kind is not damage and is kept.
    assert_eq!(want["lost"], 5);
    assert_eq!((lost.damaged, lost.newer), (24, 0));
    assert_eq!((doc.unknown_items(), doc.items[1].id), (1, 2));
    assert_eq!(doc.comments.len(), 2);
    assert_eq!(doc.comments[0].thread[0].text, "twin of an item");
    assert_eq!(doc.comments[0].id, 21);
    assert_eq!(doc.next, 22);
    assert_eq!(json!(doc.revision), want["revision"]);
    near(&json!(doc.view), &want["view"], "view");
    near(&json!(doc.comments[1..]), &want["comments"], "comments");
    assert_eq!(doc.background, None);
    assert_eq!(doc.navigation.groups.len(), 1);
    assert_eq!(doc.navigation.groups["A"], [1]);
    let known: Vec<&Item> = doc.items.iter().filter(|i| !i.is_unknown()).collect();
    let ids: Vec<u64> = known.iter().map(|i| i.id).collect();
    assert_eq!(
        json!(ids),
        json!(
            want["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["id"].clone())
                .collect::<Vec<_>>()
        )
    );
    let picture = known[0].picture().unwrap();
    assert_eq!(
        (picture.turns, picture.pixels, known[0].group),
        (3, None, None)
    );
    let model = known[2].model().unwrap();
    assert_eq!((model.camera.yaw, model.camera.zoom), (35., 2.));
    assert_eq!(model.pose.as_ref().unwrap().joints["a"], [10., 0., 0.]);
    assert!(model.ink.is_empty() && model.time.is_none());
}

#[test]
fn broken_board_json_is_an_error_not_a_panic() {
    let good = serde_json::to_vec(&expected()["damaged"]["doc"]).unwrap();
    for end in (0..good.len()).step_by(7) {
        assert!(Document::parse_loose(&good[..end]).is_err());
    }
    for n in (0..good.len()).step_by(3) {
        for byte in [b'"', b'9', b'[', 0] {
            let mut bad = good.clone();
            bad[n] = byte;
            let _ = Document::parse_loose(&bad);
            let _ = serde_json::from_slice::<Document>(&bad);
        }
    }
    for (doc, message) in [
        (json!({}), "does not contain"),
        (json!({"format": "refdesk/9", "items": []}), "newer"),
        (json!({"items": [{"id": 0}]}), "damaged"),
    ] {
        let error = Document::parse_loose(&serde_json::to_vec(&doc).unwrap())
            .err()
            .unwrap();
        assert!(error.to_string().contains(message), "{error}");
    }
}

#[test]
fn poses_and_lines_are_cleaned_like_the_web() {
    let js = expected();
    let pose: Pose = clean_pose(&js["pose"]["in"]).unwrap();
    near(&json!(pose), &js["pose"]["out"], "pose");
    assert!(clean_pose(&json!({"joints": {}})).is_none() && clean_pose(&Value::Null).is_none());
    let ink = clean_ink(&js["ink"]["in"]).unwrap();
    near(&json!(ink), &js["ink"]["out"], "ink");
}

#[test]
fn files_are_recognised_by_content() {
    use FileKind::*;
    for (bytes, name, kind) in [
        (&b"\xff\xd8\xff\xe0"[..], "x.png", Some(Image("jpg"))),
        (b"glTF1234", "x", Some(Model("glb"))),
        (b"solid thing", "x.stl", Some(Model("stl"))),
        (b"BMxx", "x.obj", Some(Model("obj"))),
        (b"BMxx", "x.bmp", Some(Image("bmp"))),
        (b"\0\0\0\x18ftypqt  ", "a", Some(Video("mov"))),
        (b"\0\0\0\x18ftypisom", "a.mp4", Some(Video("mp4"))),
        (b"\0\0\0\x18ftypheic", "a.jpg", Some(Heic)),
        (b"\0\0\0\x18ftypavif", "a", Some(Avif)),
        (b"\x1a\x45\xdf\xa3", "a.webm", Some(Video("webm"))),
        (b"\x1a\x45\xdf\xa3", "a.mkv", None),
        (b"<svg xmlns=", "x", Some(Svg)),
        (b"PK\x03\x04", "a.zip", Some(Zip)),
        (b"II*\0", "scan", Some(Tiff)),
        (b"anything", "a.PUR", Some(Pur)),
        (b"%PDF-1.7", "scan", Some(Pdf)),
        (b"\n%PDF-1.7", "a.pdf", Some(Pdf)),
        (b"\x89PNG", "a.pdf", Some(Image("png"))),
        (b"{}", "a.gltf", Some(Gltf)),
        (b"hello there", "x.exe", None),
        (b"", "", None),
    ] {
        assert_eq!(sniff(bytes, name), kind, "{name} {bytes:?}");
    }
}

/// The web fixtures are one picture stored eight ways. Turned and mirrored as
/// their tags say, they all look the same.
#[test]
fn exif_orientation_uprights_every_photo() {
    let mut first = None;
    for n in 1..=8 {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/exif{n}.jpg"));
        let bytes = std::fs::read(path).unwrap();
        let (turns, mirror) = exif_orientation(&bytes);
        let mut img = refdesk_core::decode(&bytes).unwrap().into_rgb8();
        for _ in 0..turns {
            img = image::imageops::rotate90(&img);
        }
        if mirror {
            img = image::imageops::flip_horizontal(&img);
        }
        assert_eq!(img.dimensions(), (60, 40), "exif{n}");
        let corners = [(2, 2), (57, 2), (2, 37), (57, 37)]
            .map(|(x, y)| img.get_pixel(x, y).0.map(|c| c > 128));
        assert_eq!(*first.get_or_insert(corners), corners, "exif{n}");
        for end in 0..bytes.len().min(200) {
            exif_orientation(&bytes[..end]);
            sniff(&bytes[..end], "a.jpg");
        }
    }
}

const WEB: &[u8] = include_bytes!("fixtures/web-v2.refdesk");

#[test]
fn opens_a_project_packed_by_the_web() {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), WEB).unwrap();
    let board = PackedBoard::open(file.path()).unwrap();
    assert_eq!((board.revision, board.lost), (9, 0));
    assert_eq!(board.background.as_deref(), Some("#202020"));
    assert_eq!(board.comments[0].thread[0].text, "here");
    assert_eq!(board.items.len(), 4);
    assert!(matches!(board.items[1].shape, Shape::Video(_)));
    assert_eq!(board.bytes(AssetKind::Video, "clip.mp4").unwrap(), [3; 200]);
    assert!(
        board
            .bytes(AssetKind::Model, "body.glb")
            .unwrap()
            .starts_with(b"glTF")
    );
    assert!(board.bytes(AssetKind::Image, "cut.png").is_ok());
    assert!(board.bytes(AssetKind::Model, "clip.mp4").is_err());
    assert!(
        board
            .poster(&board.items[2], 100)
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    assert!(board.poster(&board.items[0], 100).is_none());
    assert!(board.thumb("photo.png").is_some());
}

#[test]
fn truncated_and_corrupted_projects_are_errors() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let try_open = |bytes: &[u8]| {
        std::fs::write(file.path(), bytes).unwrap();
        (
            PackedBoard::open(file.path()).is_ok(),
            PackedBoard::open_loose(file.path()).is_ok(),
        )
    };
    for end in (0..WEB.len()).step_by(11) {
        assert_eq!(try_open(&WEB[..end]), (false, false), "{end}");
    }
    for n in (0..WEB.len()).step_by(5) {
        let mut bad = WEB.to_vec();
        bad[n] ^= 0x55;
        try_open(&bad);
    }
    // A missing file costs only its item when opening loosely.
    let mut bad = WEB.to_vec();
    let at = |needle: &[u8], bytes: &[u8]| {
        bytes
            .windows(needle.len())
            .enumerate()
            .filter(|(_, w)| *w == needle)
            .map(|(n, _)| n)
            .collect::<Vec<_>>()
    };
    for n in at(b"videos/clip.mp4", &bad.clone()) {
        bad[n + 7] = b'C';
    }
    assert_eq!(try_open(&bad), (false, true));
    let board = PackedBoard::open_loose(file.path()).unwrap();
    assert_eq!((board.lost, board.items.len()), (1, 3));
}
