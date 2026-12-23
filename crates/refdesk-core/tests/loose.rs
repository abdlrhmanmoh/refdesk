//! What the loose reader leaves out or changes has to show in `lost`, or the
//! editor saves over the original without keeping a copy of it.
use refdesk_core::{PackedBoard, Shape, document::Document};
use serde_json::{Value, json};
use std::io::Write;

fn image(id: u64) -> Value {
    json!({"id": id, "kind": "image", "asset": "a.png", "name": "A", "turns": 0, "mirror": false,
           "bounds": [0.0, 0.0, 10.0, 10.0], "color": "#ffe4a1", "size": 1.0})
}

fn model(id: u64) -> Value {
    json!({"id": id, "kind": "model", "asset": "m.glb", "name": "M", "color": "#ffe4a1", "size": 1.0,
           "bounds": [0.0, 0.0, 10.0, 10.0]})
}

fn view(zoom: f64) -> Value {
    json!({"center": [1.0, 2.0], "zoom": zoom})
}

fn note(text: &str) -> Value {
    json!({"by": "", "text": text, "time": 5.0})
}

fn comment(id: u64) -> Value {
    json!({"id": id, "at": [1.0, 2.0], "thread": [note("keep")]})
}

/// One picture, two views, two groups and a comment. Nothing is wrong with it.
fn board() -> Value {
    json!({
        "format": "refdesk/1", "items": [image(1), image(2)],
        "navigation": {"views": {"A": view(1.0), "B": view(2.0)},
                       "groups": {"G": [1], "G/H": [1, 2]}},
        "comments": [comment(3)],
        "background": "#202020", "next": 4, "view": view(1.0), "revision": 1
    })
}

fn load(doc: &Value) -> (Document, usize) {
    Document::parse_loose(&serde_json::to_vec(doc).unwrap()).unwrap()
}

/// Something this version does not know, which sends a board to the loose reader.
/// It counts 1.
fn newer(doc: &mut Value) {
    doc["newer"] = json!(1);
}

/// Loads the board with one change made to it.
fn damaged(pointer: &str, value: Value) -> (Document, usize) {
    let mut doc = board();
    set(&mut doc, pointer, value);
    load(&doc)
}

fn set(doc: &mut Value, pointer: &str, value: Value) {
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    let parent = doc.pointer_mut(parent).unwrap();
    match parent {
        Value::Object(map) => {
            map.insert(key.to_owned(), value);
        }
        Value::Array(list) => {
            let n: usize = key.parse().unwrap();
            if n == list.len() {
                list.push(value);
            } else {
                list[n] = value;
            }
        }
        _ => panic!("{pointer}"),
    }
}

fn names(doc: &Document) -> (Vec<&str>, Vec<&str>) {
    (
        doc.navigation.views.keys().map(String::as_str).collect(),
        doc.navigation.groups.keys().map(String::as_str).collect(),
    )
}

#[test]
fn the_test_board_is_healthy() {
    let (doc, lost) = load(&board());
    assert_eq!(lost, 0);
    assert_eq!(names(&doc), (vec!["A", "B"], vec!["G", "G/H"]));
    assert_eq!((doc.items.len(), doc.comments.len()), (2, 1));
}

#[test]
fn a_bad_comment_is_counted() {
    for bad in [
        json!(7),
        json!({"id": 9, "thread": [note("no place")]}),
        json!({"id": 9, "at": [1], "thread": [note("x")]}),
        json!({"id": 9, "at": [1, 2], "thread": "x"}),
    ] {
        let (doc, lost) = damaged("/comments/1", bad.clone());
        assert!(lost > 0, "{bad}");
        assert_eq!(doc.comments.len(), 1, "{bad}");
    }
    assert!(damaged("/comments", json!({"id": 3})).1 > 0);
    let mut doc = board();
    doc["comments"] = json!([comment(3), {"id": 9, "at": [1, 2], "thread": []}]);
    // Nothing in it would be lost by saving, so it is left alone.
    let (read, lost) = load(&doc);
    assert_eq!((read.comments.len(), lost), (2, 0));
    newer(&mut doc);
    let (read, lost) = load(&doc);
    assert_eq!((read.comments.len(), lost), (1, 2));
}

