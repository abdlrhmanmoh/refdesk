// Writes web.json: what the web version answers, for the Rust port to be checked against.
// Run with: node make.cjs [path to web-app/web]
'use strict';
const fs = require('fs'), path = require('path'), vm = require('vm');
const web = process.argv[2] || '/tmp/rd-web/web-app/web';
globalThis.window = globalThis; globalThis.self = globalThis; globalThis.location = new URL('http://localhost/');
globalThis.RD = { clamp: (v, a, b) => Math.min(b, Math.max(a, v)), CAMERA: { yaw: 35, pitch: 18, zoom: 1, fov: 30, x: 0, y: 0 } };
for (const f of ['vendor/three.js', 'js/figure.js', 'js/model3d.js']) vm.runInThisContext(fs.readFileSync(path.join(web, f), 'utf8'));
const F = RD.FIGURE, T = THREE;

const hash = bytes => { let h = 0x811c9dc5; for (const b of bytes) h = Math.imul(h ^ b, 16777619) >>> 0; return h; };
function open(glb) {
  const v = new DataView(glb.buffer), n = v.getUint32(12, true), json = JSON.parse(new TextDecoder().decode(glb.subarray(20, 20 + n))), bin = glb.slice(28 + n);
  const read = a => { const x = json.accessors[a], view = json.bufferViews[x.bufferView], C = { 5126: Float32Array, 5121: Uint8Array, 5123: Uint16Array, 5125: Uint32Array }[x.componentType]; return new C(bin.buffer, view.byteOffset, view.byteLength / C.BYTES_PER_ELEMENT); };
  return { json, bin, read };
}

const builds = {};
for (const name of Object.keys(F.BUILDS)) {
  const { json, bin, read } = open(F.glb(name)), p = json.meshes[0].primitives[0], a = p.attributes;
  const pos = read(a.POSITION), nor = read(a.NORMAL), joints = read(a.JOINTS_0), weights = read(a.WEIGHTS_0), idx = read(p.indices), count = pos.length / 3;
  const sum = list => { const s = [0, 0, 0]; list.forEach((v, k) => { s[k % 3] += v; }); return s; };
  const amount = new Array(json.skins[0].joints.length).fill(0); weights.forEach((w, k) => { amount[joints[k]] += w; });
  const samples = []; for (let n = 0; n < count; n += Math.floor(count / 40)) samples.push([n, ...pos.subarray(n * 3, n * 3 + 3), ...nor.subarray(n * 3, n * 3 + 3), ...joints.subarray(n * 4, n * 4 + 4), ...weights.subarray(n * 4, n * 4 + 4)]);
  builds[name] = { label: F.BUILDS[name].label, json, vertices: count, triangles: idx.length / 3, hashes: [pos, nor, joints, weights, idx].map(x => hash(new Uint8Array(x.buffer, x.byteOffset, x.byteLength))), sum_positions: sum(pos), sum_normals: sum(nor), amount, samples, bind: Array.from(read(json.skins[0].inverseBindMatrices)) };
}

const poses = Object.entries(F.POSES).map(([name, [label]]) => ({ name, label, pose: F.poseOf(name), mirrored: F.mirror(F.poseOf(name)) }));
const triples = [[0, 0, 0], [90, 0, 0], [-90, 40, 0], [90, -30, 25], [180, 0, 0], [0, 180, 0], [10, 20, 30], [-170, 95, -120], [45, -135, 160], [89.99, 10, 10]];
for (const p of poses) for (const v of Object.values(p.pose.joints)) if (!triples.some(t => String(t) === String(v))) triples.push(v);
const quats = triples.map(t => ({ angles: t, quat: F.toQuat(t), back: F.toAngles(F.toQuat(t)) }));
const raw = [[.5, .5, .5, .5], [Math.SQRT1_2, 0, 0, Math.SQRT1_2], [-.5, .5, .5, .5], [.1, -.7, .1, .7], [0, 0, 0, -1], [.6, 0, .8, 0]].map(q => { const l = Math.hypot(...q); q = q.map(v => v / l); return { quat: q, angles: F.toAngles(q) }; });
const mixes = [['stand', 'run', .25], ['run', 'stand', .5], ['jump', null, .5], ['lie', 'fly', .7], ['punch', 'reach', 0], ['floor', 'fly', 1], ['wave', 'think', .999], ['lie', 'tpose', .5]].map(([a, b, t]) => ({ a, b, t, out: F.mix(F.poseOf(a), b ? F.poseOf(b) : null, t) }));
const names = F.JOINTS.concat(['arm', 'L', 'tail', 'armX', 'mixamorig:LeftForeArm', 'mixamorig12Spine_01', 'MIXAMORIGHead', 'upper__arm..R', 'Bone.001']).map(n => [n, F.jointName(n)]);

