//! Taking hold of a joint: pulling it towards a point of the picture, twisting
//! it, turning the whole body, and framing the result.
//!
//! This is only arithmetic on where the joints are now, so it works for a figure
//! and for any rigged model. Whoever draws the model says where they are.
use crate::turn::{
    Quat, RAD, add, back, cross, dot, length, mul, normalized, rotate, scale, sub, swing,
    to_angles, to_quat, unit,
};
use refdesk_core::{Camera, Pose, Pt3};

/// One joint of a posed model. Positions and turns are in the model's world.
/// List every joint, copies too, in the order of the file, parents before
/// children.
#[derive(Clone, Debug)]
pub struct Joint {
    pub name: String,
    /// The nearest joint above this one.
    pub parent: Option<usize>,
    /// Where it is now.
    pub at: Pt3,
    /// Where its `extras.tip` is now, for a joint that has one.
    pub tip: Option<Pt3>,
    /// World turn of the joint's node now.
    pub turn: Quat,
    /// World turn of that node's parent now.
    pub frame: Quat,
    /// World turn of that node's parent with no pose.
    pub rest: Quat,
}

fn angles(pose: &Pose, name: &str) -> Pt3 {
    pose.joints.get(name).copied().unwrap_or_default()
}

/// Which way the camera looks from, its right and its up.
fn axes(c: &Camera) -> [Pt3; 3] {
    let (yaw, pitch) = (c.yaw * RAD, c.pitch * RAD);
    let from = [
        libm::sin(yaw) * libm::cos(pitch),
        libm::sin(pitch),
        libm::cos(yaw) * libm::cos(pitch),
    ];
    let right = [libm::cos(yaw), 0.0, -libm::sin(yaw)];
    [from, right, cross(from, right)]
}

/// The camera of a picture that is `wide` times as wide as it is tall, looking
/// at a model scaled to a sphere of radius one around the origin. Points of the
/// picture run from 0 to 1 across and down.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub eye: Pt3,
    /// Unit vectors.
    pub forward: Pt3,
    pub right: Pt3,
    pub up: Pt3,
    /// Tangent of half the angle seen from top to bottom.
    pub half: f64,
    pub wide: f64,
}
impl View {
    pub fn new(camera: &Camera, wide: f64) -> Self {
        let [from, right, up] = axes(camera);
        let half = camera.fov * RAD / 2.0;
        let narrow = if wide < 1.0 {
            libm::atan(libm::tan(half) * wide)
        } else {
            half
        };
        let away = 1.04 / libm::sin(narrow) / camera.zoom;
        let look = add(scale(right, -camera.x), scale(up, -camera.y));
        View {
            eye: add(look, scale(from, away)),
            forward: scale(from, -1.0),
            right,
            up,
            half: libm::tan(half),
            wide,
        }
    }

    pub fn project(&self, p: Pt3) -> [f64; 2] {
        let v = sub(p, self.eye);
        let depth = dot(v, self.forward) * self.half;
        [
            (dot(v, self.right) / (depth * self.wide) + 1.0) / 2.0,
            (1.0 - dot(v, self.up) / depth) / 2.0,
        ]
    }

    /// The direction from the eye through a point of the picture.
    pub fn ray(&self, [u, v]: [f64; 2]) -> Pt3 {
        let x = (u * 2.0 - 1.0) * self.half * self.wide;
        let y = (1.0 - v * 2.0) * self.half;
        unit(add(
            self.forward,
            add(scale(self.right, x), scale(self.up, y)),
        ))
    }
}

/// The joints while they are being moved.
struct Body {
    joints: Vec<Joint>,
    pose: Pose,
}
impl Body {
    fn under(&self, mut n: usize, top: usize) -> bool {
        // Bounded, in case the parents given form a loop.
        for _ in 0..self.joints.len() {
            match self.joints[n].parent {
                Some(p) if p == top => return true,
                Some(p) if p < self.joints.len() => n = p,
                _ => break,
            }
        }
        false
    }

