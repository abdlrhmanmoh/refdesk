//! Keeps the sound parts of loosely typed values from scripts and damaged files.
use super::{Ink, Pose, valid_color};
use crate::Extra;
use serde_json::Value;

/// Most surface points all lines on one model may hold together.
pub const INK_MAX: usize = 40_000;

fn number(v: &Value) -> Option<f64> {
    v.as_f64().filter(|v| v.is_finite())
}

/// Angles per joint and how far the body is lifted. Angles are wrapped to
/// (-180, 180] and rounded to a tenth. None when nothing is left.
pub fn clean_pose(value: &Value) -> Option<Pose> {
    let mut pose = Pose::default();
    let value = value.as_object()?;
    for (name, angles) in value
        .get("joints")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if pose.joints.len() >= 256 || name.len() > 80 || name == "__proto__" {
            continue;
        }
        let Some([a, b, c]) = angles.as_array().map(Vec::as_slice) else {
            continue;
        };
        let (Some(a), Some(b), Some(c)) = (number(a), number(b), number(c)) else {
            continue;
        };
        // The same operations in the same order as JavaScript, so that both
        // round a value such as 2.55 alike.
        let wrap = |v: f64| {
            let turned = ((v + 180.) % 360. + 360.) % 360. - 180.;
            (turned * 10. + 0.5).floor() / 10.
        };
        let q = [wrap(a), wrap(b), wrap(c)];
        if q.iter().any(|&v| v != 0.) {
            pose.joints.insert(name.clone(), q);
        }
    }
    pose.lift = value
        .get("lift")
        .and_then(number)
        .map(|v| v.clamp(-1., 3.))
        .filter(|&v| v != 0.);
    (!pose.joints.is_empty() || pose.lift.is_some()).then_some(pose)
}

/// Lines drawn on a model. `at` is mesh, triangle and two weights for every point.
pub fn clean_ink(value: &Value) -> Option<Vec<Ink>> {
    ink_with(value, |_| Extra::default())
}

/// `extra` picks what else is kept of a line.
pub(crate) fn ink_with(value: &Value, extra: impl Fn(&Value) -> Extra) -> Option<Vec<Ink>> {
    let mut left = INK_MAX;
    let mut out = Vec::new();
    for stroke in value.as_array()?.iter().take(4000) {
        let Some(color) = stroke["color"].as_str().filter(|c| valid_color(c)) else {
            continue;
        };
        let Some(size) = number(&stroke["size"]).filter(|&s| s > 0.) else {
            continue;
        };
        let Some(at) = stroke["at"]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() % 4 == 0)
        else {
            continue;
        };
        let at: Option<Vec<f64>> = at
            .iter()
            .enumerate()
            .map(|(n, v)| {
                number(v).filter(|&v| {
                    if n % 4 > 1 {
                        (-0.01..=1.01).contains(&v)
                    } else {
                        v.fract() == 0. && v >= 0.
                    }
                })
            })
            .collect();
        let Some(at) = at else { continue };
        let Some(rest) = left.checked_sub(at.len() / 4) else {
            break;
        };
        left = rest;
        out.push(Ink {
            color: color.into(),
            size: size.clamp(0.0005, 0.3),
            at,
            extra: extra(stroke),
        });
    }
    (!out.is_empty()).then_some(out)
}