/* ---------- taking hold of joints, by the code the web version runs ---------- */
const { json } = open(F.glb('man'));
const nodes = json.nodes.filter(n => n.name !== 'body').map(n => { const o = new T.Object3D(); o.name = n.name; o.position.fromArray(n.translation); o.userData = n.extras; return o; });
json.nodes.forEach((n, k) => { for (const c of n.children || []) nodes[k].add(nodes[c]); });
const scale = 1.1, center = [0, .9, .02], floor = -.95, height = 1.9;
const holder = new T.Group(); holder.add(nodes[0]); holder.scale.setScalar(scale); holder.position.fromArray(center).multiplyScalar(-scale);
const model = Object.create(RD.Model.prototype), own = [], halves = [];
holder.traverse(o => { if (o.userData.joint) own.push(o); else if (o.userData.half) halves.push(o); });
Object.assign(model, { T, holder, halves, figure: true, floor, height, joints: new Map(), lowest: () => floor });
holder.updateMatrixWorld(true);
for (const o of own) { const up = o.parent.getWorldQuaternion(new T.Quaternion()); model.joints.set(o.name, { o, up, back: up.clone().invert(), copy: o.userData.copy, tip: o.userData.tip }); }
for (const j of model.joints.values()) { let p = j.o.parent; while (p && !model.joints.has(p.name)) p = p.parent; j.parent = p ? p.name : null; }

// posed() in model3d.js only puts back the joints that had a pose, so one that a pull turns for the first time
// would stay turned for every later call. Put the model back to rest each time.
const rested = r => { for (const o of own) o.quaternion.identity(); holder.updateMatrixWorld(true); return r; };
// Only the joints a move touched are written down.
const changed = (was, now) => Object.fromEntries(Object.entries(now).filter(([k, v]) => String(v) !== String(was[k])));
const holds = [];
for (const [pose, camera] of [['stand', { yaw: 24, pitch: 8 }], ['run', { yaw: -100, pitch: 20, zoom: 1.4, x: .2, y: -.1 }], ['sit', { yaw: 75, pitch: -15 }], ['punch', { yaw: 180, pitch: 40 }], ['lie', { yaw: 0, pitch: 0 }]]) {
  const item = { bounds: [0, 0, 300, 460], camera: { ...RD.CAMERA, ...camera }, pose: F.poseOf(pose) };
  const dots = model.dots(item).map(d => ({ name: d.name, at: d.at.toArray(), x: d.x, y: d.y }));
  const pulls = [];
  for (const name of ['handR', 'handL', 'footL', 'footR', 'head', 'chest', 'neck', 'forearmL', 'shinR', 'armL', 'fingersR', 'toesL', 'waist', 'hips']) {
    const d = dots.find(q => q.name === name);
    for (const by of [[.1, -.15], [-.2, .05], [.9, -.7]]) { const uv = [d.x + by[0], d.y + by[1]]; pulls.push({ name, uv, joints: changed(item.pose.joints, rested(model.pull(item, name, ...uv))) }); }
  }
  const twists = [];
  for (const name of ['hips', 'chest', 'head', 'armR', 'forearmL', 'handL', 'fingersL', 'shinR', 'footL', 'toesR']) for (const degrees of [30, -75]) twists.push({ name, degrees, joints: changed(item.pose.joints, rested(model.twist(item, name, degrees))) });
  const fit = model.fit.call(Object.assign(Object.create(model), { points: function* () { for (const d of dots) yield new T.Vector3(...d.at); } }), item);
  holds.push({ pose, camera: item.camera, dots, pulls, twists, fit });
}
// Dragging the hips: the few lines of figures.js that do it, which live inside its pointer handler.
const tumbles = [['stand', 24, [.1, .2]], ['run', -100, [-.3, -.05]], ['lie', 200, [.45, .4]]].map(([pose, yaw, by]) => {
  const a = F.toQuat(F.poseOf(pose).joints.hips || [0, 0, 0]), dx = by[0] * 200, dy = by[1] * 200, h = yaw * Math.PI / 180, s = Math.sin(dy * Math.PI / 360), turn = F.toQuat([0, dx, 0]), tip = [Math.cos(h) * s, 0, -Math.sin(h) * s, Math.cos(dy * Math.PI / 360)];
  return { pose, yaw, by, hips: F.toAngles(F.mul(F.mul(tip, turn), a)) };
});

const out = { joints: F.JOINTS, names, poses, quats, raw, mixes, builds, frame: { scale, center, floor, height }, holds, tumbles };
// Twelve significant figures are far finer than anything compared here.
fs.writeFileSync(path.join(__dirname, 'web.json'), JSON.stringify(out, (k, v) => typeof v === 'number' && !Number.isInteger(v) ? +v.toPrecision(12) : v) + '\n');