/// The thread is sound, so only the number is replaced.
#[test]
fn a_comment_with_a_bad_number_is_kept() {
    for id in [json!(1), json!(3), json!(0), json!("x"), json!(u64::MAX)] {
        let mut doc = board();
        doc["comments"] = json!([comment(3), {"id": id, "at": [0, 0], "thread": [note("t")]}]);
        doc["next"] = json!(9);
        newer(&mut doc);
        let (doc, lost) = load(&doc);
        assert_eq!((lost, doc.comments.len()), (2, 2), "{id}");
        let ids = [doc.comments[0].id, doc.comments[1].id];
        assert!(
            ids[0] == 3 && ids[1] > 3 && ids[1] < doc.next,
            "{id}: {ids:?}"
        );
    }
}

#[test]
fn bad_replies_and_long_text_are_counted() {
    for (pointer, bad) in [
        ("/comments/0/thread/1", json!(7)),
        ("/comments/0/thread/1", json!({"text": 7})),
        ("/comments/0/thread/1", json!({"text": "  "})),
        ("/comments/0/thread/1", json!({"text": "x".repeat(4001)})),
        ("/comments/0/thread/1", json!({"text": "a\u{0}b"})),
        (
            "/comments/0/thread/1",
            json!({"text": "t", "by": "x".repeat(61)}),
        ),
        ("/comments/0/thread/1", json!({"text": "t", "by": 7})),
        ("/comments/0/thread/1", json!({"text": "t", "time": "now"})),
        ("/comments/0/done", json!("yes")),
        ("/comments/0/on", json!("x")),
        ("/comments/0/uv", json!([1])),
    ] {
        let mut doc = board();
        set(&mut doc, pointer, bad.clone());
        newer(&mut doc);
        let (doc, lost) = load(&doc);
        assert!(lost > 1, "{pointer} {bad}");
        assert_eq!(doc.comments[0].thread[0].text, "keep", "{pointer}");
    }
}

#[test]
fn comments_and_replies_over_the_limit_are_counted() {
    let (doc, lost) = damaged("/comments", (10..2013).map(comment).collect());
    assert_eq!(
        (doc.comments.len(), lost),
        (2003, 0),
        "a healthy board keeps them all"
    );
    let mut many: Vec<Value> = (10..2013).map(comment).collect();
    many[0]["newer"] = json!(1);
    let mut doc = board();
    doc["comments"] = many.into();
    doc["next"] = json!(3000);
    let (doc, lost) = load(&doc);
    assert_eq!((doc.comments.len(), lost), (2000, 4));
    let mut doc = board();
    doc["comments"][0]["thread"] = (0..503).map(|_| note("t")).collect();
    doc["extra"] = json!(1);
    let (doc, lost) = load(&doc);
    assert_eq!((doc.comments[0].thread.len(), lost), (500, 4));
}

#[test]
fn a_bad_view_or_group_costs_only_itself() {
    for (pointer, bad, views, groups) in [
        ("/navigation/views/A", json!("x"), 1, 2),
        (
            "/navigation/views/A",
            json!({"center": [1], "zoom": 1}),
            1,
            2,
        ),
        ("/navigation/views/A", view(0.0), 1, 2),
        ("/navigation/views/ C ", view(1.0), 2, 2),
        ("/navigation/groups/G", json!("x"), 2, 1),
        ("/navigation/groups/G", json!([]), 2, 1),
        ("/navigation/groups/G", json!([99]), 2, 1),
        ("/navigation/groups/G/", json!([1]), 2, 2),
    ] {
        let (parent, key) =
            pointer.split_at(pointer.find("views/").or(pointer.find("groups/")).unwrap());
        let (kind, key) = key.split_once('/').unwrap();
        let mut doc = board();
        doc.pointer_mut(parent.trim_end_matches('/')).unwrap()[kind][key] = bad.clone();
        let (doc, lost) = load(&doc);
        assert!(lost > 0, "{pointer} {bad}");
        let (v, g) = names(&doc);
        assert_eq!((v.len(), g.len()), (views, groups), "{pointer} {bad}");
    }
}

