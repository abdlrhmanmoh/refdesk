//! Layout for several items at once. Pure geometry: no board, GTK or storage.
use crate::board::{Item, Pt, Rect, Shape, inside};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Left,
    CenterX,
    Right,
    Top,
    CenterY,
    Bottom,
    SpreadX,
    SpreadY,
    SameWidth,
    SameHeight,
    Tidy,
}

/// Annotations drawn on a selected image travel with it instead of being
/// aligned on their own, so arranging never separates a note from its picture.
struct Unit {
    members: Vec<usize>,
    from: Rect,
    image: bool,
    to: Pt,
    scale: f64,
}

fn units(items: &[&Item]) -> Vec<Unit> {
    let image = |i: &Item| matches!(i.shape, Shape::Image { .. });
    let unit = |n: usize| Unit {
        members: vec![n],
        from: items[n].bounds,
        image: image(items[n]),
        to: [items[n].bounds[0], items[n].bounds[1]],
        scale: 1.,
    };
    let mut units: Vec<Unit> = (0..items.len())
        .filter(|&n| image(items[n]))
        .map(unit)
        .collect();
    let images = units.len();
    for n in (0..items.len()).filter(|&n| !image(items[n])) {
        let [x, y, w, h] = items[n].bounds;
        let center = [x + w / 2., y + h / 2.];
        match units[..images]
            .iter()
            .rposition(|u| inside(u.from, center, 0.))
        {
            Some(host) => units[host].members.push(n),
            None => units.push(unit(n)),
        }
    }
    units
}

/// New top-left corner and relative scale for every item, in the same order.
pub fn plan(items: &[&Item], how: How) -> Vec<(Pt, f64)> {
    let mut units = units(items);
    let area = crate::board::bounds(units.iter().map(|u| u.from)).unwrap_or_default();
    let axis = usize::from(matches!(
        how,
        How::Top | How::CenterY | How::Bottom | How::SpreadY | How::SameHeight
    ));
    match how {
        How::Tidy => tidy(&mut units, [area[0], area[1]]),
        How::SpreadX | How::SpreadY => {
            let mut order: Vec<usize> = (0..units.len()).collect();
            let middle = |u: &Unit| u.from[axis] + u.from[axis + 2] / 2.;
            order.sort_by(|&a, &b| middle(&units[a]).total_cmp(&middle(&units[b])));
            let used: f64 = units.iter().map(|u| u.from[axis + 2]).sum();
            let gap = (area[axis + 2] - used) / (units.len().max(2) - 1) as f64;
            let mut at = area[axis];
            for n in order {
                units[n].to[axis] = at;
                at += units[n].from[axis + 2] + gap;
            }
        }
        How::SameWidth | How::SameHeight => {
            let count = units.iter().filter(|u| u.image).count().max(1) as f64;
            let sum: f64 = units
                .iter()
                .filter(|u| u.image)
                .map(|u| u.from[axis + 2])
                .sum();
            for u in units.iter_mut().filter(|u| u.image) {
                u.scale = sum / count / u.from[axis + 2];
            }
        }
        _ => {
            let anchor = match how {
                How::Left | How::Top => 0.,
                How::CenterX | How::CenterY => 0.5,
                _ => 1.,
            };
            for u in &mut units {
                u.to[axis] = area[axis] + (area[axis + 2] - u.from[axis + 2]) * anchor;
            }
        }
    }
    let mut out = vec![([0.; 2], 1.); items.len()];
    for u in &units {
        for &n in &u.members {
            let [x, y, ..] = items[n].bounds;
            out[n] = (
                [
                    u.to[0] + (x - u.from[0]) * u.scale,
                    u.to[1] + (y - u.from[1]) * u.scale,
                ],
                u.scale,
            );
        }
    }
    out
}

/// Justified rows: images in a row share a height and rows share a width.
/// Loose notes and sketches keep their size and go underneath.
fn tidy(units: &mut [Unit], [left, top]: Pt) {
    let mut heights: Vec<f64> = units
        .iter()
        .filter(|u| u.image)
        .map(|u| u.from[3])
        .collect();
    heights.sort_by(f64::total_cmp);
    let base = heights.get(heights.len() / 2).copied();
    let tallest = units.iter().map(|u| u.from[3]).fold(0., f64::max);
    let gap = base.unwrap_or(tallest) * 0.05;
    let mut y = top;
    let mut width: f64 = 0.;
    if let Some(base) = base {
        let images: Vec<usize> = (0..units.len()).filter(|&n| units[n].image).collect();
        let natural = |u: &Unit| u.from[2] / u.from[3] * base;
        let total: f64 = images.iter().map(|&n| natural(&units[n])).sum();
        // Aim for a board a little wider than it is tall.
        let rows = (total / (base * 1.5)).sqrt().round().max(1.);
        width = total / rows;
        let mut row: Vec<usize> = vec![];
        let mut filled = 0.;
        for (k, &n) in images.iter().enumerate() {
            row.push(n);
            filled += natural(&units[n]);
            let last = k + 1 == images.len();
            // Close the row when adding half of the next image would overflow it.
            let next = images.get(k + 1).map_or(0., |&n| natural(&units[n]));
            if !last && filled + next / 2. < width {
                continue;
            }
            let gaps = gap * (row.len() - 1) as f64;
            let mut fit = ((width - gaps) / filled).max(0.1);
            if last {
                fit = fit.min(1.15); // Do not blow up a short last row.
            }
            let mut x = left;
            for &n in &row {
                let u = &mut units[n];
                u.scale = base * fit / u.from[3];
                u.to = [x, y];
                x += u.from[2] * u.scale + gap;
            }
            y += base * fit + gap;
            row.clear();
            filled = 0.;
        }
    }
    let loose = units.iter().filter(|u| !u.image);
    let widest = loose.clone().map(|u| u.from[2]).fold(0., f64::max);
    if width == 0. {
        let area: f64 = loose.map(|u| (u.from[2] + gap) * (u.from[3] + gap)).sum();
        width = (area * 1.5).sqrt();
    }
    let width = width.max(widest);
    let (mut x, mut tall) = (0., 0_f64);
    for u in units.iter_mut().filter(|u| !u.image) {
        if x > 0. && x + u.from[2] > width {
            y += tall + gap;
            (x, tall) = (0., 0.);
        }
        u.to = [left + x, y];
        x += u.from[2] + gap;
        tall = tall.max(u.from[3]);
    }
}
