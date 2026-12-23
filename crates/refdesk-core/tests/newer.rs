//! What a newer version wrote is read, kept and written back, and told apart
//! from damage.
use refdesk_core::{
    Edit, Item,
    document::{Document, Lost},
};
use serde_json::{Value, json};

const KEPT: Lost = Lost {
    damaged: 0,
    newer: 0,
};

/// A healthy version 2 board with something in every place.
fn board() -> Value {
    json!({
        "format": "refdesk/2", "next": 12, "revision": 4,
        "view": {"center": [1.5, 2.5], "zoom": 2.5},
        "navigation": {"views": {"A": {"center": [0.5, 0.5], "zoom": 1.5}}, "groups": {"G": [1, 3]}},
        "comments": [{"id": 11, "at": [5.5, 6.5], "on": 2, "uv": [0.5, 0.25],
                      "thread": [{"by": "", "text": "Longer", "time": 1700000000000.0}]}],
        "items": [
            {"id": 1, "kind": "image", "asset": "1-1.png", "name": "Hand", "turns": 1, "mirror": true,
             "bounds": [0.5, 0.5, 48.5, 64.5], "color": "#ffe4a1", "size": 1.5},
            {"id": 2, "kind": "model", "asset": "2-1.glb", "name": "Man", "color": "#ffe4a1", "size": 1.5,
             "bounds": [0.5, 0.5, 300.5, 450.5], "look": "clay",
             "camera": {"yaw": 24.5, "pitch": 8.5, "zoom": 1.5, "fov": 30.5, "x": 0.5, "y": 0.5},
             "light": {"yaw": -40.5, "pitch": 50.5, "power": 1.5},
             "pose": {"joints": {"armL": [2.5, 0.5, 9.5]}},
             "ink": [{"color": "#ff855e", "size": 0.01, "at": [0.0, 7.0, 0.25, 0.5]}]},
            {"id": 3, "kind": "stroke", "points": [[0.5, 0.5], [9.5, 9.5]], "pressure": [0.5, 1.5],
             "bounds": [0.5, 0.5, 9.5, 9.5], "color": "#ff855e", "size": 3.5},
            {"id": 4, "kind": "note", "text": "words", "bounds": [0.5, 0.5, 90.5, 20.5],
             "color": "#ffe4a1", "size": 18.5}
        ]
    })
}

/// Every object of the board, by its place.
const PLACES: [&str; 14] = [
    "",
    "/view",
    "/navigation",
    "/navigation/views/A",
    "/comments/0",
    "/comments/0/thread/0",
    "/items/0",
    "/items/1",
    "/items/1/camera",
    "/items/1/light",
    "/items/1/pose",
    "/items/1/ink/0",
    "/items/2",
    "/items/3",
];

fn hologram(id: u64) -> Value {
    json!({"id": id, "kind": "hologram", "bounds": "everywhere", "size": [1, {"deep": null}], "points": 7})
}

fn load(doc: &Value) -> (Document, Lost) {
    Document::parse_loose(&serde_json::to_vec(doc).unwrap()).unwrap()
}

fn written(doc: &Document) -> Value {
    serde_json::from_slice(&serde_json::to_vec(doc).unwrap()).unwrap()
}

#[test]
fn unknown_fields_anywhere_are_written_back_unchanged() {
    let field = json!({"a": [1, 2.5, null, {"b": "ü\n"}], "id": 1});
    let mut all = board();
    for place in PLACES {
        let mut one = board();
        for doc in [&mut one, &mut all] {
            doc.pointer_mut(place).unwrap()["newer"] = field.clone();
        }
        let (doc, lost) = load(&one);
        assert_eq!((lost, written(&doc)), (KEPT, one), "{place}");
    }
    let (doc, lost) = load(&all);
    assert_eq!((lost, written(&doc)), (KEPT, all));
}

