//! One closed surface around all the shapes (surface nets), looked for only
//! where it can be, and which joints move each of its points.
//!
//! The order of the sums matches the web version, so that both make the same
//! surface. Only exactly rounded arithmetic runs here, apart from `libm`.
use crate::body::{Part, Place, Shape};
use crate::par;
use refdesk_core::Pt3;

/// Cells along the side of a block.
const K: usize = 8;
/// Corners along the side of a block.
const R: usize = K + 1;
const CORNERS: usize = R * R * R;
/// Joints a figure has, helpers included.
pub(crate) const JOINTS: usize = 27;
/// Width of a cell.
const CELL: f64 = 0.0088;
const NONE: u32 = u32::MAX;
/// How often the weights are averaged with their neighbours.
const ROUNDS: usize = 9;

/// Several points at once, as `[x, y, z]` rows, so that the compiler can use
/// vector instructions. Each lane is the same arithmetic as one point alone.
type Lanes<const N: usize> = [[f64; N]; 3];

/// A shape where it lies while the skin is made.
#[derive(Clone, Copy)]
struct Solid {
    shape: Shape,
    place: Place,
    blend: f64,
}
impl Solid {
    fn distance<const N: usize>(&self, p: &Lanes<N>) -> [f64; N] {
        let at = self.place;
        let mut local = [[0.0; N]; 3];
        for n in 0..N {
            [local[0][n], local[1][n], local[2][n]] = at.local([p[0][n], p[1][n], p[2][n]]);
        }
        distance(&self.shape, &local)
    }
}

/// Distance from points to a shape, both in the bone's space.
#[inline(always)]
fn distance<const N: usize>(shape: &Shape, [x, y, z]: &Lanes<N>) -> [f64; N] {
    let mut out = [0.0; N];
    match *shape {
        Shape::Ball { c, r, .. } => {
            let inside = -r[0].min(r[1]).min(r[2]);
            for n in 0..N {
                let p = (x[n] - c[0]) / r[0];
                let q = (y[n] - c[1]) / r[1];
                let s = (z[n] - c[2]) / r[2];
                let k0 = (p * p + q * q + s * s).sqrt();
                let (i, j, k) = (p / r[0], q / r[1], s / r[2]);
                let k1 = (i * i + j * j + k * k).sqrt();
                let d = k0 * (k0 - 1.0) / k1;
                out[n] = if k1 < 1e-9 { inside } else { d };
            }
        }
        Shape::Limb { a, b, ra, rb, .. } => {
            let (bx, by, bz) = (b[0] - a[0], b[1] - a[1], b[2] - a[2]);
            let length = bx * bx + by * by + bz * bz;
            let length = if length == 0.0 { 1.0 } else { length };
            for n in 0..N {
                let (u, v, w) = (x[n] - a[0], y[n] - a[1], z[n] - a[2]);
                let t = ((u * bx + v * by + w * bz) / length).clamp(0.0, 1.0);
                let (i, j, k) = (u - bx * t, v - by * t, w - bz * t);
                out[n] = (i * i + j * j + k * k).sqrt() - (ra + (rb - ra) * t);
            }
        }
    }
    out
}

/// All the shapes of one neighbourhood melted together, cut off under the feet.
fn field<const N: usize>(near: &[Solid], feet: f64, p: &Lanes<N>) -> [f64; N] {
    let mut d = [1e3; N];
    for o in near {
        let q = o.distance(p);
        for n in 0..N {
            let h = (o.blend - (d[n] - q[n]).abs()).max(0.0) / o.blend;
            d[n] = d[n].min(q[n]) - h * h * o.blend * 0.25;
        }
    }
    for n in 0..N {
        d[n] = d[n].max(feet - p[1][n]);
    }
    d
}

fn one(p: Pt3) -> Lanes<1> {
    p.map(|v| [v])
}

pub(crate) struct Surface {
    pub pos: Vec<Pt3>,
    pub nor: Vec<Pt3>,
    pub idx: Vec<u32>,
}