    /// Turns a joint, and all that hangs from it, by `q` about the joint, and
    /// writes down the angles that do the same.
    fn turn(&mut self, k: usize, q: Quat) {
        let Joint {
            at, frame, rest, ..
        } = self.joints[k];
        let old = to_quat(angles(&self.pose, &self.joints[k].name));
        let turned = mul(mul(mul(rest, back(frame)), q), mul(frame, back(rest)));
        let new = to_angles(normalized(mul(turned, old)));
        self.pose.joints.insert(self.joints[k].name.clone(), new);
        for n in 0..self.joints.len() {
            let below = n != k && self.under(n, k);
            if n != k && !below {
                continue;
            }
            let j = &mut self.joints[n];
            let around = |p: Pt3| add(at, rotate(q, sub(p, at)));
            j.tip = j.tip.map(around);
            j.turn = mul(q, j.turn);
            if below {
                j.at = around(j.at);
                j.frame = mul(q, j.frame);
            }
        }
    }
}

/// Hands and feet take the whole arm or leg with them.
fn ends_limb(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let sided = n.strip_suffix(['l', 'r']);
    ["hand", "foot"]
        .iter()
        .any(|&w| n.ends_with(w) || sided == Some(w))
        || n.contains("wrist")
        || n.contains("ankle")
}

/// Turns joints so that the joint `name` follows the pointer at `uv` in the
/// picture seen by `view`. `pose` is the pose the joints are in now. Returns the
/// new pose, or nothing when there is no such joint.
///
/// A joint without a parent turns the whole body: use [`turn_body`] for it.
pub fn pull(joints: &[Joint], name: &str, pose: &Pose, view: &View, uv: [f64; 2]) -> Option<Pose> {
    let n = joints.iter().position(|j| j.name == name)?;
    let mut body = Body {
        joints: joints.to_vec(),
        pose: pose.clone(),
    };
    let parent = joints[n].parent.filter(|&p| p < joints.len());
    let top = parent.and_then(|p| joints[p].parent.filter(|&t| t < joints.len()));
    match (parent, top) {
        (Some(mid), Some(top)) if ends_limb(name) => limb(&mut body, [top, mid, n], view, uv),
        _ => point(&mut body, n, view, uv),
    }
    Some(body.pose)
}

/// Bends a two-bone limb so that its end lands under the pointer.
fn limb(body: &mut Body, [top, mid, end]: [usize; 3], view: &View, uv: [f64; 2]) {
    let (s, e, h) = (
        body.joints[top].at,
        body.joints[mid].at,
        body.joints[end].at,
    );
    let (a, b) = (length(sub(s, e)), length(sub(e, h)));
    // Where the pointer's ray meets the plane that faces the camera through the end.
    let ray = view.ray(uv);
    let facing = dot(ray, view.forward);
    let far = dot(sub(h, view.eye), view.forward) / facing;
    if facing == 0.0 || far < 0.0 || a < 1e-5 || b < 1e-5 {
        return;
    }
    let goal = add(view.eye, scale(ray, far));
    let name = body.joints[end].name.to_ascii_lowercase();
    let foot = name.contains("foot") || name.contains("ankle");
    let kept = foot.then(|| body.joints[end].turn);
    let line = sub(goal, s);
    if dot(line, line) < 1e-9 {
        return;
    }
    // Never quite straight, so that the elbow or knee keeps its direction.
    let reach = length(line).max((a - b).abs() + 0.02).min((a + b) * 0.9995);
    let line = unit(line);
    let goal = add(s, scale(line, reach));
    // Which way the elbow or knee points now.
    let was = unit(sub(h, s));
    let mut bend = sub(e, s);
    bend = add(bend, scale(was, -dot(bend, was)));
    if length(bend) < a * 0.04 {
        let way = if foot { 1.0 } else { -1.0 };
        bend = rotate(body.joints[top].frame, [0.0, 0.0, way]);
    }
    bend = rotate(swing(was, line), bend);
    bend = unit(add(bend, scale(line, -dot(bend, line))));
    let along = (a * a - b * b + reach * reach) / (2.0 * reach);
    let side = (a * a - along * along).max(0.0).sqrt();
    let elbow = add(add(s, scale(line, along)), scale(bend, side));
    body.turn(top, swing(unit(sub(e, s)), unit(sub(elbow, s))));
    let e = body.joints[mid].at;
    let h = body.joints[end].at;
    body.turn(mid, swing(unit(sub(h, e)), unit(sub(goal, e))));
    if let Some(kept) = kept {
        // The foot stays as flat as it was.
        let q = mul(kept, back(body.joints[end].turn));
        body.turn(end, q);
    }
}