/// A field another kind of item has is just as unknown on this one.
#[test]
fn fields_the_kind_does_not_have_are_kept() {
    for (key, value) in [
        ("text", json!("words")),
        ("points", json!([[1, 2]])),
        ("pressure", json!("strong")),
        ("camera", json!({"yaw": 1})),
        ("ink", json!([{"color": "red"}])),
        ("look", json!("toon")),
        ("time", json!(-1)),
    ] {
        let mut doc = board();
        doc["items"][0][key] = value;
        let (read, lost) = load(&doc);
        assert_eq!((lost, written(&read)), (KEPT, doc), "{key}");
    }
}

#[test]
fn items_of_unknown_kinds_keep_their_place_and_their_groups() {
    let mut doc = board();
    let items = doc["items"].as_array_mut().unwrap();
    items.insert(0, hologram(7));
    items.insert(3, hologram(8));
    doc["navigation"]["groups"]["H"] = json!([8]);
    let (mut read, lost) = load(&doc);
    assert_eq!((lost, read.unknown_items()), (KEPT, 2));
    assert_eq!(written(&read), doc);

    // Nothing the window does to items reaches them.
    let all = read.items.iter().map(|i| i.id).collect();
    Edit::Remove(all).apply(read.items_mut(), 12).unwrap();
    let left: Vec<u64> = read.items.iter().map(|i| i.id).collect();
    assert_eq!(left, [7, 8]);
}

/// A board may hold nothing else, and then it still opens.
#[test]
fn a_board_of_unknown_items_opens_unless_the_rest_was_damaged() {
    let mut doc = board();
    doc["comments"] = json!([]);
    doc["navigation"] = json!({});
    doc["items"] = json!([hologram(1)]);
    assert_eq!(load(&doc).0.unknown_items(), 1);
    doc["items"] = json!([hologram(1), {"id": 2, "kind": "note"}]);
    assert!(Document::parse_loose(&serde_json::to_vec(&doc).unwrap()).is_err());
}

#[test]
fn ids_stay_unique_and_below_next_with_unknown_items() {
    for (id, next) in [
        (json!(1), json!(12)),
        (json!(null), json!(12)),
        (json!("x"), json!(12)),
        (json!(u64::MAX), json!(12)),
        (json!(40), json!(12)),
    ] {
        let mut doc = board();
        doc["items"].as_array_mut().unwrap().push(hologram(0));
        doc["items"][4]["id"] = id.clone();
        doc["next"] = next;
        let (read, lost) = load(&doc);
        assert!(lost.damaged > 0 && lost.newer == 0, "{id}");
        let ids: Vec<u64> = read.items.iter().map(|i| i.id).collect();
        assert_eq!(ids[..4], [1, 2, 3, 4], "{id}");
        assert!(
            !ids[..4].contains(&ids[4]) && ids[4] != 11 && ids[4] < read.next,
            "{id}: {ids:?}"
        );
        let saved = written(&read);
        assert_eq!(saved["items"][4]["id"], ids[4], "{id}");
        assert_eq!(saved["items"][4]["bounds"], "everywhere");
        assert_eq!(load(&saved).1, KEPT);
    }
}

/// One damaged value costs nothing of what is merely new.
#[test]
fn damage_beside_new_things_is_counted_alone() {
    let mut doc = board();
    for place in PLACES {
        doc.pointer_mut(place).unwrap()["newer"] = json!([1]);
    }
    let items = doc["items"].as_array_mut().unwrap();
    items.push(hologram(9));
    items.push(json!({"id": 10, "kind": "note"}));
    items[2]["text"] = json!("label");
    doc["background"] = json!("red");
    let (read, lost) = load(&doc);
    assert_eq!(
        lost,
        Lost {
            damaged: 2,
            newer: 0
        }
    );
    doc["items"].as_array_mut().unwrap().pop();
    doc.as_object_mut().unwrap().remove("background");
    assert_eq!(written(&read), doc);
}

/// Names given twice are damage as before, also inside what is new.
#[test]
fn a_new_name_given_twice_is_damage() {
    let text = serde_json::to_string(&board()).unwrap();
    let text = text.replacen("\"revision\"", "\"glow\":1,\"glow\":2,\"revision\"", 1);
    let (read, lost) = Document::parse_loose(text.as_bytes()).unwrap();
    assert_eq!((lost.damaged, lost.newer), (1, 0));
    assert_eq!(written(&read)["glow"], 2);
}