struct Block {
    /// Which block of the grid this is.
    at: [usize; 3],
    near: Vec<Solid>,
}

/// The blocks that can hold some of the surface, and where each is in the list.
struct Grid {
    size: [usize; 3],
    of: Vec<u32>,
    blocks: Vec<Block>,
}
impl Grid {
    fn block(&self, [a, b, c]: [usize; 3]) -> Option<usize> {
        let [x, y, z] = self.size;
        if a >= x || b >= y || c >= z {
            return None;
        }
        let n = self.of[(c * y + b) * x + a];
        (n != NONE).then_some(n as usize)
    }

    /// Neighbours must agree on a shared corner, so it belongs to the first of
    /// them: its number and the corner's number there.
    fn owner(&self, me: usize, corner: [usize; 3]) -> (usize, usize) {
        let at = self.blocks[me].at;
        // The lowest and highest block step on each axis that touch this corner.
        let span = |n: usize| -> (usize, usize) {
            match corner[n] {
                0 if at[n] > 0 => (at[n] - 1, at[n]),
                K => (at[n], at[n] + 1),
                _ => (at[n], at[n]),
            }
        };
        let (x, y, z) = (span(0), span(1), span(2));
        for c in z.0..=z.1 {
            for b in y.0..=y.1 {
                for a in x.0..=x.1 {
                    if let Some(n) = self.block([a, b, c]) {
                        let other = [a, b, c];
                        let local = [0, 1, 2].map(|e| corner[e] + at[e] * K - other[e] * K);
                        return (n, (local[2] * R + local[1]) * R + local[0]);
                    }
                }
            }
        }
        unreachable!("a block touches its own corners")
    }
}

fn corners() -> impl Iterator<Item = [usize; 3]> {
    (0..CORNERS).map(|n| [n % R, n / R % R, n / R / R])
}

/// Vertices made inside one block.
struct Made {
    values: Box<[f32; CORNERS]>,
    /// For each cell, the number of its vertex within this block.
    cells: [u32; K * K * K],
    pos: Vec<Pt3>,
    nor: Vec<Pt3>,
}

/// The six points around `p` that give the slope there, then `p` itself in any
/// lanes left over.
fn around<const N: usize>(p: Pt3) -> Lanes<N> {
    let step = CELL * 0.25;
    let mut lanes = p.map(|v| [v; N]);
    for e in 0..3 {
        lanes[e][2 * e] += step;
        lanes[e][2 * e + 1] -= step;
    }
    lanes
}

fn facing(d: &[f64]) -> Pt3 {
    let slope = [d[0] - d[1], d[2] - d[3], d[4] - d[5]];
    let length = crate::turn::length(slope);
    let length = if length == 0.0 { 1.0 } else { length };
    slope.map(|v| v / length)
}

fn vertex(near: &[Solid], feet: f64, mut p: Pt3) -> (Pt3, Pt3) {
    // Two steps onto the surface, then the direction it faces there.
    for _ in 0..2 {
        let d = field(near, feet, &around::<8>(p));
        let normal = facing(&d);
        let off = d[6].clamp(-CELL, CELL);
        p = [0, 1, 2].map(|e| p[e] - normal[e] * off);
    }
    (p, facing(&field(near, feet, &around::<6>(p))))
}

