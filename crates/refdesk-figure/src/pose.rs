//! Ready poses, joint names, and ways to make one pose out of others.
use crate::turn::{slerp, to_angles, to_quat};
use refdesk_core::{Pose, Pt3};
use std::collections::BTreeSet;

/// Every joint a figure can be posed by, in the order they are listed to people.
pub const JOINTS: [&str; 21] = [
    "hips", "waist", "chest", "neck", "head", "armL", "forearmL", "handL", "fingersL", "legL",
    "shinL", "footL", "toesL", "armR", "forearmR", "handR", "fingersR", "legR", "shinR", "footR",
    "toesR",
];

fn part_name(n: &str) -> Option<&'static str> {
    Some(match n {
        "hips" => "Hips",
        "waist" => "Waist",
        "chest" => "Chest",
        "neck" => "Neck",
        "head" => "Head",
        "arm" => "Upper arm",
        "forearm" => "Lower arm",
        "hand" => "Hand",
        "fingers" => "Fingers",
        "leg" => "Upper leg",
        "shin" => "Lower leg",
        "foot" => "Foot",
        "toes" => "Toes",
        _ => return None,
    })
}

/// A name a person understands: "forearmL" becomes "Left lower arm". Bones of
/// other rigs lose their prefix and underscores.
pub fn joint_name(n: &str) -> String {
    if let Some(name) = part_name(n) {
        return name.into();
    }
    for (end, side) in [('L', "Left"), ('R', "Right")] {
        if let Some(name) = n.strip_suffix(end).and_then(part_name) {
            return format!("{side} {}", name.to_lowercase());
        }
    }
    let mut rest = n;
    if n.get(..9)
        .is_some_and(|p| p.eq_ignore_ascii_case("mixamorig"))
    {
        rest = n[9..].trim_start_matches(|c: char| c.is_ascii_digit());
        rest = rest.strip_prefix(':').unwrap_or(rest);
    }
    let mut out = String::with_capacity(rest.len());
    let mut gap = false;
    for c in rest.chars() {
        let now = c == '_' || c == '.';
        if !now {
            out.push(c);
        } else if !gap {
            out.push(' ');
        }
        gap = now;
    }
    out
}

/// A pose that can be picked by name.
#[derive(Clone, Copy, Debug)]
pub struct ReadyPose {
    pub name: &'static str,
    pub label: &'static str,
    /// Height above the ground, as a fraction of the body.
    pub lift: f64,
    pub joints: &'static [(&'static str, Pt3)],
}
impl ReadyPose {
    pub fn pose(&self) -> Pose {
        Pose {
            joints: self
                .joints
                .iter()
                .map(|&(n, a)| (n.to_string(), a))
                .collect(),
            lift: (self.lift != 0.0).then_some(self.lift),
            ..Pose::default()
        }
    }
}

/// A saved pose from a name in [`POSES`].
pub fn pose_named(name: &str) -> Option<Pose> {
    POSES.iter().find(|p| p.name == name).map(ReadyPose::pose)
}

/// The same pose seen in a mirror.
pub fn mirror(p: &Pose) -> Pose {
    let joints = p
        .joints
        .iter()
        .map(|(name, &[x, y, z])| {
            let mut other = name.clone();
            if let Some(side) = other.pop() {
                other.push(match side {
                    'L' => 'R',
                    'R' => 'L',
                    c => c,
                });
            }
            let flip = |v: f64| if v == 0.0 { 0.0 } else { -v };
            (other, [x, flip(y), flip(z)])
        })
        .collect();
    Pose {
        joints,
        lift: p.lift,
        ..Pose::default()
    }
}

