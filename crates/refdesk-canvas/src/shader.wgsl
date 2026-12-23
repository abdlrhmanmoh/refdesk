// One pipeline for the whole board: every instance is a quad and `kind` says
// what to fill it with. Positions are in pixels of the viewport, colors are
// blended in gamma space and premultiplied.

struct Globals {
    // The camera center in board units, split like the instance anchors.
    cam_cell: vec2<i32>,
    cam_frac: vec2<f32>,
    size: vec2<f32>,
    // Where pixels land: the viewport, or a region of the coverage mask.
    target_size: vec2<f32>,
    offset: vec2<f32>,
    zoom: f32,
    scale: f32,
    flags: u32,
    grid_step: f32,
    grid_phase: vec2<f32>,
    grid_color: vec4<f32>,
}
const WHOLE_GRAY: u32 = 1u;
const LINEAR_TARGET: u32 = 2u;

const SEGMENT: u32 = 0u;
const FRAME: u32 = 1u;
const SOLID: u32 = 2u;
const ATLAS: u32 = 3u;
const EXTERNAL: u32 = 4u;
const BACKGROUND: u32 = 5u;
const GRID: u32 = 6u;
const DIM: u32 = 7u;
const MASKED: u32 = 8u;
const MIRROR: u32 = 64u;
const GRAY: u32 = 128u;
const HAS_PREV: u32 = 256u;
const HAS_NEXT: u32 = 512u;
const SNAP: u32 = 1024u;
// Pixels: more than rounding, too little to see.
const TIE: f32 = 0.002;

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var atlas: texture_2d_array<f32>;
@group(1) @binding(0) var outside: texture_2d<f32>;

struct Instance {
    @location(0) cell: vec2<i32>,
    @location(1) frac: vec2<f32>,
    @location(2) a: vec4<f32>,
    @location(3) b: vec4<f32>,
    @location(4) c: vec2<f32>,
    @location(5) color: vec4<f32>,
    @location(6) kind: u32,
}
struct Varying {
    @builtin(position) position: vec4<f32>,
    // Pixels in the shape's own frame.
    @location(0) p: vec2<f32>,
    @location(1) @interpolate(flat) q: vec4<f32>,
    @location(2) @interpolate(flat) r: vec4<f32>,
    @location(3) @interpolate(flat) s: vec4<f32>,
    @location(4) @interpolate(flat) color: vec4<f32>,
    @location(5) @interpolate(flat) kind: u32,
}

fn turned(v: vec2<f32>, rot: vec2<f32>) -> vec2<f32> {
    return vec2(v.x * rot.x - v.y * rot.y, v.x * rot.y + v.y * rot.x);
}
fn radius(r: f32) -> f32 {
    // Lines never get thinner than one pixel.
    return max(r * g.zoom, 0.5);
}

