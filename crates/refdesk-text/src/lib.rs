//! Text layout for notes: one shaping and wrapping engine for the window,
//! exports and headless use, with bundled fonts so every computer agrees.
//!
//! Layout happens in units of which a plain letter is 20 high, whatever the
//! zoom, so wrapping never changes while zooming. In a note those units start at
//! one letter right and 0.8 down from the top left, see [`to_layout`].
mod fonts;
mod format;
mod layout;
mod raster;

pub use fonts::{CONTROLS, needs_system_fonts, preload_system_fonts, system_fonts_ready};
pub use format::Mark;
pub use layout::{Glyph, Layout, Line, Run};
pub use raster::{Command, GlyphImage, Raster};

use refdesk_core::{Item, Pt, Rect, Shape, rotate};
use std::sync::Arc;

/// The wrap column, in layout units, of a note `width` board units wide.
pub fn wrap_width(width: f64, size: f64) -> f64 {
    let units = ((width / size - 2.) * 20.).clamp(30., 1e6);
    // Scaling a note must not move a word because of the last bit of a float.
    (units * 64.).round() / 64.
}

/// A note's text with its formatting applied, wrapped to `width` layout units.
pub fn layout(text: &str, width: f64) -> Arc<Layout> {
    layout::cached(text, width as f32, true)
}

/// The text exactly as typed, markup and all, for an editor.
pub fn source_layout(text: &str, width: f64) -> Arc<Layout> {
    layout::cached(text, width as f32, false)
}

/// The formatted layout of a note item; None for anything else.
pub fn note_layout(item: &Item) -> Option<Arc<Layout>> {
    let Shape::Note { text, .. } = &item.shape else {
        return None;
    };
    Some(layout(text, wrap_width(item.bounds[2], item.size)))
}

/// Box for a note whose top left is `at`. `size` is the letter height in board
/// units. `width` sets the wrap column; without it the box hugs the text, up to
/// 17 letters. Height grows with the text and never drops below `min_height`.
pub fn note_bounds(
    [x, y]: Pt,
    text: &str,
    size: f64,
    width: Option<f64>,
    min_height: Option<f64>,
) -> Rect {
    let l = layout(text, wrap_width(width.unwrap_or(17. * size), size));
    // The slack of the automatic width is the web version's: it keeps the
    // wrap column of the finished box wider than the widest line.
    let w = match width {
        Some(w) => w.max(3.5 * size),
        None => (f64::from(l.w) * 1.05 / 20. + 2.02).max(5.) * size,
    };
    let h = (f64::from(l.h) / 20. + 1.6) * size;
    [x, y, w, h.max(min_height.unwrap_or(0.))]
}

/// Dark or white text for a note of this colour.
pub fn note_ink(color: &str) -> &'static str {
    match refdesk_core::look::is_light(color) {
        true => "#201f22",
        false => "#ffffff",
    }
}

/// The color of a note's words.
pub fn words_ink(item: &Item) -> &str {
    match item.plain {
        true => &item.color,
        false => note_ink(&item.color),
    }
}

/// A board point in the layout units of a note.
pub fn to_layout(item: &Item, point: Pt) -> Pt {
    let [x, y] = rotate(point, item.center(), -item.rot);
    let (s, k) = (item.size, item.size / 20.);
    [
        (x - item.bounds[0] - s) / k,
        (y - item.bounds[1] - s * 0.8) / k,
    ]
}

/// A layout point of a note on the board.
pub fn from_layout(item: &Item, [x, y]: Pt) -> Pt {
    let (s, k) = (item.size, item.size / 20.);
    let p = [item.bounds[0] + s + x * k, item.bounds[1] + s * 0.8 + y * k];
    rotate(p, item.center(), item.rot)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteHit {
    /// The checkbox of this line of the text.
    Check(usize),
    Link(Arc<str>),
}

/// What can be clicked at a board point of a note.
pub fn note_at(item: &Item, point: Pt) -> Option<NoteHit> {
    let l = note_layout(item)?;
    let [bx, by, bw, bh] = item.bounds;
    if !refdesk_core::inside(
        [bx, by, bw, bh],
        rotate(point, item.center(), -item.rot),
        0.,
    ) {
        return None;
    }
    let [x, y] = to_layout(item, point);
    let (x, y) = (x as f32, y as f32);
    for line in &l.lines {
        if y < line.y - 2. || y > line.y + line.h + 2. {
            continue;
        }
        let boxed = matches!(line.mark, Some(Mark::Todo | Mark::Done));
        if boxed && if line.rtl { x > l.width - 28. } else { x < 28. } {
            return Some(NoteHit::Check(line.row));
        }
        let link = line
            .runs
            .iter()
            .filter(|r| x >= r.x && x <= r.x + r.w)
            .find_map(|r| r.link.clone());
        if let Some(link) = link {
            return Some(NoteHit::Link(link));
        }
    }
    None
}

/// `text` with the first checkbox of line `row` ticked or unticked.
pub fn toggle_check(text: &str, row: usize) -> String {
    let mut out = text.to_owned();
    let start: usize = text.split('\n').take(row).map(|l| l.len() + 1).sum();
    let line = text.split('\n').nth(row).unwrap_or("");
    let found = line
        .as_bytes()
        .windows(3)
        .position(|w| w[0] == b'[' && matches!(w[1], b' ' | b'x' | b'X') && w[2] == b']');
    if let Some(at) = found {
        let at = start + at + 1;
        let tick = if &out[at..at + 1] == " " { "x" } else { " " };
        out.replace_range(at..at + 1, tick);
    }
    out
}
