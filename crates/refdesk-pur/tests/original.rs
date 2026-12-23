//! The boards in `fixtures/` must give the items the web version makes of them.
//! `fixtures/make.cjs` wrote the expected values with the original code.

use refdesk_pur::{Entry, Skipped, is_pur, note_item, read, to_item};
use serde_json::{Value, json};
use std::collections::HashMap;

fn measure(text: &str, size: f64) -> [f64; 2] {
    let longest = text.split('\n').map(|l| l.chars().count()).max().unwrap();
    [
        longest as f64 * size * 0.5 + size,
        text.split('\n').count() as f64 * size * 1.5,
    ]
}

fn fnv(bytes: &[u8]) -> u32 {
    bytes.iter().fold(2_166_136_261, |h, &b| {
        (h ^ u32::from(b)).wrapping_mul(16_777_619)
    })
}

fn same(got: &Value, want: &Value, at: &str) {
    match (got, want) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            assert!((a - b).abs() < 1e-6, "{at}: {a} instead of {b}");
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{at}: {got} instead of {want}");
            for (n, (a, b)) in a.iter().zip(b).enumerate() {
                same(a, b, &format!("{at}[{n}]"));
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            let keys = |m: &serde_json::Map<String, Value>| m.keys().cloned().collect::<Vec<_>>();
            assert_eq!(keys(a), keys(b), "{at}: {got} instead of {want}");
            for (k, v) in a {
                same(v, &b[k], &format!("{at}.{k}"));
            }
        }
        _ => assert_eq!(got, want, "{at}"),
    }
}

fn check(bytes: &[u8], expected: &str) {
    assert!(is_pur(bytes));
    let board = read(bytes).unwrap();
    let want: Value = serde_json::from_str(expected).unwrap();
    let mut keys = HashMap::new();
    let mut assets = serde_json::Map::new();
    let items: Vec<Value> = board
        .entries
        .iter()
        .enumerate()
        .map(|(n, entry)| {
            let mut item = match entry {
                Entry::Note(note) => note_item(note, measure),
                Entry::Image(image) => {
                    let next = keys.len();
                    let asset = keys.entry(image.key).or_insert(format!("a{next}.png"));
                    assets.insert(asset.clone(), json!([image.data.len(), fnv(&image.data)]));
                    // The fixtures hold PNG files only.
                    let pixels = [16, 20]
                        .map(|at| u32::from_be_bytes(image.data[at..at + 4].try_into().unwrap()));
                    to_item(image, asset, pixels)
                }
            };
            item.id = n as u64 + 1;
            item.valid().unwrap();
            serde_json::to_value(item).unwrap()
        })
        .collect();
    same(&Value::Array(items), &want["items"], "items");
    same(&Value::Object(assets), &want["assets"], "assets");
    let count = |k: &str| want["skipped"][k].as_u64().unwrap() as usize;
    assert_eq!(
        board.skipped,
        Skipped {
            linked: count("linked"),
            drawings: count("drawings"),
            damaged: 0
        }
    );
}

macro_rules! fixture {
    ($name:ident) => {
        #[test]
        fn $name() {
            check(
                include_bytes!(concat!("fixtures/", stringify!($name), ".pur")),
                include_str!(concat!("fixtures/", stringify!($name), ".json")),
            );
        }
    };
}
fixture!(v1);
fixture!(v2);
fixture!(made1);
fixture!(made2);

#[test]
fn a_picture_shown_many_times_is_held_once() {
    let board = read(include_bytes!("fixtures/made2.pur")).unwrap();
    let images: Vec<_> = board
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Image(i) => Some(i),
            Entry::Note(_) => None,
        })
        .collect();
    for a in &images {
        for b in &images {
            assert_eq!(a.key == b.key, std::sync::Arc::ptr_eq(&a.data, &b.data));
        }
    }
    assert!(images.len() > images.iter().filter(|i| i.key == 1).count());
    assert_eq!(images.iter().filter(|i| i.key == 1).count(), 2);
}