#[test]
fn bad_group_members_are_counted() {
    for members in [
        json!([1, 99]),
        json!([1, 1]),
        json!([1, "x"]),
        json!([1, -1]),
    ] {
        let (doc, lost) = damaged("/navigation/groups/G", members.clone());
        assert_eq!(lost, 1, "{members}");
        assert_eq!(doc.navigation.groups["G"], [1], "{members}");
        assert_eq!(doc.navigation.views.len(), 2);
    }
    for bad in [json!(7), json!({"views": 7}), json!({"groups": []})] {
        assert!(damaged("/navigation", bad.clone()).1 > 0, "{bad}");
    }
}

#[test]
fn a_bad_view_background_or_counter_is_counted() {
    for (pointer, bad) in [
        ("/background", json!("red")),
        ("/background", json!(7)),
        ("/view", json!(7)),
        ("/view", view(0.0)),
        ("/view", view(900.0)),
        ("/next", json!("x")),
        ("/next", json!(1)),
        ("/next", json!(u64::MAX)),
        ("/revision", json!(-1)),
    ] {
        let mut doc = board();
        set(&mut doc, pointer, bad.clone());
        // Something that certainly sends the board to the loose reader.
        doc["items"].as_array_mut().unwrap().push(json!(null));
        let (read, lost) = load(&doc);
        assert!(lost > 1, "{pointer} {bad}: {lost}");
        assert!(read.next > 3);
    }
}

#[test]
fn unknown_fields_are_counted() {
    let mut doc = board();
    doc["items"].as_array_mut().unwrap().push(model(5));
    doc["next"] = json!(6);
    let parts = &mut doc["items"][2];
    parts["camera"] = json!({"yaw": 1.0});
    parts["light"] = json!({"yaw": 1.0});
    parts["pose"] = json!({"joints": {"a": [1.0, 0.0, 0.0]}});
    parts["ink"] = json!([{"color": "#ff855e", "size": 0.01, "at": [0, 0, 0.5, 0.5]}]);
    let (read, lost) = load(&doc);
    assert_eq!(lost, 0);
    // What is left out of a camera or light keeps its usual value.
    let parts = read.items[2].model().unwrap();
    assert_eq!((parts.camera.zoom, parts.light.power), (1.0, 1.0));
    for object in [
        "",
        "/items/0",
        "/items/2",
        "/items/2/camera",
        "/items/2/light",
        "/items/2/pose",
        "/items/2/ink/0",
        "/navigation",
        "/navigation/views/A",
        "/comments/0",
        "/comments/0/thread/0",
        "/view",
    ] {
        let mut doc = doc.clone();
        doc.pointer_mut(object).unwrap()["newer"] = json!({"a": [1]});
        let (read, lost) = load(&doc);
        assert_eq!(lost, 1, "{object}");
        assert_eq!((read.items.len(), read.comments.len()), (3, 1), "{object}");
        assert_eq!(names(&read).0.len() + names(&read).1.len(), 4, "{object}");
    }
}

/// A field another kind of item has is just as unknown on this one.
#[test]
fn fields_the_kind_does_not_have_are_counted() {
    for (key, value) in [
        ("text", json!("words")),
        ("points", json!([[1, 2]])),
        ("pressure", json!([1])),
        ("camera", json!({"yaw": 1})),
        (
            "ink",
            json!([{"color": "#ff855e", "size": 0.1, "at": [0, 0, 0, 0]}]),
        ),
        ("figure", json!("man")),
        ("time", json!(1)),
    ] {
        let (doc, lost) = damaged(&format!("/items/0/{key}"), value);
        assert_eq!((lost, doc.items.len()), (1, 2), "{key}");
    }
}