@vertex
fn vertex(i: Instance, @builtin(vertex_index) n: u32) -> Varying {
    let corner = vec2(f32(n & 1u), f32(n >> 1u));
    let kind = i.kind & 15u;
    // Integers first: exact however far from the origin the board goes.
    var anchor = (vec2<f32>(i.cell - g.cam_cell) + (i.frac - g.cam_frac)) * g.zoom + g.size * 0.5;
    var out: Varying;
    var pos = corner * g.size;
    out.kind = i.kind;
    out.color = i.color;
    out.p = pos;
    if kind == SEGMENT {
        let along = i.a.xy * g.zoom;
        let r0 = radius(i.b.z);
        let r1 = radius(i.b.w);
        let len = length(along);
        var dir = vec2(1.0, 0.0);
        if len > 1e-6 {
            dir = along / len;
        }
        let pad = max(r0, r1) + 1.0;
        let x = mix(-pad, len + pad, corner.x);
        let y = mix(-pad, pad, corner.y);
        pos = anchor + dir * x + vec2(-dir.y, dir.x) * y;
        out.p = pos - anchor;
        out.q = vec4(along, i.a.zw * g.zoom);
        out.r = vec4(i.b.xy * g.zoom, r0, r1);
        out.s = vec4(radius(i.c.x), radius(i.c.y), 0.0, 0.0);
    } else if kind == FRAME {
        let half = i.a.xy * g.zoom;
        let pen = radius(i.a.z);
        let local = (corner * 2.0 - 1.0) * (half + pen + 1.0);
        pos = anchor + turned(local, i.b.xy);
        out.p = local;
        out.q = vec4(half, pen, 0.0);
    } else if kind == SOLID || kind == ATLAS || kind == EXTERNAL {
        let half = i.a.xy * g.zoom;
        if (i.kind & SNAP) != 0u {
            let corner_px = anchor - half;
            anchor += round(corner_px) - corner_px;
        }
        let local = (corner * 2.0 - 1.0) * (half + 1.0);
        pos = anchor + turned(local, i.a.zw);
        out.p = local;
        // A negative radius is in logical pixels, otherwise in board units.
        var round_by = i.c.x * g.zoom;
        if i.c.x < 0.0 {
            round_by = -i.c.x * g.scale;
        }
        out.q = vec4(half, min(round_by, min(half.x, half.y)), 0.0);
        out.r = i.b;
    } else if kind == GRID || kind == BACKGROUND {
        out.p = pos;
    } else if kind == DIM {
        let back = vec2(i.a.z, -i.a.w);
        out.p = turned(pos - anchor, back);
        out.q = vec4(i.a.xy * g.zoom, 0.0, 0.0);
    } else if kind == MASKED {
        pos = mix(i.a.xy, i.a.zw, corner);
        out.p = pos - i.a.xy + i.b.xy;
    }
    let ndc = (pos + g.offset) / g.target_size * 2.0 - 1.0;
    out.position = vec4(ndc.x, -ndc.y, 0.0, 1.0);
    return out;
}

// Inigo Quilez's capsule with a different radius at each end.
fn capsule(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, ra: f32, rb: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = dot(ba, ba);
    let d = ra - rb;
    // One end's circle holds the other, or the segment has no length.
    if h <= d * d + 1e-6 {
        return min(length(pa) - ra, length(p - b) - rb);
    }
    let q = vec2(abs(dot(pa, vec2(ba.y, -ba.x))), dot(pa, ba)) / h;
    let c = vec2(sqrt(h - d * d), d);
    let k = c.x * q.y - c.y * q.x;
    let n = dot(q, q);
    if k < 0.0 {
        return sqrt(h * n) - ra;
    }
    if k > c.x {
        return sqrt(h * (n + 1.0 - 2.0 * q.y)) - rb;
    }
    return dot(c, q) - ra;
}
fn covered(distance: f32) -> f32 {
    return clamp(0.5 - distance, 0.0, 1.0);
}
// How much of the pixel an upright box of this half size covers.
fn box_cover(p: vec2<f32>, half: vec2<f32>) -> f32 {
    let c = clamp(min(half - abs(p) + 0.5, 2.0 * half), vec2(0.0), vec2(1.0));
    return c.x * c.y;
}
fn round_box(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half + r;
    return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}
fn rounded_cover(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    if r <= 0.0 {
        return box_cover(p, half);
    }
    return covered(round_box(p, half, r));
}

struct Lookup {
    uv: vec2<f32>,
    lod: f32,
}
// Undo mirror, then the quarter turns, then look inside the crop.
fn lookup(in: Varying, dims: vec2<f32>) -> Lookup {
    var half = in.q.xy;
    var uv = clamp(in.p / (2.0 * half) + 0.5, vec2(0.0), vec2(1.0));
    if (in.kind & MIRROR) != 0u {
        uv.x = 1.0 - uv.x;
    }
    let turns = (in.kind >> 4u) & 3u;
    for (var n = 0u; n < turns; n++) {
        uv = vec2(uv.y, 1.0 - uv.x);
    }
    if (turns & 1u) == 1u {
        half = half.yx;
    }
    let region = in.r;
    let texels = region.zw * dims / (2.0 * half);
    let last = f32((in.kind >> 11u) & 15u) - 1.0;
    var out: Lookup;
    out.lod = clamp(log2(max(texels.x, texels.y)), 0.0, last);
    // Half a texel of the coarser level inside, so that nothing outside the crop
    // or the slot is blended in.
    let inset = 0.5 * exp2(ceil(out.lod)) / dims;
    let middle = region.xy + region.zw * 0.5;
    let low = min(region.xy + inset, middle);
    let high = max(region.xy + region.zw - inset, middle);
    out.uv = clamp(region.xy + region.zw * uv, low, high);
    return out;
}