fn cells(values: Box<[f32; CORNERS]>, block: &Block, lo: Pt3, feet: f64) -> Made {
    let mut made = Made {
        cells: [NONE; K * K * K],
        pos: Vec::new(),
        nor: Vec::new(),
        values,
    };
    let at = |c: [usize; 3]| f64::from(made.values[(c[2] * R + c[1]) * R + c[0]]);
    let origin = block.at.map(|v| v * K);
    for n in 0..K * K * K {
        let cell = [n % K, n / K % K, n / K / K];
        let values: [f64; 8] = std::array::from_fn(|q| {
            at([
                cell[0] + (q & 1),
                cell[1] + (q >> 1 & 1),
                cell[2] + (q >> 2),
            ])
        });
        let inside = values.iter().filter(|v| **v < 0.0).count();
        if inside == 0 || inside == 8 {
            continue;
        }
        // The average of where the surface crosses the edges of the cell.
        let mut p = [0.0; 3];
        let mut m = 0;
        for q in 0..8 {
            for e in 0..3 {
                if q >> e & 1 == 1 {
                    continue;
                }
                let (x, y) = (values[q], values[q | 1 << e]);
                if (x < 0.0) == (y < 0.0) {
                    continue;
                }
                let t = x / (x - y);
                for (r, sum) in p.iter_mut().enumerate() {
                    *sum += (q >> r & 1) as f64 + if r == e { t } else { 0.0 };
                }
                m += 1;
            }
        }
        let p =
            [0, 1, 2].map(|e| lo[e] + ((origin[e] + cell[e]) as f64 + p[e] / f64::from(m)) * CELL);
        let (p, normal) = vertex(&block.near, feet, p);
        made.cells[n] = made.pos.len() as u32;
        made.pos.push(p);
        made.nor.push(normal);
    }
    made
}

