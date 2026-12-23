//! The posable body: builds, joints, poses and its skin, as a GLB file.
//!
//! This is the web version's `figure.js`, plus the parts of its posing that
//! are only arithmetic. `L` is the figure's own left, which is on the viewer's
//! right from the front. Angles are degrees around a joint: x bends forward and
//! back, y turns, z tilts sideways. All zero is standing straight with the arms
//! hanging down.

mod body;
mod glb;
mod grip;
mod par;
mod pose;
mod skin;
mod turn;

pub use body::Build;
pub use glb::glb;
pub use grip::{Joint, View, fit, pull, turn_body, twist};
pub use pose::{JOINTS, POSES, ReadyPose, joint_name, mirror, mix, pose_named};
pub use turn::{Quat, mul, slerp, to_angles, to_quat};