fn grid_cover(at: f32, phase: f32) -> f32 {
    let half = 0.5 / g.scale;
    let k = floor((at - phase) / g.grid_step);
    var most = 0.0;
    for (var n = 0.0; n < 2.0; n += 1.0) {
        // Dots start on whole logical pixels and are 1.5 wide.
        let start = floor(phase + (k + n) * g.grid_step);
        most = max(most, min(at + half, start + 1.5) - max(at - half, start));
    }
    return clamp(most / (2.0 * half), 0.0, 1.0);
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3(2.4));
    return select(high, low, c <= vec3(0.04045));
}
// From premultiplied gamma space to what the target stores.
fn finish(color: vec4<f32>, gray: bool) -> vec4<f32> {
    var c = color;
    if gray || (g.flags & WHOLE_GRAY) != 0u {
        c = vec4(vec3(dot(c.rgb, vec3(0.2126, 0.7152, 0.0722))), c.a);
    }
    if (g.flags & LINEAR_TARGET) != 0u && c.a > 0.0 {
        c = vec4(to_linear(c.rgb / c.a) * c.a, c.a);
    }
    return c;
}

@fragment
fn fragment(in: Varying) -> @location(0) vec4<f32> {
    let kind = in.kind & 15u;
    var color = vec4(in.color.rgb, 1.0) * in.color.a;
    var cover = 1.0;
    if kind == SEGMENT {
        let d = capsule(in.p, vec2(0.0), in.q.xy, in.r.z, in.r.w);
        cover = covered(d);
        // Where neighbouring segments overlap, only the nearest one paints the
        // soft edge, or dense pen strokes would get hard, heavy outlines. Around
        // a joint both are equally near, up to rounding: then the later paints.
        if cover > 0.0 && cover < 1.0 {
            if (in.kind & HAS_PREV) != 0u
                && d > capsule(in.p, in.q.zw, vec2(0.0), in.s.x, in.r.z) + TIE {
                discard;
            }
            if (in.kind & HAS_NEXT) != 0u
                && d >= capsule(in.p, in.q.xy, in.r.xy, in.r.w, in.s.y) - TIE {
                discard;
            }
        }
    } else if kind == FRAME {
        let half = in.q.xy;
        let pen = in.q.z;
        cover = covered(round_box(in.p, half + pen, pen));
        if all(half > vec2(pen)) {
            cover *= 1.0 - box_cover(in.p, half - pen);
        }
    } else if kind == SOLID {
        cover = rounded_cover(in.p, in.q.xy, in.q.z);
    } else if kind == ATLAS {
        let at = lookup(in, vec2<f32>(textureDimensions(atlas)));
        let layer = i32((in.kind >> 15u) & 0xffffu);
        color = textureSampleLevel(atlas, samp, at.uv, layer, at.lod) * in.color.a;
        cover = box_cover(in.p, in.q.xy);
    } else if kind == EXTERNAL {
        let at = lookup(in, vec2<f32>(textureDimensions(outside)));
        color = textureSampleLevel(outside, samp, at.uv, at.lod) * in.color.a;
        cover = box_cover(in.p, in.q.xy);
    } else if kind == GRID {
        let at = in.p / g.scale;
        color = g.grid_color;
        cover = grid_cover(at.x, g.grid_phase.x) * grid_cover(at.y, g.grid_phase.y);
    } else if kind == DIM {
        cover = 1.0 - box_cover(in.p, in.q.xy);
    } else if kind == MASKED {
        cover = textureLoad(outside, vec2<i32>(in.p), 0).r;
    }
    if cover <= 0.0 {
        discard;
    }
    return finish(color, (in.kind & GRAY) != 0u) * cover;
}

// Coverage of a translucent stroke. Blending keeps the largest value, so where
// segments overlap nothing adds up.
@fragment
fn mask(in: Varying) -> @location(0) vec4<f32> {
    return vec4(covered(capsule(in.p, vec2(0.0), in.q.xy, in.r.z, in.r.w)));
}