pub(crate) fn surface(parts: &[Part]) -> Surface {
    // The order shapes are melted in shows where three of them meet.
    let mut order: Vec<&Part> = parts.iter().collect();
    order.sort_by_key(|p| match p.name.as_str() {
        "head" => 0,
        "neck" => 1,
        _ => 2,
    });
    let all: Vec<Solid> = order
        .iter()
        .flat_map(|part| {
            part.shapes.iter().map(|&shape| {
                let (Shape::Ball { k, .. } | Shape::Limb { k, .. }) = shape;
                Solid {
                    shape,
                    place: part.place,
                    blend: k,
                }
            })
        })
        .collect();
    let feet = parts
        .iter()
        .filter_map(|p| p.floor.map(|f| p.place.at[1] + f))
        .fold(1e3, f64::min);

    let (mut lo, mut hi) = ([1e3f64; 3], [-1e3f64; 3]);
    for o in &all {
        let ends = match o.shape {
            Shape::Ball { c, r, .. } => [(c, r[0].max(r[1]).max(r[2])); 2],
            Shape::Limb { a, b, ra, rb, .. } => [(a, ra), (b, rb)],
        };
        for (p, r) in ends {
            let q = o.place.world(p);
            for n in 0..3 {
                lo[n] = lo[n].min(q[n] - r - 0.03);
                hi[n] = hi[n].max(q[n] + r + 0.03);
            }
        }
    }

    let side = K as f64 * CELL;
    let reach = side * 0.87;
    let size = [0, 1, 2].map(|n| ((hi[n] - lo[n]) / side).ceil() as usize);
    let found = par::map(size[0] * size[1] * size[2], 16, |n| {
        let at = [n % size[0], n / size[0] % size[1], n / size[0] / size[1]];
        let middle = [0, 1, 2].map(|e| lo[e] + (at[e] as f64 + 0.5) * side);
        let near: Vec<Solid> = all
            .iter()
            .filter(|o| o.distance(&one(middle))[0] < reach * 1.1 + o.blend + 0.015)
            .copied()
            .collect();
        (!near.is_empty() && field(&near, feet, &one(middle))[0].abs() < reach * 1.5 + 0.02)
            .then_some(Block { at, near })
    });
    let mut grid = Grid {
        size,
        of: vec![NONE; found.len()],
        blocks: Vec::new(),
    };
    for (n, block) in found.into_iter().enumerate() {
        if let Some(block) = block {
            grid.of[n] = grid.blocks.len() as u32;
            grid.blocks.push(block);
        }
    }

    // Values at the corners each block owns, then the borrowed ones and the vertices.
    let count = grid.blocks.len();
    let owned = par::map(count, 1, |b| {
        let block = &grid.blocks[b];
        let mut values = Box::new([0f32; CORNERS]);
        let mine: Vec<(usize, [usize; 3])> = corners()
            .enumerate()
            .filter(|&(_, c)| grid.owner(b, c).0 == b)
            .collect();
        for some in mine.chunks(8) {
            let mut p: Lanes<8> = [[0.0; 8]; 3];
            for (lane, (_, c)) in some.iter().enumerate() {
                for e in 0..3 {
                    p[e][lane] = lo[e] + (block.at[e] * K + c[e]) as f64 * CELL;
                }
            }
            let d = field(&block.near, feet, &p);
            for (lane, &(n, _)) in some.iter().enumerate() {
                values[n] = d[lane] as f32;
            }
        }
        values
    });
    let made = par::map(count, 1, |b| {
        let mut values = owned[b].clone();
        for (n, c) in corners().enumerate() {
            let (other, there) = grid.owner(b, c);
            values[n] = owned[other][there];
        }
        cells(values, &grid.blocks[b], lo, feet)
    });

    let mut first = Vec::with_capacity(count);
    let (mut pos, mut nor) = (Vec::new(), Vec::new());
    for m in &made {
        first.push(pos.len() as u32);
        pos.extend_from_slice(&m.pos);
        nor.extend_from_slice(&m.nor);
    }

    // A quad around every grid edge the surface crosses.
    let vertex_of = |cell: [usize; 3]| -> Option<u32> {
        let b = grid.block(cell.map(|v| v / K))?;
        let [x, y, z] = cell.map(|v| v % K);
        let v = made[b].cells[(z * K + y) * K + x];
        (v != NONE).then(|| first[b] + v)
    };
    let mut idx = Vec::with_capacity(pos.len() * 6);
    for (b, block) in grid.blocks.iter().enumerate() {
        let values = &made[b].values;
        for k in 0..K {
            for j in 0..K {
                for i in 0..K {
                    let n = (k * R + j) * R + i;
                    for (e, step) in [1, R, R * R].into_iter().enumerate() {
                        let x = values[n] < 0.0;
                        if x == (values[n + step] < 0.0) {
                            continue;
                        }
                        let o = [
                            block.at[0] * K + i,
                            block.at[1] * K + j,
                            block.at[2] * K + k,
                        ];
                        let (u, v) = ((e + 1) % 3, (e + 2) % 3);
                        let q = |s: usize, t: usize| {
                            let mut c = o;
                            c[u] = c[u].checked_sub(s)?;
                            c[v] = c[v].checked_sub(t)?;
                            vertex_of(c)
                        };
                        let (Some(a), Some(b), Some(d), Some(f)) =
                            (q(1, 1), q(0, 1), q(0, 0), q(1, 0))
                        else {
                            continue;
                        };
                        idx.extend(if x {
                            [a, b, d, a, d, f]
                        } else {
                            [a, d, b, a, f, d]
                        });
                    }
                }
            }
        }
    }
    Surface { pos, nor, idx }
}

/// The vertices each vertex has an edge to, as ranges `from[v]..from[v + 1]`
/// of one list. Every edge is seen once from each side.
fn neighbours(idx: &[u32], count: usize) -> (Vec<u32>, Vec<u32>) {
    let mut from = vec![0u32; count + 1];
    for &v in idx {
        from[v as usize + 1] += 1;
    }
    for n in 0..count {
        from[n + 1] += from[n];
    }
    let mut fill = from.clone();
    let mut near = vec![0u32; idx.len()];
    for t in idx.as_chunks::<3>().0 {
        for e in 0..3 {
            let slot = &mut fill[t[e] as usize];
            near[*slot as usize] = t[(e + 1) % 3];
            *slot += 1;
        }
    }
    (from, near)
}

/// The four joints that move each point of the skin, and how much, out of 255.
pub(crate) struct Weights {
    pub joints: Vec<[u8; 4]>,
    pub amounts: Vec<[u8; 4]>,
}