#[test]
fn what_cannot_be_kept_is_counted_as_new() {
    // A model always has a look, so there is no place for another.
    let mut doc = board();
    doc["items"][1]["look"] = json!("toon");
    let (read, lost) = load(&doc);
    assert_eq!((lost.damaged, lost.newer), (0, 1));
    doc["items"][1]["look"] = json!("color");
    assert_eq!(written(&read), doc);

    // Over the limits.
    let deep = (0..80).fold(json!(1), |v, _| json!([v]));
    let mut doc = board();
    doc["items"][0]["deep"] = deep.clone();
    doc["items"][0]["glow"] = json!(1);
    let mut item = hologram(9);
    item["deep"] = deep;
    doc["items"].as_array_mut().unwrap().push(item);
    doc["navigation"]["groups"] = json!({"G": [1, 9], "H": [9]});
    let (read, lost) = load(&doc);
    assert_eq!((lost.damaged, lost.newer), (0, 2));
    let saved = written(&read);
    assert_eq!(saved["items"][0]["glow"], 1);
    assert!(saved["items"][0].get("deep").is_none());
    assert_eq!(saved["items"].as_array().unwrap().len(), 4);
    assert_eq!(saved["navigation"]["groups"], json!({"G": [1]}));
}

/// Version 1 editors would take a version 2 board with unknown parts for less
/// than it is, so it stays one as long as it has them.
#[test]
fn the_format_does_not_fall_below_what_new_parts_came_in() {
    let plain = |format: &str| {
        let mut doc = board();
        doc["format"] = json!(format);
        doc["items"].as_array_mut().unwrap().remove(1);
        doc["comments"] = json!([]);
        doc
    };
    assert_eq!(load(&plain("refdesk/2")).0.needed_format(), "refdesk/1");
    for place in [
        "",
        "/view",
        "/navigation",
        "/navigation/views/A",
        "/items/0",
    ] {
        for format in ["refdesk/1", "refdesk/2"] {
            let mut doc = plain(format);
            doc.pointer_mut(place).unwrap()["newer"] = json!(1);
            assert_eq!(load(&doc).0.needed_format(), format, "{place}");
        }
    }
    let mut doc = plain("refdesk/2");
    doc["items"].as_array_mut().unwrap().push(hologram(9));
    let (mut read, _) = load(&doc);
    assert_eq!(read.needed_format(), "refdesk/2");
    read.items_mut().pop();
    assert_eq!(read.needed_format(), "refdesk/1");
}

/// What the window clones and compares all the time.
#[test]
fn copies_share_what_is_new() {
    let mut doc = board();
    doc["items"][0]["newer"] = json!({"a": 1});
    let (read, _) = load(&doc);
    let copy: Item = read.items[0].clone();
    assert_eq!(copy, read.items[0]);
    assert_eq!(copy.extra.names().collect::<Vec<_>>(), ["newer"]);
    doc["items"][0]["newer"] = json!({"a": 2});
    assert_ne!(copy, load(&doc).0.items[0]);
}

#[test]
fn a_newer_format_is_still_refused() {
    let mut doc = board();
    doc["format"] = json!("refdesk/3");
    let error = Document::parse_loose(&serde_json::to_vec(&doc).unwrap()).err();
    assert!(error.unwrap().to_string().contains("newer version"));
}

#[test]
fn hostile_new_parts_are_an_error_or_a_count_never_a_panic() {
    let mut doc = board();
    for place in PLACES {
        doc.pointer_mut(place).unwrap()["newer"] = json!({"a": [1, "b.png"]});
    }
    doc["items"].as_array_mut().unwrap().push(hologram(9));
    let good = serde_json::to_vec(&doc).unwrap();
    for n in 0..good.len() {
        for byte in [b'"', b'9', b'-', b'[', b'{', b'e', 0] {
            let mut bad = good.clone();
            bad[n] = byte;
            if let Ok((read, _)) = Document::parse_loose(&bad) {
                read.validate().unwrap();
                // What was kept can be read again.
                let (_, lost) = load(&written(&read));
                assert_eq!(lost, KEPT, "{n} {byte}");
            }
        }
    }
}
