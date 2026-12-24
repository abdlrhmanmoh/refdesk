//! Against the web version: `fixtures/web.json` holds what `figure.js` and the
//! posing code of `model3d.js` answer, written by `fixtures/make.cjs`.
use refdesk_core::{Camera, Pose, Pt3};
use refdesk_figure::*;
use serde_json::{Value, json};
use std::sync::OnceLock;

fn web() -> &'static Value {
    static WEB: OnceLock<Value> = OnceLock::new();
    WEB.get_or_init(|| serde_json::from_str(include_str!("fixtures/web.json")).unwrap())
}
fn list(v: &Value) -> &[Value] {
    v.as_array().unwrap()
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap()
}
fn num(v: &Value) -> f64 {
    v.as_f64().unwrap()
}
fn nums<const N: usize>(v: &Value) -> [f64; N] {
    assert_eq!(list(v).len(), N);
    std::array::from_fn(|n| num(&v[n]))
}

#[track_caller]
fn close(a: &[f64], b: &[f64], by: f64, what: &str) {
    assert!(
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= by),
        "{what}: {a:?} is not {b:?}"
    );
}

/// Same shape and names; numbers within `by`.
#[track_caller]
fn same(a: &Value, b: &Value, by: f64, path: &str) {
    match (a, b) {
        (Value::Number(_), Value::Number(_)) => close(&[num(a)], &[num(b)], by, path),
        (Value::Array(x), Value::Array(y)) => {
            assert_eq!(x.len(), y.len(), "{path}");
            for (n, (x, y)) in x.iter().zip(y).enumerate() {
                same(x, y, by, &format!("{path}[{n}]"));
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            assert!(x.keys().eq(y.keys()), "{path}: {a} is not {b}");
            for (k, v) in x {
                same(v, &y[k], by, &format!("{path}.{k}"));
            }
        }
        _ => assert_eq!(a, b, "{path}"),
    }
}
#[track_caller]
fn same_pose(a: &Pose, b: &Value, what: &str) {
    let a = serde_json::to_value(a).unwrap();
    let mut b = b.clone();
    // The web writes a lift of nothing as 0 where the board leaves it out.
    if b["lift"] == json!(0) {
        b.as_object_mut().unwrap().remove("lift");
    }
    same(&a, &b, 1e-9, what);
}

#[test]
fn joints_and_their_names() {
    let web = web();
    assert_eq!(json!(JOINTS), web["joints"]);
    for pair in list(&web["names"]) {
        assert_eq!(joint_name(text(&pair[0])), text(&pair[1]), "{pair}");
    }
    assert_eq!(joint_name("forearmL"), "Left lower arm");
}

#[test]
fn ready_poses_and_their_mirror_images() {
    let expected = list(&web()["poses"]);
    assert_eq!(POSES.len(), expected.len());
    for (mine, theirs) in POSES.iter().zip(expected) {
        assert_eq!(mine.name, text(&theirs["name"]));
        assert_eq!(mine.label, text(&theirs["label"]));
        let p = pose_named(mine.name).unwrap();
        same_pose(&p, &theirs["pose"], mine.name);
        same_pose(&mirror(&p), &theirs["mirrored"], mine.name);
        assert_eq!(mirror(&mirror(&p)), p);
        assert!(p.joints.keys().all(|j| JOINTS.contains(&j.as_str())));
    }
    assert_eq!(pose_named("handstand"), None);
}

#[test]
fn quaternions_and_mixed_poses() {
    let web = web();
    for q in list(&web["quats"]) {
        let angles = nums::<3>(&q["angles"]);
        close(&to_quat(angles), &nums::<4>(&q["quat"]), 1e-11, "to_quat");
        close(
            &to_angles(to_quat(angles)),
            &nums::<3>(&q["back"]),
            1e-9,
            &q.to_string(),
        );
    }
    for q in list(&web["raw"]) {
        let got = to_angles(nums(&q["quat"]));
        close(&got, &nums::<3>(&q["angles"]), 1e-9, &q.to_string());
    }
    for m in list(&web["mixes"]) {
        let a = pose_named(text(&m["a"])).unwrap();
        let b = m["b"].as_str().and_then(pose_named).unwrap_or_default();
        same_pose(&mix(&a, &b, num(&m["t"])), &m["out"], &m.to_string());
    }
}

/// The JSON and binary halves of a GLB file.
fn open(glb: &[u8]) -> (Value, &[u8]) {
    let word = |at: usize| u32::from_le_bytes(glb[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(&glb[..4], b"glTF");
    assert_eq!((word(4), word(8)), (2, glb.len()));
    let n = word(12);
    assert_eq!(n % 4, 0);
    assert_eq!(&glb[16..20], b"JSON");
    assert_eq!(word(20 + n), glb.len() - 28 - n);
    assert_eq!(&glb[24 + n..28 + n], b"BIN\0");
    (
        serde_json::from_slice(&glb[20..20 + n]).unwrap(),
        &glb[28 + n..],
    )
}

/// The numbers of one accessor.
fn read(json: &Value, bin: &[u8], accessor: &Value) -> Vec<f64> {
    let a = &json["accessors"][accessor.as_u64().unwrap() as usize];
    let view = &json["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
    let at = view["byteOffset"].as_u64().unwrap() as usize;
    let bytes = &bin[at..at + view["byteLength"].as_u64().unwrap() as usize];
    match a["componentType"].as_u64().unwrap() {
        5126 => bytes
            .chunks_exact(4)
            .map(|b| f64::from(f32::from_le_bytes(b.try_into().unwrap())))
            .collect(),
        5121 => bytes.iter().map(|&b| f64::from(b)).collect(),
        5123 => bytes
            .chunks_exact(2)
            .map(|b| f64::from(u16::from_le_bytes([b[0], b[1]])))
            .collect(),
        5125 => bytes
            .chunks_exact(4)
            .map(|b| f64::from(u32::from_le_bytes(b.try_into().unwrap())))
            .collect(),
        other => panic!("component type {other}"),
    }
}

fn fnv(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5, |h, &b| {
        (h ^ u32::from(b)).wrapping_mul(16_777_619)
    })
}

#[test]
fn every_build_is_the_web_body() {
    assert_eq!(web()["builds"].as_object().unwrap().len(), Build::ALL.len());
    for build in Build::ALL {
        let name = build.name();
        let theirs = &web()["builds"][name];
        assert_eq!(Build::named(name), Some(build));
        assert_eq!(build.label(), text(&theirs["label"]));
        let file = glb(build);
        let (doc, bin) = open(&file);
        // Nodes, extras, materials, the skin and how every array is read.
        same(&sizeless(&doc), &sizeless(&theirs["json"]), 1e-9, name);

        let primitive = &doc["meshes"][0]["primitives"][0];
        let attribute = |a: &str| read(&doc, bin, &primitive["attributes"][a]);
        let (mut pos, mut nor) = (attribute("POSITION"), attribute("NORMAL"));
        let (mut joints, mut weights) = (attribute("JOINTS_0"), attribute("WEIGHTS_0"));
        let mut indices = read(&doc, bin, &primitive["indices"]);

        // The web body has an edge or two shared by four triangles. Here their
        // ends are doubled, at the end of the list; join them up again.
        let vertices = num(&theirs["vertices"]) as usize;
        let added = pos.len() / 3 - vertices;
        assert!((1..=4).contains(&added), "{name}: {added} vertices added");
        assert_eq!(indices.len() / 3, num(&theirs["triangles"]) as usize);
        for copy in vertices..vertices + added {
            let of = (0..vertices)
                .find(|&v| {
                    nor[v * 3..v * 3 + 3] == nor[copy * 3..copy * 3 + 3]
                        && joints[v * 4..v * 4 + 4] == joints[copy * 4..copy * 4 + 4]
                        && weights[v * 4..v * 4 + 4] == weights[copy * 4..copy * 4 + 4]
                })
                .unwrap();
            for i in indices.iter_mut().filter(|i| **i == copy as f64) {
                *i = of as f64;
            }
        }
        pos.truncate(vertices * 3);
        nor.truncate(vertices * 3);
        joints.truncate(vertices * 4);
        weights.truncate(vertices * 4);

        for s in list(&theirs["samples"]) {
            let s: [f64; 15] = nums(s);
            let n = s[0] as usize;
            close(&pos[n * 3..n * 3 + 3], &s[1..4], 1e-6, "position");
            close(&nor[n * 3..n * 3 + 3], &s[4..7], 1e-5, "normal");
            close(&joints[n * 4..n * 4 + 4], &s[7..11], 0.0, "joints");
            close(&weights[n * 4..n * 4 + 4], &s[11..15], 0.0, "weights");
        }
        for (mine, key) in [(&pos, "sum_positions"), (&nor, "sum_normals")] {
            let mut sum = [0.0; 3];
            for (n, v) in mine.iter().enumerate() {
                sum[n % 3] += v;
            }
            close(&sum, &nums::<3>(&theirs[key]), 1e-3, key);
        }
        let mut amount = vec![0.0; list(&doc["skins"][0]["joints"]).len()];
        for (j, w) in joints.iter().zip(&weights) {
            amount[*j as usize] += w;
        }
        let expected: Vec<f64> = list(&theirs["amount"]).iter().map(num).collect();
        close(&amount, &expected, 0.0, "weight per joint");
        let bind = read(&doc, bin, &doc["skins"][0]["inverseBindMatrices"]);
        let expected: Vec<f64> = list(&theirs["bind"]).iter().map(num).collect();
        close(&bind, &expected, 1e-6, "bind matrices");

        // Every vertex, weight and triangle, not only the sampled ones. This is
        // also what holds the output to the same bytes on every machine.
        let floats =
            |v: &[f64]| -> Vec<u8> { v.iter().flat_map(|&v| (v as f32).to_le_bytes()).collect() };
        let bytes = |v: &[f64]| -> Vec<u8> { v.iter().map(|&v| v as u8).collect() };
        let shorts: Vec<u8> = indices
            .iter()
            .flat_map(|&v| (v as u16).to_le_bytes())
            .collect();
        let hashes = [
            floats(&pos),
            floats(&nor),
            bytes(&joints),
            bytes(&weights),
            shorts,
        ]
        .map(|b| fnv(&b));
        assert_eq!(json!(hashes), theirs["hashes"], "{name}");
    }
}

/// Without the counts, offsets and bounds, which the added vertices change.
fn sizeless(v: &Value) -> Value {
    match v {
        Value::Array(a) => a.iter().map(sizeless).collect(),
        Value::Object(o) => o
            .iter()
            .filter(|(k, _)| {
                !["count", "byteOffset", "byteLength", "min", "max"].contains(&k.as_str())
            })
            .map(|(k, v)| (k.clone(), sizeless(v)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        _ => v.clone(),
    }
}

/// The man's joints as a renderer would pose them from the GLB: the turns sit
/// on the joint nodes, and the whole is scaled, centred and set on the floor.
fn posed(pose: &Pose) -> Vec<Joint> {
    let file = glb(Build::Man);
    let (doc, _) = open(&file);
    let frame = &web()["frame"];
    let (scale, centre) = (num(&frame["scale"]), nums::<3>(&frame["center"]));
    let lift = pose.lift.unwrap_or(0.0) * num(&frame["height"]);
    let nodes = list(&doc["nodes"]);
    let up = |n: usize| {
        nodes.iter().position(|p| {
            p["children"]
                .as_array()
                .is_some_and(|c| c.contains(&n.into()))
        })
    };

    // The world turn and place of every node; parents come first in the file.
    let mut world: Vec<(Quat, Pt3)> = Vec::new();
    let mut joints: Vec<Joint> = Vec::new();
    let mut number = vec![None; nodes.len()];
    for (n, node) in nodes.iter().enumerate().filter(|n| n.1["name"] != "body") {
        let (turn, at) = match up(n) {
            Some(p) => world[p],
            None => (
                [0.0, 0.0, 0.0, 1.0],
                [
                    -scale * centre[0],
                    -scale * centre[1] + lift,
                    -scale * centre[2],
                ],
            ),
        };
        let place = |from: Pt3, by: Quat, v: Pt3| {
            let back = [-by[0], -by[1], -by[2], by[3]];
            let r = mul(mul(by, [v[0], v[1], v[2], 0.0]), back);
            [0, 1, 2].map(|k| from[k] + r[k] * scale)
        };
        let mine = place(at, turn, nums(&node["translation"]));
        let extras = &node["extras"];
        let name = text(&node["name"]);
        let key = extras["copy"].as_str().unwrap_or(name);
        let own = pose.joints.get(key).map(|&a| to_quat(a));
        let new = mul(turn, own.unwrap_or([0.0, 0.0, 0.0, 1.0]));
        world.push((new, mine));
        if extras["joint"] != 1 {
            continue;
        }
        number[n] = Some(joints.len());
        joints.push(Joint {
            name: name.into(),
            parent: up(n).and_then(|p| number[p]),
            at: mine,
            tip: extras["tip"]
                .as_array()
                .map(|_| place(mine, new, nums(&extras["tip"]))),
            turn: new,
            frame: turn,
            rest: [0.0, 0.0, 0.0, 1.0],
        });
    }
    joints
}

fn merged(pose: &Pose, changes: &Value) -> Value {
    let mut all = serde_json::to_value(pose).unwrap();
    for (name, angles) in changes.as_object().unwrap() {
        all["joints"][name] = angles.clone();
    }
    all
}

/// Angles are kept to a tenth of a degree, so allow the last digit to round either way.
#[track_caller]
fn same_turns(got: &Pose, expected: &Value, what: &str) {
    let got = serde_json::to_value(got).unwrap();
    same(&got, expected, 0.100_001, what);
}

#[test]
fn taking_hold_of_joints_moves_them_as_on_the_web() {
    for hold in list(&web()["holds"]) {
        let ready = text(&hold["pose"]);
        let start = pose_named(ready).unwrap();
        let joints = posed(&start);
        let camera: Camera = serde_json::from_value(hold["camera"].clone()).unwrap();
        let view = View::new(&camera, 300.0 / 460.0);

        for dot in list(&hold["dots"]) {
            let name = text(&dot["name"]);
            let joint = joints.iter().find(|j| j.name == name).unwrap();
            let at = if name == "head" {
                joint.tip.unwrap()
            } else {
                joint.at
            };
            close(&at, &nums::<3>(&dot["at"]), 1e-9, name);
            let expected = [num(&dot["x"]), num(&dot["y"])];
            close(&view.project(at), &expected, 1e-9, name);
        }
        for p in list(&hold["pulls"]) {
            let (name, uv) = (text(&p["name"]), nums::<2>(&p["uv"]));
            let got = pull(&joints, name, &start, &view, uv).unwrap();
            let what = format!("pull {ready} {name} {uv:?}");
            same_turns(&got, &merged(&start, &p["joints"]), &what);
        }
        for t in list(&hold["twists"]) {
            let (name, degrees) = (text(&t["name"]), num(&t["degrees"]));
            let got = twist(&joints, name, &start, degrees).unwrap();
            let what = format!("twist {ready} {name} {degrees}");
            same_turns(&got, &merged(&start, &t["joints"]), &what);
        }

        let dots = list(&hold["dots"]).iter().map(|d| nums::<3>(&d["at"]));
        let got = fit(dots, camera, 300.0 / 460.0);
        same(
            &serde_json::to_value(got).unwrap(),
            &hold["fit"],
            1e-9,
            "fit",
        );
    }
    for t in list(&web()["tumbles"]) {
        let start = pose_named(text(&t["pose"])).unwrap();
        let camera = Camera {
            yaw: num(&t["yaw"]),
            ..Camera::default()
        };
        let got = turn_body(&start, "hips", &camera, nums(&t["by"]));
        close(
            &got.joints["hips"],
            &nums::<3>(&t["hips"]),
            1e-9,
            "turn_body",
        );
    }
}

#[test]
fn joints_that_make_no_sense_are_not_a_crash() {
    let pose = pose_named("run").unwrap();
    let view = View::new(&Camera::default(), 1.0);
    assert_eq!(pull(&[], "handL", &pose, &view, [0.5, 0.5]), None);
    assert_eq!(twist(&[], "handL", &pose, 10.0), None);
    let mut joints = posed(&pose);
    let last = joints.len() - 1;
    // A loop of parents, a parent that is not there, and places that are not numbers.
    joints[0].parent = Some(last);
    joints[1].parent = Some(1000);
    joints[3].at = [f64::NAN; 3];
    for j in joints.clone() {
        for uv in [[0.3, 0.7], [f64::NAN, f64::INFINITY]] {
            pull(&joints, &j.name, &pose, &view, uv);
            twist(&joints, &j.name, &pose, f64::NAN);
        }
    }
    let camera = Camera::default();
    assert_eq!(fit([], camera.clone(), 1.0), camera);
}