/// Blended a little over the surface so that bends are round.
pub(crate) fn weights(parts: &[Part], surface: &Surface) -> Weights {
    assert_eq!(parts.len(), JOINTS);
    let lines: [Shape; JOINTS] = std::array::from_fn(|m| {
        let (a, b, r) = parts[m].line;
        Shape::Limb {
            a,
            b,
            ra: r,
            rb: r,
            k: 0.0,
        }
    });
    let count = surface.pos.len();
    let kin =
        |a: usize, b: usize| a == b || parts[a].parent == Some(b) || parts[b].parent == Some(a);

    let start: Vec<[f32; JOINTS]> = par::map(count, 512, |n| {
        let d: [f64; JOINTS] = std::array::from_fn(|m| {
            distance(&lines[m], &one(parts[m].place.local(surface.pos[n])))[0]
        });
        let mut best = 0;
        for m in 1..JOINTS {
            if d[m] < d[best] {
                best = m;
            }
        }
        let mut w = [0f32; JOINTS];
        let mut sum = 0.0;
        for m in 0..JOINTS {
            if kin(best, m) {
                let v = libm::exp(-(d[m] - d[best]) / 0.016);
                w[m] = v as f32;
                sum += v;
            }
        }
        w.map(|v| (f64::from(v) / sum) as f32)
    });

    let (from, near) = neighbours(&surface.idx, count);

    // Each joint spreads on its own, so they can be done side by side.
    let spread: Vec<Vec<f32>> = par::map(JOINTS, 1, |m| {
        let mut w: Vec<f32> = start.iter().map(|row| row[m]).collect();
        let mut next = w.clone();
        // Only what is within nine edges of the joint's skin can change.
        let mut reached: Vec<bool> = w.iter().map(|&v| v != 0.0).collect();
        let mut some: Vec<u32> = (0..count as u32).filter(|&n| reached[n as usize]).collect();
        let edges = |n: u32| &near[from[n as usize] as usize..from[n as usize + 1] as usize];
        let mut ring = 0;
        for _ in 0..ROUNDS {
            let end = some.len();
            for i in ring..end {
                for &q in edges(some[i]) {
                    if !std::mem::replace(&mut reached[q as usize], true) {
                        some.push(q);
                    }
                }
            }
            ring = end;
        }
        for _ in 0..ROUNDS {
            for &n in &some {
                let around = edges(n);
                let own = f64::from(w[n as usize]);
                let mean = if around.is_empty() {
                    own
                } else {
                    let sum: f64 = around.iter().map(|&q| f64::from(w[q as usize])).sum();
                    sum / around.len() as f64
                };
                next[n as usize] = (own * 0.4 + mean * 0.6) as f32;
            }
            std::mem::swap(&mut w, &mut next);
        }
        w
    });

    let packed = par::map(count, 1024, |n| {
        // The four largest, earlier joints first among equals.
        let mut top = [(0f32, 0u8); 4];
        for (m, column) in spread.iter().enumerate() {
            let w = column[n];
            if let Some(k) = top.iter().position(|t| w > t.0) {
                top.copy_within(k..3, k + 1);
                top[k] = (w, m as u8);
            }
        }
        let sum: f64 = top.iter().map(|t| f64::from(t.0)).sum();
        let (mut joints, mut amounts) = ([0u8; 4], [0u8; 4]);
        let mut left = 255u8;
        // The first takes what rounding leaves over, so the four add up to one.
        for k in (0..4).rev() {
            let v = if k == 0 {
                left
            } else {
                let share = (f64::from(top[k].0) / sum * 255.0 + 0.5).floor() as u8;
                share.min(left)
            };
            left -= v;
            amounts[k] = v;
            joints[k] = if v == 0 { 0 } else { top[k].1 };
        }
        (joints, amounts)
    });
    let (joints, amounts) = packed.into_iter().unzip();
    Weights { joints, amounts }
}