#[test]
fn a_name_given_twice_is_counted() {
    let text = serde_json::to_string(&board()).unwrap();
    let once = format!("\"B\":{}", view(2.0));
    for (from, to) in [
        (once.clone(), format!("{once},{once}")),
        ("\"G\":[1]".into(), "\"G\":[1],\"G\":[2]".into()),
        (
            "\"revision\":1".into(),
            "\"revision\":1,\"revision\":1".into(),
        ),
    ] {
        assert!(text.contains(&from), "{from}");
        let text = text.replace(&from, &to);
        let (doc, lost) = Document::parse_loose(text.as_bytes()).unwrap();
        assert_eq!(lost, 1, "{to}");
        assert_eq!(doc.navigation.views.len(), 2);
    }
}

#[test]
fn replaced_item_details_are_counted() {
    for (key, bad) in [
        ("turns", json!(1.5)),
        ("pixels", json!([0, 2])),
        ("group", json!("x")),
    ] {
        let mut doc = board();
        doc["items"][0][key] = bad;
        newer(&mut doc);
        let (doc, lost) = load(&doc);
        assert_eq!((lost, doc.items.len()), (2, 2), "{key}");
    }
    // Twins: both stay, one under a new number.
    let (doc, lost) = damaged("/items/1/id", json!(1));
    assert_eq!((lost > 0, doc.items.len()), (true, 2));
    assert_ne!(doc.items[0].id, doc.items[1].id);
    // Numbers too large to count on from.
    for id in [u64::MAX, u64::MAX - 1, 1 << 60] {
        let (doc, lost) = damaged("/items/1/id", json!(id));
        assert_eq!(doc.items.len(), 2);
        assert!(
            lost > 0 && doc.items[1].id < doc.next && doc.next < 1 << 54,
            "{id}"
        );
    }
}

#[test]
fn replaced_model_settings_are_counted() {
    for (key, bad) in [
        ("camera", json!(5)),
        ("camera", json!({"yaw": "x"})),
        ("light", json!({"power": []})),
        ("pose", json!(5)),
        ("pose", json!({"joints": 5})),
        ("pose", json!({"joints": {"a": [1, 2]}})),
        ("pose", json!({"joints": {"a".repeat(81): [1, 2, 3]}})),
        ("pose", json!({"joints": {}, "lift": 9})),
        ("pose", json!({"joints": {}, "lift": "x"})),
        ("ink", json!(5)),
        (
            "ink",
            json!([{"color": "red", "size": 0.01, "at": [0, 0, 0, 0]}]),
        ),
        (
            "ink",
            json!([{"color": "#ff855e", "size": 9, "at": [0, 0, 0, 0]}]),
        ),
        ("time", json!(-1)),
    ] {
        let mut doc = board();
        doc["items"][0] = model(1);
        doc["items"][0][key] = bad.clone();
        doc["extra"] = json!(1);
        let (read, lost) = load(&doc);
        assert_eq!((lost, read.items.len()), (2, 2), "{key} {bad}");
        assert!(matches!(read.items[0].shape, Shape::Model(_)));
    }
    let strokes: Vec<Value> = (0..4003)
        .map(|_| json!({"color": "#ff855e", "size": 0.01, "at": [0, 0, 0, 0]}))
        .collect();
    let mut doc = board();
    doc["items"][0] = model(1);
    doc["items"][0]["ink"] = strokes.into();
    doc["extra"] = json!(1);
    let (read, lost) = load(&doc);
    assert_eq!((read.items[0].model().unwrap().ink.len(), lost), (4000, 4));
}

