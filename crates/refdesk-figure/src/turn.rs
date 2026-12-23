//! Quaternions `[x, y, z, w]` and the little vector arithmetic around them.
use refdesk_core::Pt3;

pub type Quat = [f64; 4];

pub(crate) const RAD: f64 = std::f64::consts::PI / 180.0;

/// The turn `b` followed by the turn `a`.
pub fn mul(a: Quat, b: Quat) -> Quat {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// Angles are applied sideways first, then the bend, then the turn.
pub fn to_quat([x, y, z]: Pt3) -> Quat {
    let one = |v: f64, axis: usize| {
        let mut q = [0.0, 0.0, 0.0, libm::cos(v * RAD / 2.0)];
        q[axis] = libm::sin(v * RAD / 2.0);
        q
    };
    mul(mul(one(y, 1), one(x, 0)), one(z, 2))
}

/// The angles of a unit quaternion, to a tenth of a degree.
pub fn to_angles([x, y, z, w]: Quat) -> Pt3 {
    let m23 = 2.0 * (y * z - w * x);
    let bend = libm::asin((-m23).clamp(-1.0, 1.0));
    // Rounds halves upwards like the web version, and never gives -0.
    let r = |v: f64| (v / RAD * 10.0 + 0.5).floor() / 10.0 + 0.0;
    // Straight up or down, turning and tilting are the same move.
    if m23.abs() > 0.99999 {
        let turn = libm::atan2(-2.0 * (x * z - w * y), 1.0 - 2.0 * (y * y + z * z));
        return [r(bend), r(turn), 0.0];
    }
    let turn = libm::atan2(2.0 * (x * z + w * y), 1.0 - 2.0 * (x * x + y * y));
    let tilt = libm::atan2(2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z));
    [r(bend), r(turn), r(tilt)]
}

/// The turn `t` of the way from `a` to `b`, the short way round.
pub fn slerp(a: Quat, mut b: Quat, t: f64) -> Quat {
    let mut d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    if d < 0.0 {
        b = b.map(|v| -v);
        d = -d;
    }
    let (mut u, mut v) = (1.0 - t, t);
    if d < 0.9995 {
        let o = libm::acos(d);
        let s = libm::sin(o);
        u = libm::sin(u * o) / s;
        v = libm::sin(v * o) / s;
    }
    normalized([0, 1, 2, 3].map(|n| a[n] * u + b[n] * v))
}

pub(crate) fn normalized(q: Quat) -> Quat {
    let l = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    q.map(|v| v / l)
}

/// The opposite turn of a unit quaternion.
pub(crate) fn back([x, y, z, w]: Quat) -> Quat {
    [-x, -y, -z, w]
}

pub(crate) fn rotate(q: Quat, v: Pt3) -> Pt3 {
    let [x, y, z, _] = mul(mul(q, [v[0], v[1], v[2], 0.0]), back(q));
    [x, y, z]
}

/// The shortest turn that takes the direction `a` to the direction `b`, both of length one.
pub(crate) fn swing(a: Pt3, b: Pt3) -> Quat {
    let r = dot(a, b) + 1.0;
    normalized(if r < 1e-8 {
        // Opposite directions: half a turn around anything square to them.
        if a[0].abs() > a[2].abs() {
            [-a[1], a[0], 0.0, 0.0]
        } else {
            [0.0, -a[2], a[1], 0.0]
        }
    } else {
        let [x, y, z] = cross(a, b);
        [x, y, z, r]
    })
}

pub(crate) fn add(a: Pt3, b: Pt3) -> Pt3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn sub(a: Pt3, b: Pt3) -> Pt3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn scale(a: Pt3, k: f64) -> Pt3 {
    a.map(|v| v * k)
}
pub(crate) fn dot(a: Pt3, b: Pt3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn cross(a: Pt3, b: Pt3) -> Pt3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(crate) fn length(a: Pt3) -> f64 {
    dot(a, a).sqrt()
}
/// Length one, or all zero when there is no direction.
pub(crate) fn unit(a: Pt3) -> Pt3 {
    let l = length(a);
    if l > 0.0 { scale(a, 1.0 / l) } else { a }
}