/// A cell gets one vertex even where two sheets of the surface pass through it,
/// which can leave an edge with four triangles. Each sheet gets its own copy of
/// that vertex, so that the surface is manifold. The web version keeps these
/// edges; a build has one or two of them.
pub(crate) fn unshare(surface: &mut Surface, weights: &mut Weights) {
    let (from, near) = neighbours(&surface.idx, surface.pos.len());
    let mut again = Vec::new();
    for a in 0..surface.pos.len() {
        let around = &near[from[a] as usize..from[a + 1] as usize];
        for (n, &b) in around.iter().enumerate() {
            if (a as u32) < b && around[..n].contains(&b) {
                again.push((a as u32, b));
            }
        }
    }
    for (a, b) in again {
        separate(surface, weights, a, b);
    }
}

/// A triangle seen from one of its corners: the two that follow it.
#[derive(Clone, Copy)]
struct Wedge {
    /// Where the corner is in the index list, and where the triangle starts.
    at: usize,
    start: usize,
    next: u32,
    last: u32,
}

fn wedges(idx: &[u32], v: u32) -> Vec<Wedge> {
    idx.iter()
        .enumerate()
        .filter(|&(_, &i)| i == v)
        .map(|(at, _)| {
            let start = at - at % 3;
            Wedge {
                at,
                start,
                next: idx[start + (at + 1) % 3],
                last: idx[start + (at + 2) % 3],
            }
        })
        .collect()
}

/// Splits the ends of an edge that two sheets share.
fn separate(surface: &mut Surface, weights: &mut Weights, a: u32, b: u32) {
    let pos = &surface.pos;
    let apart = |c: u32, d: u32| {
        let (c, d) = (pos[c as usize], pos[d as usize]);
        (0..3).map(|k| (c[k] - d[k]) * (c[k] - d[k])).sum::<f64>()
    };
    // One sheet: a triangle that walks the edge from a, and of those that walk
    // it back the one with the nearest third corner.
    let around = wedges(&surface.idx, a);
    let Some(one) = around.iter().find(|w| w.next == b) else {
        return;
    };
    let Some(two) = around
        .iter()
        .filter(|w| w.last == b)
        .min_by(|x, y| apart(x.next, one.last).total_cmp(&apart(y.next, one.last)))
    else {
        return;
    };
    let (one, two, across) = (one.start, two.start, [one.last, two.next]);

    for (v, other) in [(a, b), (b, a)] {
        let around = wedges(&surface.idx, v);
        // Going round v, from one triangle to the one beyond its last edge. On
        // the shared edge there are two to choose from: stay on the sheet.
        let beyond = |w: &Wedge| {
            let fits = |n: &&Wedge| {
                n.next == w.last
                    && (w.last != other
                        || (n.start == one || n.start == two) == (w.start == one || w.start == two))
            };
            around.iter().find(fits).copied()
        };
        let Some(first) = around.iter().find(|w| w.start == one).copied() else {
            continue;
        };
        let mut fan = vec![first];
        while let Some(w) = beyond(&fan[fan.len() - 1]) {
            if w.start == first.start || fan.len() >= around.len() {
                break;
            }
            fan.push(w);
        }
        // One ring holds everything: nothing to take apart here.
        if fan.len() == around.len() {
            continue;
        }
        let copy = surface.pos.len() as u32;
        // A little towards its own sheet, so that welding by place keeps them apart.
        let (here, c, d) = (
            surface.pos[v as usize],
            surface.pos[across[0] as usize],
            surface.pos[across[1] as usize],
        );
        surface
            .pos
            .push([0, 1, 2].map(|k| here[k] + ((c[k] + d[k]) / 2.0 - here[k]) * 0.05));
        surface.nor.push(surface.nor[v as usize]);
        weights.joints.push(weights.joints[v as usize]);
        weights.amounts.push(weights.amounts[v as usize]);
        for w in fan {
            surface.idx[w.at] = copy;
        }
    }
}
