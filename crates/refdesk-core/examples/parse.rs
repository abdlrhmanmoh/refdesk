//! Times reading and writing a large board.json:
//! `cargo run --release -p refdesk-core --example parse`.
use refdesk_core::document::Document;
use serde_json::{Value, json};
use std::{hint::black_box, time::Instant};

fn board(count: usize) -> Vec<u8> {
    let items: Vec<Value> = (0..count)
        .map(|n| {
            let id = n as u64 + 1;
            let at = [(n % 141) as f64 * 210.5, (n / 141) as f64 * 160.25];
            let bounds = [at[0], at[1], 200., 150.];
            match n % 4 {
                0 | 1 => json!({"id":id,"bounds":bounds,"color":"#ffe4a1","size":1.0,"kind":"image",
                    "asset":format!("{n}-{id}.jpg"),"name":format!("Reference {n}.jpg"),
                    "source":"R05/Views/01.jpg","pixels":[1920,1080],"turns":0,"mirror":false}),
                2 => json!({"id":id,"bounds":bounds,"color":"#ffe4a1","size":18.0,"kind":"note",
                    "text":"Compare the edge profiles with the second study"}),
                _ => json!({"id":id,"bounds":bounds,"color":"#ff855e","size":3.0,"kind":"stroke",
                    "points":(0..24).map(|k| [at[0] + k as f64 * 8.5, at[1] + (k % 5) as f64 * 3.25]).collect::<Vec<_>>()}),
            }
        })
        .collect();
    serde_json::to_vec(&json!({"format":"refdesk/1","items":items,"next":count + 1,
        "view":{"center":[0,0],"zoom":1.0},"revision":1}))
    .unwrap()
}

fn median(mut run: impl FnMut()) -> f64 {
    let mut times: Vec<f64> = (0..15)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

fn main() {
    for count in [5_000, 20_000] {
        let bytes = board(count);
        let doc: Document = serde_json::from_slice(&bytes).unwrap();
        let parse = median(|| {
            black_box(serde_json::from_slice::<Document>(&bytes).unwrap());
        });
        let loose = median(|| {
            black_box(Document::parse_loose(&bytes).unwrap());
        });
        let write = median(|| {
            black_box(serde_json::to_vec(&doc).unwrap());
        });
        println!(
            "{count} items, {:.1} MB: parse {parse:.1} ms, parse_loose {loose:.1} ms, write {write:.1} ms",
            bytes.len() as f64 / 1e6
        );
    }
}
