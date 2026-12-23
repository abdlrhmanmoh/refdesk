//! Text layout for notes: one shaping and wrapping engine for the window,
//! exports and headless use, with bundled fonts so every computer agrees.
use refdesk_core::{Pt, Rect};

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
    // Placeholder until the layout engine lands: half an em per letter.
    let w = width.unwrap_or(17. * size).max(3.5 * size);
    let columns = ((w / size - 2.) * 2.).max(1.);
    let rows: f64 = text
        .split('\n')
        .map(|l| (l.chars().count() as f64 / columns).ceil().max(1.))
        .sum();
    let h = (rows * 1.37 + 1.6) * size;
    [x, y, w, h.max(min_height.unwrap_or(0.))]
}
