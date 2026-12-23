//! The figure as a GLB file: one skin over named joints. Boards made by the web
//! version hold these files, so the names and `extras` must keep their meaning.
use crate::body::{Build, Part, skeleton};
use crate::skin::{self, Surface};
use serde_json::{Value, json};

const FLOAT: u32 = 5126;
const BYTE: u32 = 5121;
const SHORT: u32 = 5123;
const INT: u32 = 5125;
const ARRAY: u32 = 34962;
const ELEMENTS: u32 = 34963;

#[derive(Default)]
struct Binary {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}
impl Binary {
    /// Stores one array and returns the number of its accessor.
    fn add(
        &mut self,
        bytes: impl IntoIterator<Item = u8>,
        component: u32,
        kind: &str,
        count: usize,
        target: Option<u32>,
    ) -> usize {
        let at = self.data.len();
        self.data.extend(bytes);
        let mut view = json!({ "buffer": 0, "byteOffset": at, "byteLength": self.data.len() - at });
        if let Some(target) = target {
            view["target"] = json!(target);
        }
        self.data.resize(self.data.len().next_multiple_of(4), 0);
        self.views.push(view);
        self.accessors.push(json!({
            "bufferView": self.views.len() - 1,
            "componentType": component,
            "count": count,
            "type": kind,
        }));
        self.accessors.len() - 1
    }
}

fn floats(v: impl IntoIterator<Item = f32>) -> impl Iterator<Item = u8> {
    v.into_iter().flat_map(f32::to_le_bytes)
}

fn node(part: &Part) -> Value {
    let extras = match &part.half_of {
        Some(of) => json!({ "half": of }),
        None => {
            let mut e = json!({ "joint": 1 });
            if let Some(copy) = &part.copy {
                e["copy"] = json!(copy);
            }
            if let Some(tip) = part.tip {
                e["tip"] = json!(tip);
            }
            e
        }
    };
    json!({ "name": part.name, "translation": part.at, "extras": extras })
}

/// The column-major matrix that takes the skin into a bone's own space.
fn bind(part: &Part) -> [f32; 16] {
    let p = part.place;
    let [x, y, z] = p.at;
    [
        p.c,
        -p.s,
        0.0,
        0.0,
        p.s,
        p.c,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        -(p.c * x + p.s * y),
        p.s * x - p.c * y,
        -z,
        1.0,
    ]
    .map(|v| v as f32)
}

/// The figure as a GLB file. The same build always gives the same bytes.
///
/// Every node is a bone with only a translation. In `extras`, `joint` marks one
/// that can be posed, `tip` is where its end is in its own space, and `copy`
/// names the joint whose angles it repeats. A node with `half` turns half as far
/// as the joint it names.
pub fn glb(build: Build) -> Vec<u8> {
    let parts = skeleton(build);
    let mut surface = skin::surface(&parts);
    let mut weights = skin::weights(&parts, &surface);
    skin::unshare(&mut surface, &mut weights);
    write(&parts, &surface, &weights)
}

fn write(parts: &[Part], surface: &Surface, weights: &skin::Weights) -> Vec<u8> {
    let count = surface.pos.len();
    let mut bin = Binary::default();
    let joints = bin.add(
        weights.joints.iter().flatten().copied(),
        BYTE,
        "VEC4",
        count,
        Some(ARRAY),
    );
    let amounts = bin.add(
        weights.amounts.iter().flatten().copied(),
        BYTE,
        "VEC4",
        count,
        Some(ARRAY),
    );
    bin.accessors[amounts]["normalized"] = json!(true);

    let points: Vec<[f32; 3]> = surface.pos.iter().map(|p| p.map(|v| v as f32)).collect();
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in &points {
        for n in 0..3 {
            lo[n] = lo[n].min(p[n]);
            hi[n] = hi[n].max(p[n]);
        }
    }
    let position = bin.add(
        floats(points.into_iter().flatten()),
        FLOAT,
        "VEC3",
        count,
        Some(ARRAY),
    );
    bin.accessors[position]["min"] = json!(lo.map(f64::from));
    bin.accessors[position]["max"] = json!(hi.map(f64::from));
    let normal = bin.add(
        floats(surface.nor.iter().flatten().map(|&v| v as f32)),
        FLOAT,
        "VEC3",
        count,
        Some(ARRAY),
    );
    let indices = if count > usize::from(u16::MAX) {
        bin.add(
            surface.idx.iter().flat_map(|i| i.to_le_bytes()),
            INT,
            "SCALAR",
            surface.idx.len(),
            Some(ELEMENTS),
        )
    } else {
        bin.add(
            surface.idx.iter().flat_map(|&i| (i as u16).to_le_bytes()),
            SHORT,
            "SCALAR",
            surface.idx.len(),
            Some(ELEMENTS),
        )
    };
    let inverse = bin.add(
        floats(parts.iter().flat_map(bind)),
        FLOAT,
        "MAT4",
        parts.len(),
        None,
    );

    let mut nodes: Vec<Value> = parts.iter().map(node).collect();
    for n in 0..parts.len() {
        let children: Vec<usize> = (0..parts.len())
            .filter(|&c| parts[c].parent == Some(n))
            .collect();
        if !children.is_empty() {
            nodes[n]["children"] = json!(children);
        }
    }
    nodes.push(json!({ "name": "body", "mesh": 0, "skin": 0 }));

    let document = json!({
        "asset": { "version": "2.0", "generator": "Refdesk" },
        "scene": 0,
        "scenes": [{ "nodes": [0, nodes.len() - 1] }],
        "nodes": nodes,
        "meshes": [{ "name": "body", "primitives": [{
            "attributes": {
                "POSITION": position,
                "NORMAL": normal,
                "JOINTS_0": joints,
                "WEIGHTS_0": amounts,
            },
            "indices": indices,
            "material": 0,
        }] }],
        "skins": [{
            "joints": (0..parts.len()).collect::<Vec<_>>(),
            "skeleton": 0,
            "inverseBindMatrices": inverse,
        }],
        "accessors": bin.accessors,
        "bufferViews": bin.views,
        "buffers": [{ "byteLength": bin.data.len() }],
        "materials": [{ "name": "Body", "pbrMetallicRoughness": {
            "baseColorFactor": [0.6, 0.49, 0.365, 1.0],
            "metallicFactor": 0,
            "roughnessFactor": 0.7,
        } }],
    });
    let mut text = document.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');

    let total = 28 + text.len() + bin.data.len();
    let mut out = Vec::with_capacity(total);
    let word = |out: &mut Vec<u8>, v: usize| out.extend((v as u32).to_le_bytes());
    out.extend(b"glTF");
    word(&mut out, 2);
    word(&mut out, total);
    word(&mut out, text.len());
    out.extend(b"JSON");
    out.extend(&text);
    word(&mut out, bin.data.len());
    out.extend(b"BIN\0");
    out.extend(&bin.data);
    out
}
