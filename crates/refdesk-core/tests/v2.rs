//! Boards written by the web version keep every field when saved again.
use refdesk_core::{Item, Shape, document::Document};
use serde_json::{Value, json};

#[test]
fn web_items_survive_a_round_trip() {
    let doc = json!({
        "format": "refdesk/2", "next": 12, "revision": 4,
        "view": {"center": [1.5, 2.5], "zoom": 2.5},
        "background": "#f3efe6",
        "comments": [{"id": 11, "at": [5.5, 6.5], "on": 2, "uv": [0.5, 0.25],
                      "thread": [{"by": "", "text": "Longer", "time": 1700000000000.0},
                                 {"by": "Claude", "text": "Done", "time": 1700000001000.0}]}],
        "items": [
            {"id": 1, "kind": "image", "asset": "1-1.png", "cut": "1-0.jpg", "name": "Hand", "turns": 1,
             "mirror": true, "pixels": [640, 480], "bounds": [0.5, 0.5, 48.5, 64.5], "color": "#ffe4a1",
             "size": 1.0, "rot": 12.5, "opacity": 0.5, "gray": true, "locked": true, "group": 9},
            {"id": 2, "kind": "model", "asset": "2-1.glb", "name": "Man", "figure": "man", "color": "#ffe4a1",
             "size": 1.0, "bounds": [0.5, 0.5, 300.5, 450.5], "look": "clay", "shadow": false, "time": 0.5, "clip": 1,
             "camera": {"yaw": 24.5, "pitch": 8.5, "zoom": 1.5, "fov": 30.5, "x": 0.5, "y": 0.5},
             "light": {"yaw": -40.5, "pitch": 50.5, "power": 1.5},
             "pose": {"joints": {"armL": [2.5, 0.5, 9.5]}, "lift": 0.5},
             "ink": [{"color": "#ff855e", "size": 0.01, "at": [0.0, 7.0, 0.25, 0.5]}]},
            {"id": 3, "kind": "video", "asset": "3-1.mp4", "name": "Clip", "turns": 0, "mirror": false,
             "bounds": [0.5, 0.5, 64.5, 48.5], "color": "#ffe4a1", "size": 1.0},
            {"id": 4, "kind": "stroke", "points": [[0.5, 0.5], [9.5, 9.5]], "pressure": [0.5, 1.5],
             "bounds": [0.5, 0.5, 9.5, 9.5], "color": "#ff855e", "size": 3.5, "hidden": true}
        ]
    });
    let read: Document = serde_json::from_value(doc.clone()).unwrap();
    read.validate().unwrap();
    assert_eq!(read.needed_format(), "refdesk/2");
    assert_eq!(serde_json::to_value(&read).unwrap(), doc);
}

/// The released GTK editor must keep opening plain boards saved by this one.
#[test]
fn plain_items_stay_as_they_were_in_version_1() {
    let plain: Value = json!({"id": 1, "kind": "image", "asset": "a.png", "name": "A", "turns": 0,
        "mirror": false, "bounds": [0.5, 0.5, 4.5, 4.5], "color": "#ffe4a1", "size": 1.5});
    let item: Item = serde_json::from_value(plain.clone()).unwrap();
    assert!(matches!(item.shape, Shape::Image(_)));
    assert_eq!(serde_json::to_value(&item).unwrap(), plain);
}

#[test]
fn rotation_applies_to_hits_boxes_and_the_eraser() {
    let mut item = Item::new(1, Shape::Rect, [0., 40., 100., 20.], "#ff855e", 2.);
    item.rot = 90.;
    let [x, y, w, h] = item.outline();
    assert!(
        (x - 40.).abs() < 1e-9
            && y.abs() < 1e-9
            && (w - 20.).abs() < 1e-9
            && (h - 100.).abs() < 1e-9
    );
    assert!(item.hit([50., 0.], 1.) && !item.hit([0., 50.], 1.));
    assert!(item.erased_by([30., 5.], [70., 5.], 1.));
}