/// Settings that only mean the same thing differently cost nothing.
#[test]
fn harmless_differences_are_not_counted() {
    let mut doc = board();
    doc["items"][0]["turns"] = json!(-1);
    doc["items"][0]["source"] = json!(null);
    doc["items"][0]["text"] = json!(null);
    doc["items"][0]["paused"] = json!(false);
    doc["items"][1] = model(2);
    doc["items"][1]["pose"] = json!({"joints": {"a": [360.0, 0.0, 0.0]}, "lift": 0.0});
    doc.as_object_mut().unwrap().remove("format");
    assert_eq!(load(&doc).1, 0);
}

/// A board with nothing on it can still have a bad setting.
#[test]
fn a_bad_setting_does_not_refuse_an_empty_board() {
    let (doc, lost) = load(&json!({"items": [], "background": 7, "next": 1,
                                   "view": view(1.0), "revision": 0}));
    assert_eq!((doc.items.len(), lost), (0, 1));
}

/// As `src/board.rs` on `main` writes it.
#[test]
fn a_board_from_the_gtk_editor_is_healthy() {
    let (doc, lost) = load(&json!({"format": "refdesk/1", "items": [
            {"id": 1, "bounds": [0.0, 0.0, 640.0, 480.0], "color": "#ffe4a1", "size": 1.0, "kind": "image",
             "asset": "1-1.jpg", "name": "Handle.jpg", "source": "R05/01.jpg", "pixels": [1280, 960],
             "turns": 3, "mirror": true, "crop": [0.1, 0.1, 0.5, 0.5]},
            {"id": 2, "bounds": [670.0, 20.0, 320.0, 110.0], "color": "#ffe4a1", "size": 18.0, "kind": "note",
             "text": "Compare edge profiles", "min_height": 110.0},
            {"id": 3, "bounds": [510.0, 145.0, 180.0, 55.0], "color": "#ff855e", "size": 4.0, "kind": "stroke",
             "points": [[690.0, 145.0], [510.0, 200.0]]},
            {"id": 4, "bounds": [510.0, 145.0, 180.0, 55.0], "color": "#ff855e", "size": 4.0, "kind": "arrow",
             "points": [[690.0, 145.0], [510.0, 200.0]]},
            {"id": 5, "bounds": [0.0, 0.0, 5.0, 5.0], "color": "#ff855e", "size": 3.0, "kind": "rect"}],
        "navigation": {"views": {"Detail": {"center": [220.0, 120.0], "zoom": 2.0}},
                       "groups": {"Studies/Handles": [1, 2]}},
        "next": 6, "view": {"center": [485.0, 240.0], "zoom": 1.0}, "revision": 1}));
    assert_eq!((lost, doc.items.len()), (0, 5));
}

/// The operations of `examples/study.json`, as the items they become.
#[test]
fn the_study_example_is_healthy() {
    let study: Value = serde_json::from_str(include_str!("../../../examples/study.json")).unwrap();
    let items: Vec<Value> = study["ops"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(n, op)| {
            let mut item = op.clone();
            let fields = item.as_object_mut().unwrap();
            let kind = fields.remove("op").unwrap();
            let number = |v: Option<Value>, or: f64| v.and_then(|v| v.as_f64()).unwrap_or(or);
            let (x, y) = (
                number(fields.remove("x"), 0.0),
                number(fields.remove("y"), 0.0),
            );
            let (w, h) = (
                number(fields.remove("width"), 100.0),
                number(fields.remove("height"), 100.0),
            );
            if fields.remove("path").is_some() {
                fields.extend(image(0).as_object().unwrap().clone());
            }
            fields.entry("bounds").or_insert(json!([x, y, w, h]));
            fields.entry("color").or_insert(json!("#ffe4a1"));
            fields.entry("size").or_insert(json!(3.0));
            fields.insert("kind".into(), kind);
            fields.insert("id".into(), json!(n + 1));
            item
        })
        .collect();
    let count = items.len();
    let (doc, lost) = load(
        &json!({"format": "refdesk/1", "items": items, "next": count + 1,
                                   "view": view(1.0), "revision": 1}),
    );
    assert_eq!((lost, doc.items.len()), (0, count));
}