/// The pose `t` of the way from `a` to `b`.
pub fn mix(a: &Pose, b: &Pose, t: f64) -> Pose {
    let names: BTreeSet<&String> = a.joints.keys().chain(b.joints.keys()).collect();
    let turn = |p: &Pose, n: &str| to_quat(p.joints.get(n).copied().unwrap_or_default());
    let joints = names
        .into_iter()
        .map(|n| (n.clone(), to_angles(slerp(turn(a, n), turn(b, n), t))))
        .collect();
    let lift = a.lift.unwrap_or(0.0) * (1.0 - t) + b.lift.unwrap_or(0.0) * t;
    Pose {
        joints,
        lift: (lift != 0.0).then_some(lift),
        ..Pose::default()
    }
}

/// The ready poses in the order they are offered.
pub const POSES: [ReadyPose; 16] = [
    ReadyPose {
        name: "stand",
        label: "Standing",
        lift: 0.,
        joints: &[
            ("armL", [2., 0., 9.]),
            ("armR", [2., 0., -9.]),
            ("forearmL", [-12., 0., 0.]),
            ("forearmR", [-12., 0., 0.]),
            ("legL", [0., 6., 3.]),
            ("legR", [0., -6., -3.]),
            ("fingersL", [0., 0., -18.]),
            ("fingersR", [0., 0., 18.]),
        ],
    },
    ReadyPose {
        name: "relaxed",
        label: "Relaxed",
        lift: 0.,
        joints: &[
            ("hips", [0., 8., 5.]),
            ("waist", [0., 0., -7.]),
            ("chest", [3., -6., -4.]),
            ("head", [4., 12., 5.]),
            ("armL", [6., 0., 10.]),
            ("armR", [22., 0., -38.]),
            ("forearmL", [-18., 0., 0.]),
            ("forearmR", [-60., 60., 0.]),
            ("legL", [-2., 14., 1.]),
            ("legR", [-16., -16., -9.]),
            ("shinR", [26., 0., 0.]),
            ("shinL", [2., 0., 0.]),
            ("fingersL", [0., 0., -22.]),
        ],
    },
    ReadyPose {
        name: "walk",
        label: "Walking",
        lift: 0.,
        joints: &[
            ("hips", [2., -7., 0.]),
            ("chest", [2., 13., 0.]),
            ("armL", [32., 0., 7.]),
            ("armR", [-28., 0., -7.]),
            ("forearmL", [-20., 0., 0.]),
            ("forearmR", [-32., 0., 0.]),
            ("legL", [-26., 0., 1.]),
            ("shinL", [6., 0., 0.]),
            ("footL", [-6., 0., 0.]),
            ("legR", [22., 0., -1.]),
            ("shinR", [20., 0., 0.]),
            ("footR", [18., 0., 0.]),
            ("toesR", [-28., 0., 0.]),
            ("fingersL", [0., 0., -22.]),
            ("fingersR", [0., 0., 22.]),
        ],
    },
    ReadyPose {
        name: "run",
        label: "Running",
        lift: 0.,
        joints: &[
            ("hips", [12., -12., 0.]),
            ("waist", [5., 6., 0.]),
            ("chest", [4., 20., 0.]),
            ("head", [-16., -8., 0.]),
            ("armL", [50., 0., 14.]),
            ("armR", [-46., 0., -10.]),
            ("forearmL", [-92., 0., 0.]),
            ("forearmR", [-96., 0., 0.]),
            ("legL", [-82., 0., 0.]),
            ("shinL", [72., 0., 0.]),
            ("footL", [-8., 0., 0.]),
            ("legR", [28., 0., 0.]),
            ("shinR", [62., 0., 0.]),
            ("footR", [32., 0., 0.]),
            ("fingersL", [0., 0., -65.]),
            ("fingersR", [0., 0., 65.]),
        ],
    },
    ReadyPose {
        name: "jump",
        label: "Jumping",
        lift: 0.32,
        joints: &[
            ("waist", [-6., 0., 0.]),
            ("chest", [-12., 0., 0.]),
            ("head", [-14., 0., 0.]),
            ("armL", [0., 0., 148.]),
            ("armR", [0., 0., -148.]),
            ("forearmL", [-12., 0., 8.]),
            ("forearmR", [-12., 0., -8.]),
            ("legL", [-34., 8., 22.]),
            ("shinL", [58., 0., 0.]),
            ("footL", [36., 0., 0.]),
            ("legR", [20., -8., -16.]),
            ("shinR", [66., 0., 0.]),
            ("footR", [38., 0., 0.]),
        ],
    },
    ReadyPose {
        name: "sit",
        label: "Sitting",
        lift: 0.,
        joints: &[
            ("waist", [4., 0., 0.]),
            ("chest", [3., 0., 0.]),
            ("armL", [-34., 0., 8.]),
            ("armR", [-34., 0., -8.]),
            ("forearmL", [-48., 0., 0.]),
            ("forearmR", [-48., 0., 0.]),
            ("legL", [-88., 0., 9.]),
            ("shinL", [88., 0., 0.]),
            ("legR", [-88., 0., -9.]),
            ("shinR", [88., 0., 0.]),
            ("fingersL", [0., 0., -15.]),
            ("fingersR", [0., 0., 15.]),
        ],
    },
    ReadyPose {
        name: "floor",
        label: "On the floor",
        lift: 0.,
        joints: &[
            ("hips", [-10., 0., 0.]),
            ("waist", [18., 0., 0.]),
            ("chest", [14., 0., 0.]),
            ("head", [-8., 0., 0.]),
            ("armL", [-54., 0., 14.]),
            ("armR", [-54., 0., -14.]),
            ("forearmL", [-40., -34., 0.]),
            ("forearmR", [-40., 34., 0.]),
            ("legL", [-116., 0., 8.]),
            ("shinL", [112., 0., 0.]),
            ("footL", [14., 0., 0.]),
            ("legR", [-116., 0., -8.]),
            ("shinR", [112., 0., 0.]),
            ("footR", [14., 0., 0.]),
        ],
    },
    ReadyPose {
        name: "kneel",
        label: "Kneeling",
        lift: 0.,
        joints: &[
            ("waist", [2., 0., 0.]),
            ("head", [8., 0., 0.]),
            ("armL", [-24., 0., 8.]),
            ("armR", [-6., 0., -10.]),
            ("forearmL", [-66., 0., 0.]),
            ("forearmR", [-20., 0., 0.]),
            ("legL", [-90., 0., 5.]),
            ("shinL", [90., 0., 0.]),
            ("legR", [2., 0., -5.]),
            ("shinR", [90., 0., 0.]),
            ("footR", [24., 0., 0.]),
            ("toesR", [-32., 0., 0.]),
        ],
    },
    ReadyPose {
        name: "crouch",
        label: "Crouching",
        lift: 0.,
        joints: &[
            ("hips", [22., 0., 0.]),
            ("waist", [14., 0., 0.]),
            ("chest", [10., 0., 0.]),
            ("head", [-34., 0., 0.]),
            ("armL", [-62., 0., 16.]),
            ("armR", [-62., 0., -16.]),
            ("forearmL", [-36., 0., 0.]),
            ("forearmR", [-36., 0., 0.]),
            ("legL", [-128., 0., 16.]),
            ("shinL", [126., 0., 0.]),
            ("footL", [-22., 0., 0.]),
            ("legR", [-128., 0., -16.]),
            ("shinR", [126., 0., 0.]),
            ("footR", [-22., 0., 0.]),
        ],
    },
    ReadyPose {
        name: "punch",
        label: "Punching",
        lift: 0.,
        joints: &[
            ("hips", [4., 28., 0.]),
            ("waist", [2., 14., 0.]),
            ("chest", [4., 26., 0.]),
            ("head", [2., -52., 0.]),
            ("armR", [-90., -66., 0.]),
            ("forearmR", [-4., 0., 0.]),
            ("armL", [-34., 0., 24.]),
            ("forearmL", [-124., 0., 0.]),
            ("legL", [-32., -24., 8.]),
            ("shinL", [42., 0., 0.]),
            ("footL", [-10., 0., 0.]),
            ("legR", [20., -30., -14.]),
            ("shinR", [14., 0., 0.]),
            ("footR", [10., 0., 0.]),
            ("fingersL", [0., 0., -88.]),
            ("fingersR", [0., 0., 88.]),
        ],
    },
    ReadyPose {
        name: "reach",
        label: "Reaching up",
        lift: 0.,
        joints: &[
            ("waist", [-4., 0., -4.]),
            ("chest", [-6., 0., -8.]),
            ("head", [-28., 0., 4.]),
            ("armR", [-166., 0., -10.]),
            ("forearmR", [-8., 0., 0.]),
            ("armL", [8., 0., 14.]),
            ("forearmL", [-14., 0., 0.]),
            ("legL", [0., 6., 3.]),
            ("legR", [-4., -6., -3.]),
            ("footL", [24., 0., 0.]),
            ("footR", [28., 0., 0.]),
            ("toesL", [-24., 0., 0.]),
            ("toesR", [-28., 0., 0.]),
        ],
    },
    ReadyPose {
        name: "wave",
        label: "Waving",
        lift: 0.,
        joints: &[
            ("chest", [0., 0., 3.]),
            ("head", [0., 0., -6.]),
            ("armR", [0., 0., -72.]),
            ("forearmR", [0., 0., -92.]),
            ("handR", [0., 0., -10.]),
            ("armL", [2., 0., 9.]),
            ("forearmL", [-14., 0., 0.]),
            ("legL", [0., 6., 3.]),
            ("legR", [0., -6., -3.]),
            ("fingersL", [0., 0., -18.]),
        ],
    },
    ReadyPose {
        name: "think",
        label: "Thinking",
        lift: 0.,
        joints: &[
            ("waist", [4., 0., 0.]),
            ("chest", [6., 0., 0.]),
            ("head", [16., -8., 4.]),
            ("armR", [-44., 20., -4.]),
            ("forearmR", [-132., 0., 0.]),
            ("handR", [-12., 0., 0.]),
            ("fingersR", [0., 0., 55.]),
            ("armL", [-26., -14., 10.]),
            ("forearmL", [-78., -56., 0.]),
            ("legL", [0., 6., 3.]),
            ("legR", [-4., -10., -5.]),
        ],
    },
    ReadyPose {
        name: "lie",
        label: "Lying down",
        lift: 0.,
        joints: &[
            ("hips", [-90., 0., 0.]),
            ("armL", [0., 0., 24.]),
            ("armR", [0., 0., -160.]),
            ("forearmL", [-10., 0., 0.]),
            ("forearmR", [0., 0., -40.]),
            ("head", [0., 24., 0.]),
            ("legL", [0., 8., 5.]),
            ("legR", [-44., -8., -5.]),
            ("shinR", [78., 0., 0.]),
            ("footR", [34., 0., 0.]),
        ],
    },
    ReadyPose {
        name: "fly",
        label: "Flying",
        lift: 0.5,
        joints: &[
            ("hips", [76., 0., 0.]),
            ("waist", [-8., 0., 0.]),
            ("chest", [-14., 0., 0.]),
            ("head", [-44., 0., 0.]),
            ("armR", [-176., 0., -4.]),
            ("armL", [14., 0., 9.]),
            ("forearmL", [-12., 0., 0.]),
            ("legL", [6., 0., 2.]),
            ("legR", [-22., 0., -2.]),
            ("shinR", [38., 0., 0.]),
            ("footL", [44., 0., 0.]),
            ("footR", [40., 0., 0.]),
            ("fingersR", [0., 0., 80.]),
            ("fingersL", [0., 0., -40.]),
        ],
    },
    ReadyPose {
        name: "tpose",
        label: "Arms out",
        lift: 0.,
        joints: &[("armL", [0., 0., 90.]), ("armR", [0., 0., -90.])],
    },
];
