//! Layout for several items at once. Pure geometry.
use crate::{Item, Pt, Rect, Shape, bounds, inside};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Tidy,
    /// Tidy, in natural order of the names (2 before 10).
    ByName,
    Shuffle,
    Row,
    Column,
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
    /// The same area, keeping each shape.
    SameSize,
}

/// Annotations drawn on a picture travel with it instead of being arranged on
/// their own, so arranging never separates a note from its image.
struct Unit<'a> {
    members: Vec<usize>,
    from: Rect,
    media: bool,
    name: &'a str,
    to: Pt,
    scale: f64,
}

fn units<'a>(items: &[&'a Item]) -> Vec<Unit<'a>> {
    let unit = |n: usize| {
        let item: &'a Item = items[n];
        let from = item.outline();
        let name = match &item.shape {
            Shape::Image(p) | Shape::Video(p) => &p.name,
            Shape::Model(m) => &m.name,
            Shape::Note { text, .. } => text,
            _ => "",
        };
        Unit {
            members: vec![n],
            from,
            media: item.is_media(),
            name,
            to: [from[0], from[1]],
            scale: 1.,
        }
    };
    let mut units: Vec<Unit> = (0..items.len())
        .filter(|&n| items[n].is_media())
        .map(unit)
        .collect();
    let media = units.len();
    for n in (0..items.len()).filter(|&n| !items[n].is_media()) {
        let center = items[n].center();
        match units[..media]
            .iter()
            .rposition(|u| inside(u.from, center, 0.))
        {
            Some(host) => units[host].members.push(n),
            None => units.push(unit(n)),
        }
    }
    units
}

/// Move new items to around `at`, several of them tidied.
pub fn place(items: &mut [Item], at: Pt) {
    if items.len() > 1 {
        let mut y = 0.;
        for item in items.iter_mut() {
            item.transform(0., y, 1.);
            y += item.bounds[3] + 40.;
        }
        let refs: Vec<&Item> = items.iter().collect();
        let plan = plan(&refs, How::Tidy, 0);
        for (item, ([x, y], k)) in items.iter_mut().zip(plan) {
            item.transform(x, y, k);
        }
    }
    let Some([x, y, w, h]) = bounds(items.iter().map(Item::outline)) else {
        return;
    };
    for item in items {
        item.move_by(at[0] - (x + w / 2.), at[1] - (y + h / 2.));
    }
}

/// Where a character sorts: spaces, then punctuation, digits and letters, the
/// order Unicode collation gives ASCII.
fn rank(c: char) -> (u8, u32) {
    const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    if c.is_whitespace() {
        (0, u32::from(c))
    } else if let Some(n) = PUNCTUATION.find(c) {
        (1, n as u32)
    } else {
        (if c.is_alphabetic() { 3 } else { 2 }, u32::from(c))
    }
}

/// The order a person expects for names: case is ignored and runs of digits
/// compare as numbers.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    fn digits<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) -> Vec<char> {
        let mut out = Vec::new();
        while let Some(c) = chars.next_if(char::is_ascii_digit) {
            if c != '0' || !out.is_empty() {
                out.push(c);
            }
        }
        out
    }
    let mut a = a.chars().flat_map(char::to_lowercase).peekable();
    let mut b = b.chars().flat_map(char::to_lowercase).peekable();
    loop {
        let step = match (a.peek(), b.peek()) {
            (None, None) => return Ordering::Equal,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x, y) = (digits(&mut a), digits(&mut b));
                x.len().cmp(&y.len()).then_with(|| x.cmp(&y))
            }
            _ => a.next().map(rank).cmp(&b.next().map(rank)),
        };
        if step != Ordering::Equal {
            return step;
        }
    }
}

/// Fisher-Yates with SplitMix64, so that a seed always gives the same order.
fn shuffle<T>(list: &mut [T], mut seed: u64) {
    for n in (1..list.len()).rev() {
        seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        let unit = (z >> 11) as f64 / (1_u64 << 53) as f64;
        list.swap(n, (unit * (n + 1) as f64) as usize);
    }
}

