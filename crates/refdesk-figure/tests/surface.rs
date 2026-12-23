//! The skin on its own terms: closed, manifold, weighted and repeatable.
use refdesk_figure::{Build, glb};
use std::collections::HashMap;

struct Mesh {
    pos: Vec<[f32; 3]>,
    nor: Vec<[f32; 3]>,
    joints: Vec<[u8; 4]>,
    weights: Vec<[u8; 4]>,
    triangles: Vec<[u32; 3]>,
}

fn open(glb: &[u8]) -> Mesh {
    let word = |at: usize| u32::from_le_bytes(glb[at..at + 4].try_into().unwrap()) as usize;
    let n = word(12);
    let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + n]).unwrap();
    let bin = &glb[28 + n..];
    let primitive = &doc["meshes"][0]["primitives"][0];
    let bytes = |accessor: &serde_json::Value| {
        let a = &doc["accessors"][accessor.as_u64().unwrap() as usize];
        let view = &doc["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
        let at = view["byteOffset"].as_u64().unwrap() as usize;
        &bin[at..at + view["byteLength"].as_u64().unwrap() as usize]
    };
    let attribute = |a: &str| bytes(&primitive["attributes"][a]);
    let vectors = |b: &[u8]| {
        b.chunks_exact(12)
            .map(|v| {
                std::array::from_fn(|k| f32::from_le_bytes(v[k * 4..k * 4 + 4].try_into().unwrap()))
            })
            .collect()
    };
    let fours = |b: &[u8]| b.chunks_exact(4).map(|v| v.try_into().unwrap()).collect();
    let indices: Vec<u32> = bytes(&primitive["indices"])
        .chunks_exact(2)
        .map(|b| u32::from(u16::from_le_bytes([b[0], b[1]])))
        .collect();
    Mesh {
        pos: vectors(attribute("POSITION")),
        nor: vectors(attribute("NORMAL")),
        joints: fours(attribute("JOINTS_0")),
        weights: fours(attribute("WEIGHTS_0")),
        triangles: indices
            .chunks_exact(3)
            .map(|t| [t[0], t[1], t[2]])
            .collect(),
    }
}

#[test]
fn the_skin_is_closed_manifold_and_fully_weighted() {
    for build in Build::ALL {
        let name = build.name();
        let mesh = open(&glb(build));
        let count = mesh.pos.len();
        assert!(count > 20_000 && count <= usize::from(u16::MAX), "{name}");
        assert_eq!(mesh.nor.len(), count);
        assert_eq!(mesh.joints.len(), count);
        assert_eq!(mesh.weights.len(), count);

        // Every edge is walked once each way: closed, and wound the same way.
        let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
        // Around each vertex, which neighbour follows which.
        let mut fans: Vec<HashMap<u32, u32>> = vec![HashMap::new(); count];
        for t in &mesh.triangles {
            assert!(t[0] != t[1] && t[1] != t[2] && t[2] != t[0], "{name}");
            for e in 0..3 {
                let (a, b, c) = (t[e], t[(e + 1) % 3], t[(e + 2) % 3]);
                *edges.entry((a, b)).or_default() += 1;
                fans[a as usize].insert(b, c);
            }
        }
        for (&(a, b), &n) in &edges {
            assert_eq!(n, 1, "{name}: edge {a}-{b} is used twice");
            assert!(edges.contains_key(&(b, a)), "{name}: hole at {a}-{b}");
        }
        // One fan around every vertex, so no two sheets meet in a point.
        for (v, fan) in fans.iter().enumerate() {
            let start = *fan.keys().next().expect("no unused vertex");
            let (mut at, mut steps) = (fan[&start], 1);
            while at != start {
                at = fan[&at];
                steps += 1;
            }
            assert_eq!(steps, fan.len(), "{name}: vertex {v} is pinched");
        }
        // Wound so that the volume is positive: faces look outwards.
        let volume: f64 = mesh
            .triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|v| mesh.pos[v as usize].map(f64::from));
                a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                    + a[2] * (b[0] * c[1] - b[1] * c[0])
            })
            .sum::<f64>()
            / 6.0;
        assert!(volume > 0.02 && volume < 0.2, "{name}: {volume}");

        for n in &mesh.nor {
            let l = n.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!((l - 1.0).abs() < 1e-5, "{name}: normal of length {l}");
        }
        for (w, j) in mesh.weights.iter().zip(&mesh.joints) {
            assert_eq!(w.iter().map(|&v| u32::from(v)).sum::<u32>(), 255, "{name}");
            assert!(j.iter().all(|&j| j < 27));
        }
    }
}

#[test]
fn the_same_build_gives_the_same_bytes() {
    for build in Build::ALL {
        let first = glb(build);
        for _ in 0..3 {
            assert!(glb(build) == first, "{}", build.name());
        }
    }
}