/// Turns the joint above (or the head itself, by its tip) to point at the pointer.
fn point(body: &mut Body, n: usize, view: &View, uv: [f64; 2]) {
    let j = &body.joints[n];
    let own = (j.name == "head").then_some(j.tip).flatten();
    let turn = match own {
        Some(_) => Some(n),
        None => j.parent.filter(|&p| p < body.joints.len()),
    };
    let Some(turn) = turn else { return };
    let pivot = body.joints[turn].at;
    let arm = sub(own.unwrap_or(j.at), pivot);
    let radius = length(arm);
    if radius < 1e-5 {
        return;
    }
    let ray = view.ray(uv);
    // The point of the ray closest to the pivot.
    let t = dot(sub(pivot, view.eye), ray).max(0.0);
    let off = sub(add(view.eye, scale(ray, t)), pivot);
    let d = length(off);
    let goal = if d >= radius {
        scale(off, radius / d)
    } else {
        // On the sphere the joint can reach, on the side it is on now.
        let side = if dot(arm, ray) > 0.0 { 1.0 } else { -1.0 };
        add(off, scale(ray, (radius * radius - d * d).sqrt() * side))
    };
    body.turn(turn, swing(unit(arm), unit(goal)));
}

/// Turns a joint around the direction its limb points. `pose` is the pose the
/// joints are in, so turning back and forth from the same start is exact.
pub fn twist(joints: &[Joint], name: &str, pose: &Pose, degrees: f64) -> Option<Pose> {
    let n = joints.iter().position(|j| j.name == name)?;
    let j = &joints[n];
    let towards = j
        .tip
        .or_else(|| joints.iter().find(|k| k.parent == Some(n)).map(|k| k.at))
        .map(|p| unit(sub(p, j.at)))
        .filter(|a| length(*a) > 0.5)
        .unwrap_or_else(|| rotate(j.turn, [0.0, 1.0, 0.0]));
    let was = to_quat(angles(pose, name));
    // The same direction in the figure's own space, before this pose.
    let axis = rotate(mul(back(was), mul(j.rest, back(j.frame))), towards);
    let half = degrees * RAD / 2.0;
    let [x, y, z] = scale(axis, libm::sin(half));
    let new = to_angles(mul(was, [x, y, z, libm::cos(half)]));
    let mut pose = pose.clone();
    pose.joints.insert(name.to_string(), new);
    Some(pose)
}

/// Dragging the root joint tumbles the body: `by` is how far the pointer moved,
/// as parts of the picture's width. Sideways turns it, up and down tips it
/// towards the viewer or away.
pub fn turn_body(pose: &Pose, name: &str, camera: &Camera, by: [f64; 2]) -> Pose {
    let [_, right, _] = axes(camera);
    let [across, down] = by.map(|v| v * 200.0);
    let half = down * RAD / 2.0;
    let [x, y, z] = scale(right, libm::sin(half));
    let tip = [x, y, z, libm::cos(half)];
    let turn = mul(tip, to_quat([0.0, across, 0.0]));
    let new = to_angles(mul(turn, to_quat(angles(pose, name))));
    let mut pose = pose.clone();
    pose.joints.insert(name.to_string(), new);
    pose
}

/// The camera moved and zoomed so that these points of a posed body fill a
/// picture that is `wide` times as wide as it is tall. A few thousand points of
/// the surface are plenty.
pub fn fit(points: impl IntoIterator<Item = Pt3>, camera: Camera, wide: f64) -> Camera {
    let [_, right, up] = axes(&camera);
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in points {
        for (n, v) in [dot(p, right), dot(p, up)].into_iter().enumerate() {
            lo[n] = lo[n].min(v);
            hi[n] = hi[n].max(v);
        }
    }
    if lo[0] > hi[0] {
        return camera;
    }
    let round = |v: f64, to: f64| (v * to).round() / to;
    let size = ((hi[0] - lo[0]) / wide.max(1.0))
        .max((hi[1] - lo[1]) * wide.min(1.0))
        .max(0.3);
    Camera {
        x: round((-(lo[0] + hi[0]) / 2.0).clamp(-2.0, 2.0), 1000.0),
        y: round((-(lo[1] + hi[1]) / 2.0).clamp(-2.0, 2.0), 1000.0),
        zoom: round((1.68 / size).clamp(0.3, 5.0), 100.0),
        ..camera
    }
}