/// New top-left corner of `bounds` and relative scale for every item, in the
/// same order. Apply with `Item::transform`. `seed` only matters for `Shuffle`.
pub fn plan(items: &[&Item], how: How, seed: u64) -> Vec<(Pt, f64)> {
    use How::*;
    let mut units = units(items);
    let area = bounds(units.iter().map(|u| u.from)).unwrap_or_default();
    let axis = usize::from(matches!(
        how,
        Top | CenterY | Bottom | SpreadY | SameHeight | Column
    ));
    match how {
        Tidy => justified(&mut units, [area[0], area[1]]),
        ByName => {
            units.sort_by(|a, b| natural_cmp(a.name, b.name));
            justified(&mut units, [area[0], area[1]]);
        }
        Shuffle => {
            shuffle(&mut units, seed);
            justified(&mut units, [area[0], area[1]]);
        }
        Row | Column => {
            let mean =
                units.iter().map(|u| u.from[3 - axis]).sum::<f64>() / units.len().max(1) as f64;
            let gap = mean * 0.05;
            let mut at = area[axis];
            units.sort_by(|a, b| a.from[axis].total_cmp(&b.from[axis]));
            for u in &mut units {
                u.scale = if u.media { mean / u.from[3 - axis] } else { 1. };
                u.to[axis] = at;
                u.to[1 - axis] = area[1 - axis];
                at += u.from[axis + 2] * u.scale + gap;
            }
        }
        SpreadX | SpreadY => {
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
        SameWidth | SameHeight | SameSize => {
            let value = |u: &Unit| {
                if how == SameSize {
                    (u.from[2] * u.from[3]).sqrt()
                } else {
                    u.from[axis + 2]
                }
            };
            let count = units.iter().filter(|u| u.media).count().max(1) as f64;
            let mean = units.iter().filter(|u| u.media).map(value).sum::<f64>() / count;
            for u in units.iter_mut().filter(|u| u.media) {
                u.scale = mean / value(u);
            }
        }
        Left | CenterX | Right | Top | CenterY | Bottom => {
            let anchor = match how {
                Left | Top => 0.,
                CenterX | CenterY => 0.5,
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
            // The centre keeps its place inside the unit, which also holds for
            // rotated items.
            let [cx, cy] = items[n].center();
            let [.., w, h] = items[n].bounds;
            let k = u.scale;
            out[n] = (
                [
                    u.to[0] + (cx - u.from[0]) * k - w * k / 2.,
                    u.to[1] + (cy - u.from[1]) * k - h * k / 2.,
                ],
                k,
            );
        }
    }
    out
}

/// Justified rows: pictures in a row share a height and rows share a width.
/// Loose notes and sketches keep their size and go underneath.
fn justified(units: &mut [Unit], [left, top]: Pt) {
    let mut heights: Vec<f64> = units
        .iter()
        .filter(|u| u.media)
        .map(|u| u.from[3])
        .collect();
    heights.sort_by(f64::total_cmp);
    let base = heights.get(heights.len() / 2).copied().filter(|&h| h > 0.);
    let tallest = units.iter().map(|u| u.from[3]).fold(0., f64::max);
    let gap = base.unwrap_or(tallest) * 0.05;
    let mut y = top;
    let mut width: f64 = 0.;
    if let Some(base) = base {
        let media: Vec<usize> = (0..units.len()).filter(|&n| units[n].media).collect();
        let natural = |u: &Unit| u.from[2] / u.from[3] * base;
        let total: f64 = media.iter().map(|&n| natural(&units[n])).sum();
        // Aim for a board a little wider than it is tall.
        let rows = (total / (base * 1.5)).sqrt().round().max(1.);
        width = total / rows;
        let mut row: Vec<usize> = vec![];
        let mut filled = 0.;
        for (k, &n) in media.iter().enumerate() {
            row.push(n);
            filled += natural(&units[n]);
            let last = k + 1 == media.len();
            // Close the row when adding half of the next picture would overflow it.
            let next = media.get(k + 1).map_or(0., |&n| natural(&units[n]));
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
    let loose = units.iter().filter(|u| !u.media);
    let widest = loose.clone().map(|u| u.from[2]).fold(0., f64::max);
    if width == 0. {
        let area: f64 = loose.map(|u| (u.from[2] + gap) * (u.from[3] + gap)).sum();
        width = (area * 1.5).sqrt();
    }
    let width = width.max(widest);
    let (mut x, mut tall) = (0., 0_f64);
    for u in units.iter_mut().filter(|u| !u.media) {
        if x > 0. && x + u.from[2] > width {
            y += tall + gap;
            (x, tall) = (0., 0.);
        }
        u.to = [left + x, y];
        x += u.from[2] + gap;
        tall = tall.max(u.from[3]);
    }
}