#[test]
fn a_board_written_by_this_build_is_healthy() {
    let web = include_bytes!("fixtures/web-v2.refdesk");
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(web).unwrap();
    assert_eq!(PackedBoard::open_loose(file.path()).unwrap().lost, 0);

    let js: Value = serde_json::from_str(include_str!("fixtures/core-js.json")).unwrap();
    let mut doc = board();
    doc["format"] = json!("refdesk/2");
    doc["items"] = js["items"].clone();
    let mut full = model(20);
    full["camera"] =
        json!({"yaw": 1.5, "pitch": 2.0, "zoom": 1.0, "fov": 30.0, "x": 0.5, "y": 0.5});
    full["light"] = json!({"yaw": 1.5, "pitch": 2.0, "power": 1.0});
    full["look"] = json!("wire");
    full["figure"] = json!("man");
    full["pose"] = json!({"joints": {"armL": [2.55, 0.0, 9.0]}, "lift": 0.5});
    full["ink"] = json!([{"color": "#ff855e", "size": 0.01, "at": [0.0, 7.0, 0.25, 0.5]}]);
    full["clip"] = json!(1);
    full["time"] = json!(0.5);
    full["shadow"] = json!(false);
    for (key, value) in [
        ("rot", json!(1.5)),
        ("opacity", json!(0.5)),
        ("gray", json!(true)),
        ("locked", json!(true)),
        ("hidden", json!(true)),
        ("group", json!(9)),
    ] {
        full[key] = value;
    }
    doc["items"].as_array_mut().unwrap().push(full);
    doc["comments"] = json!([{"id": 21, "at": [1.0, 2.0], "on": 1, "uv": [0.5, 0.5], "done": true,
                              "thread": [note("a")]}]);
    doc["next"] = json!(22);
    let (read, lost) = load(&doc);
    assert_eq!(lost, 0);
    // Saving and opening it again changes nothing.
    let saved = serde_json::to_value(&read).unwrap();
    let (again, lost) = load(&saved);
    assert_eq!(lost, 0);
    assert_eq!(serde_json::to_value(&again).unwrap(), saved);
    assert_eq!(
        saved["items"].as_array().unwrap().last().unwrap()["pose"]["joints"]["armL"][0],
        2.55
    );
}

#[test]
fn a_cut_out_without_its_original_is_counted() {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut item = image(1);
    item["cut"] = json!("gone.png");
    let doc = json!({"format": "refdesk/1", "items": [item], "next": 2, "view": view(1.0), "revision": 1});
    for (name, bytes) in [
        ("mimetype", b"application/x-refdesk".to_vec()),
        ("images/a.png", b"a".to_vec()),
        ("manifest.json", br#"{"format":"refdesk-zip/1"}"#.to_vec()),
        ("board.json", serde_json::to_vec(&doc).unwrap()),
        ("sketches/paths.json", b"[]".to_vec()),
        ("preview.png", Vec::new()),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(&zip.finish().unwrap().into_inner()).unwrap();
    let board = PackedBoard::open_loose(file.path()).unwrap();
    assert_eq!((board.lost, board.items.len()), (1, 1));
}

#[test]
fn hostile_text_is_an_error_or_a_count_never_a_panic() {
    let good = serde_json::to_vec(&board()).unwrap();
    for n in 0..good.len() {
        assert!(Document::parse_loose(&good[..n]).is_err());
        for byte in [b'"', b'9', b'-', b'[', b'{', b'e', 0] {
            let mut bad = good.clone();
            bad[n] = byte;
            let _ = Document::parse_loose(&bad);
        }
    }
    let deep = format!(
        "{{\"items\":[],\"x\":{}{}}}",
        "[".repeat(100_000),
        "]".repeat(100_000)
    );
    assert!(Document::parse_loose(deep.as_bytes()).is_err());
}
