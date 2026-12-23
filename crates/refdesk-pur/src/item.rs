//! Turning PureRef transforms into Refdesk items.

use crate::{Affine, Image, Note};
use refdesk_core::{Item, PAPER, Picture, Rect, Shape, rotate, valid_color};

/// Scale, clockwise degrees and mirroring of a transform. Skew is dropped.
struct Pose {
    sx: f64,
    sy: f64,
    rot: f64,
    flipped: bool,
}

fn pose(m: Affine) -> Pose {
    let sx = m[0].hypot(m[1]);
    let det = m[0] * m[3] - m[1] * m[2];
    Pose {
        sx,
        sy: if sx > 0. { det.abs() / sx } else { 0. },
        rot: m[1].atan2(m[0]).to_degrees(),
        flipped: det < 0.,
    }
}

/// Into 0..360, with whole turns giving exactly 0.
fn tidy_angle(degrees: f64) -> f64 {
    let d = ((degrees % 360.) + 360.) % 360.;
    if d.abs() < 1e-6 || (d - 360.).abs() < 1e-6 || !d.is_finite() {
        0.
    } else {
        d
    }
}

// A hostile board must still give items that pass `Item::valid`.
fn coordinate(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(-1e7, 1e7)
    } else {
        0.
    }
}
fn extent(v: f64) -> f64 {
    v.max(1e-3).min(1e6)
}

/// The item for a picture. `asset` is the key the file was stored under (a
/// valid image key) and `pixels` the size of the stored file, without any EXIF
/// rotation. The id is left at 0.
pub fn to_item(image: &Image, asset: &str, pixels: [u32; 2]) -> Item {
    let [w, h] = pixels.map(|v| f64::from(v.max(1)));
    let m = image.matrix;
    let pose = pose(m);
    let centre = if image.centred {
        [m[4], m[5]]
    } else {
        [
            m[0] * (w / 2.) + m[2] * (h / 2.) + m[4],
            m[1] * (w / 2.) + m[3] * (h / 2.) + m[5],
        ]
    };
    let (bw, bh) = (extent(w * pose.sx), extent(h * pose.sy));
    let picture = Picture {
        asset: asset.into(),
        name: image.name.clone(),
        pixels: Some(pixels),
        turns: if pose.flipped { 2 } else { 0 },
        mirror: pose.flipped,
        ..Default::default()
    };
    let bounds = [
        coordinate(centre[0] - bw / 2.),
        coordinate(centre[1] - bh / 2.),
        bw,
        bh,
    ];
    let mut item = Item::new(0, Shape::Image(picture), bounds, PAPER, 1.);
    if pose.rot.abs() >= 1e-4 {
        item.rot = tidy_angle(pose.rot);
    }
    if let Some([cx, cy, cw, ch]) = image.crop
        && cw > 0.
        && ch > 0.
    {
        // As fractions of the picture, from its top left corner.
        let mut f = [(cx + w / 2.) / w, (cy + h / 2.) / h, cw / w, ch / h];
        if pose.flipped {
            f[1] = 1. - f[1] - f[3];
        }
        if f[2] < 0.999 || f[3] < 0.999 {
            let [x, y, ..] = item.bounds;
            let keep = [x + f[0] * bw, y + f[1] * bh, f[2] * bw, f[3] * bh];
            if keep.iter().all(|v| v.is_finite()) {
                crop(&mut item, keep);
            }
        }
    }
    if image.opacity < 1. {
        item.opacity = image.opacity.max(0.);
    }
    item.locked = image.locked;
    item.group = image.group;
    item
}

/// Crop a picture, keeping what is left where it was on the board even when
/// the item is rotated. A crop that leaves nothing is ignored.
fn crop(item: &mut Item, keep: Rect) {
    let mut out = item.clone();
    if out.crop_to(Some(keep)).is_err() {
        return;
    }
    if let Some(crop) = out.picture_mut().and_then(|p| p.crop.as_mut()) {
        *crop = crop.map(|v| v.clamp(0., 1.));
    }
    if out.rot != 0. {
        let (from, to) = (item.center(), out.center());
        let want = rotate(to, from, out.rot);
        let [x, y, ..] = &mut out.bounds;
        *x = coordinate(*x + want[0] - to[0]);
        *y = coordinate(*y + want[1] - to[1]);
    }
    *item = out;
}

/// The item for a note. `measure` gives the width and height of the text at a
/// font size. The id is left at 0.
pub fn note_item(note: &Note, measure: impl FnOnce(&str, f64) -> [f64; 2]) -> Item {
    let m = note.matrix;
    let pose = pose(m);
    let scale = if pose.sx > 0. { pose.sx } else { 1. };
    let size = (18. * scale).clamp(1., 300.);
    let [w, h] = measure(&note.text, size);
    let shape = Shape::Note {
        text: note.text.clone(),
        min_height: None,
    };
    let bounds = [coordinate(m[4]), coordinate(m[5]), extent(w), extent(h)];
    let color = if valid_color(&note.color) {
        note.color.as_str()
    } else {
        PAPER
    };
    let mut item = Item::new(0, shape, bounds, color, size);
    if pose.rot.abs() > 0.01 {
        item.rot = tidy_angle(pose.rot);
    }
    item.group = note.group;
    item
}
