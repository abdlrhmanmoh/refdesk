//! Shaped, wrapped text in layout units (20 per letter of a plain line), and
//! the cursor questions an editor asks about it.
use crate::{
    fonts::{self, ARABIC, SANS},
    format::{self, Mark, Paragraph, Span},
};
use cosmic_text::{
    Attrs, AttrsList, Family, Font, FontSystem, Hinting, LayoutGlyph, ShapeLine, Shaping, Weight,
    Wrap,
};
use refdesk_core::{Pt, Rect};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    sync::{Arc, LazyLock, Mutex},
};
use unicode_segmentation::UnicodeSegmentation;

const GAP: f32 = 2.4;

#[derive(Clone, Debug)]
pub struct Glyph {
    /// Left edge of the glyph's box.
    pub x: f32,
    pub advance: f32,
    /// Where the glyph is drawn from, relative to `x` and the baseline.
    pub offset: [f32; 2],
    /// Letter height.
    pub size: f32,
    /// Bytes of the source text this glyph shows.
    pub source: Range<usize>,
    pub bold: bool,
    pub rtl: bool,
    pub(crate) id: u16,
    pub(crate) weight: u16,
    pub(crate) font: u16,
    pub(crate) blank: bool,
    span: u16,
}

/// A stretch of one line with one style, left to right as seen.
#[derive(Clone, Debug)]
pub struct Run {
    pub x: f32,
    pub w: f32,
    pub bold: bool,
    pub link: Option<Arc<str>>,
    pub source: Range<usize>,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub y: f32,
    pub h: f32,
    /// Letter height.
    pub size: f32,
    /// Left edge and width of the text, without trailing spaces.
    pub x: f32,
    pub w: f32,
    /// Room taken by the mark, on the right for right-to-left lines.
    pub indent: f32,
    /// Bullet or checkbox, on the first line of its paragraph only.
    pub mark: Option<Mark>,
    pub rtl: bool,
    /// Which line of the source text.
    pub row: usize,
    /// Source bytes on this line, including hidden markup.
    pub source: Range<usize>,
    pub runs: Vec<Run>,
    pub glyphs: Vec<Glyph>,
}
impl Line {
    pub fn baseline(&self) -> f32 {
        self.y + self.h * 0.76
    }
}

pub struct Layout {
    text: Arc<str>,
    formatted: bool,
    /// The wrap column.
    pub width: f32,
    /// Widest line including its mark, and height of all lines.
    pub w: f32,
    pub h: f32,
    pub lines: Vec<Line>,
    pub(crate) fonts: Vec<Arc<Font>>,
}

/// One grapheme on a line, for cursor work.
struct Cell {
    source: Range<usize>,
    x: [f32; 2],
    rtl: bool,
}
impl Cell {
    fn leading(&self) -> f32 {
        self.x[usize::from(self.rtl)]
    }
    fn trailing(&self) -> f32 {
        self.x[usize::from(!self.rtl)]
    }
}

impl Layout {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Graphemes in the order of the source text. A ligature is split evenly.
    fn cells(&self, line: &Line) -> Vec<Cell> {
        let mut glyphs: Vec<&Glyph> = line.glyphs.iter().collect();
        glyphs.sort_by_key(|g| g.source.start);
        let mut out = Vec::with_capacity(glyphs.len());
        for cluster in glyphs.chunk_by(|a, b| a.source.start == b.source.start) {
            let source = cluster[0].source.clone();
            let left = cluster.iter().map(|g| g.x).fold(f32::MAX, f32::min);
            let right = cluster
                .iter()
                .map(|g| g.x + g.advance)
                .fold(f32::MIN, f32::max);
            let rtl = cluster[0].rtl;
            let parts = self.text[source.clone()].grapheme_indices(true);
            let step = (right - left) / parts.clone().count().max(1) as f32;
            for (n, (at, part)) in parts.enumerate() {
                let x = if rtl {
                    right - step * (n + 1) as f32
                } else {
                    left + step * n as f32
                };
                out.push(Cell {
                    source: source.start + at..source.start + at + part.len(),
                    x: [x, x + step],
                    rtl,
                });
            }
        }
        out
    }

    fn line_of(&self, offset: usize) -> usize {
        self.lines
            .iter()
            .rposition(|l| l.source.start <= offset)
            .unwrap_or(0)
    }

    /// Where the cursor stands before the byte at `offset`: `[x, y, 0, height]`.
    pub fn caret(&self, offset: usize) -> Rect {
        let offset = self.text.floor_char_boundary(offset);
        let line = &self.lines[self.line_of(offset)];
        let cells = self.cells(line);
        let x = match cells.iter().find(|c| c.source.end > offset) {
            Some(c) => c.leading(),
            None => cells.last().map_or(line.x, Cell::trailing),
        };
        [x.into(), line.y.into(), 0., line.h.into()]
    }

    fn hit_line(&self, n: usize, x: f32) -> usize {
        let line = &self.lines[n];
        let cells = self.cells(line);
        let away = |c: &Cell| (c.x[0] - x).max(x - c.x[1]).max(0.);
        let Some(cell) = cells.iter().min_by(|a, b| away(a).total_cmp(&away(b))) else {
            return line.source.start;
        };
        let left = x < (cell.x[0] + cell.x[1]) / 2.;
        let offset = if left != cell.rtl {
            cell.source.start
        } else {
            cell.source.end
        };
        // Stay on the line that was pointed at where a word was split.
        match self.lines.get(n + 1) {
            Some(next) if offset >= next.source.start => cell.source.start,
            _ => offset,
        }
    }

    /// The byte offset nearest to a point.
    pub fn hit(&self, [x, y]: Pt) -> usize {
        let n = self
            .lines
            .iter()
            .position(|l| (y as f32) < l.y + l.h + GAP / 2.)
            .unwrap_or(self.lines.len() - 1);
        self.hit_line(n, x as f32)
    }

    /// The offset one line up or down. `x` is the column to aim for; pass the
    /// same one while the key repeats. Leaving the text goes to its start or end.
    pub fn move_line(&self, offset: usize, down: bool, x: Option<f64>) -> usize {
        let offset = self.text.floor_char_boundary(offset);
        let n = self.line_of(offset);
        let x = x.unwrap_or_else(|| self.caret(offset)[0]) as f32;
        match if down { n + 1 } else { n.wrapping_sub(1) } {
            to if to < self.lines.len() => self.hit_line(to, x),
            _ if down => self.text.len(),
            _ => 0,
        }
    }

    /// Rectangles that cover the selected bytes.
    pub fn selection(&self, range: Range<usize>) -> Vec<Rect> {
        let mut out: Vec<Rect> = Vec::new();
        for line in &self.lines {
            if line.source.start >= range.end || line.source.end <= range.start {
                continue;
            }
            let mut spans: Vec<[f32; 2]> = self
                .cells(line)
                .into_iter()
                .filter(|c| c.source.start < range.end && c.source.end > range.start)
                .map(|c| c.x)
                .collect();
            spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let first = out.len();
            for [a, b] in spans {
                match out[first..].last_mut() {
                    Some(r) if f64::from(a) <= r[0] + r[2] + 0.5 => {
                        r[2] = r[2].max(f64::from(b) - r[0])
                    }
                    _ => out.push([a.into(), line.y.into(), (b - a).into(), line.h.into()]),
                }
            }
        }
        out
    }
}

const MAX_LAYOUTS: usize = 4096;
const MAX_GLYPHS: usize = 400_000;

/// Two generations: what was used since the last overflow survives the next.
#[derive(Default)]
struct Cache {
    young: HashMap<u64, Arc<Layout>>,
    old: HashMap<u64, Arc<Layout>>,
    glyphs: usize,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

pub(crate) fn cached(text: &str, width: f32, formatted: bool) -> Arc<Layout> {
    let mut hasher = DefaultHasher::new();
    (text, width.to_bits(), formatted).hash(&mut hasher);
    let key = hasher.finish();
    let same = |l: &Arc<Layout>| {
        *l.text == *text && l.width.to_bits() == width.to_bits() && l.formatted == formatted
    };
    let lock = || CACHE.lock().unwrap_or_else(|e| e.into_inner());
    {
        let mut cache = lock();
        if let Some(l) = cache.young.get(&key).filter(|l| same(l)) {
            return l.clone();
        }
        if let Some(l) = cache.old.get(&key).filter(|l| same(l)).cloned() {
            cache.keep(key, l.clone());
            return l;
        }
    }
    let layout = Arc::new(build(
        &mut fonts::engine(text)
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
        text,
        width,
        formatted,
    ));
    lock().keep(key, layout.clone());
    layout
}

impl Cache {
    fn keep(&mut self, key: u64, layout: Arc<Layout>) {
        self.glyphs += layout.lines.iter().map(|l| l.glyphs.len()).sum::<usize>();
        self.young.insert(key, layout);
        if self.young.len() >= MAX_LAYOUTS || self.glyphs >= MAX_GLYPHS {
            self.old = std::mem::take(&mut self.young);
            self.glyphs = 0;
        }
    }
}

fn arabic(c: char) -> bool {
    matches!(c, '\u{600}'..='\u{6ff}' | '\u{750}'..='\u{77f}' | '\u{8a0}'..='\u{8ff}'
        | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

/// Characters that would end a bidi paragraph, which the shaper cannot take
/// inside a line. Each is replaced by a space of the same length in bytes.
fn push_shown(out: &mut String, text: &str) {
    out.extend(text.chars().map(|c| match c {
        '\r' | '\u{1c}'..='\u{1e}' => ' ',
        '\u{85}' => '\u{a0}',
        '\u{2029}' => '\u{2000}',
        c => c,
    }));
}

/// A piece of the shown paragraph and where it came from.
struct Piece {
    shown: usize,
    source: Range<usize>,
    bold: bool,
    link: Option<Arc<str>>,
}

fn attrs_for(pieces: &[Piece], shown: &str) -> AttrsList {
    let base = Attrs::new().family(Family::Name(SANS));
    let mut list = AttrsList::new(&base);
    for piece in pieces {
        let end = piece.shown + piece.source.len();
        let weight = if piece.bold {
            Weight::SEMIBOLD
        } else {
            Weight::NORMAL
        };
        // Name the Arabic face for Arabic letters: fallback would not keep the weight.
        let mut at = piece.shown;
        let mut family = None;
        for (i, c) in shown[piece.shown..end].char_indices() {
            // Joiners belong to the letters around them.
            if matches!(c, '\u{200c}' | '\u{200d}') && family.is_some() {
                continue;
            }
            let next = if arabic(c) { ARABIC } else { SANS };
            if let Some(f) = family.filter(|&f| f != next) {
                let i = piece.shown + i;
                list.add_span(at..i, &base.clone().family(Family::Name(f)).weight(weight));
                at = i;
            }
            family = Some(next);
        }
        if let Some(f) = family {
            list.add_span(
                at..end,
                &base.clone().family(Family::Name(f)).weight(weight),
            );
        }
    }
    list
}

fn build(fonts: &mut FontSystem, text: &str, width: f32, formatted: bool) -> Layout {
    let mut out = Layout {
        text: text.into(),
        formatted,
        width,
        w: 0.,
        h: 0.,
        lines: Vec::new(),
        fonts: Vec::new(),
    };
    let mut faces = HashMap::new();
    let (mut y, mut row_start) = (0., 0);
    let mut shown = String::new();
    let mut pieces = Vec::new();
    for (row, raw) in text.split('\n').enumerate() {
        let (para, spans) = if formatted {
            let p = format::paragraph(raw);
            let spans = format::spans(raw, p.start, p.bold);
            (p, spans)
        } else {
            let whole = Span {
                range: 0..raw.len(),
                bold: false,
                link: false,
            };
            (Paragraph::PLAIN, vec![whole])
        };
        let rtl = format::rtl(&raw[para.start..]);
        // A direction mark makes the shaper agree with the rule above.
        shown.clear();
        shown.push(if rtl { '\u{200f}' } else { '\u{200e}' });
        let prefix = shown.len();
        pieces.clear();
        for s in spans.into_iter().filter(|s| !s.range.is_empty()) {
            pieces.push(Piece {
                shown: shown.len(),
                source: row_start + s.range.start..row_start + s.range.end,
                bold: s.bold,
                link: s.link.then(|| raw[s.range.clone()].into()),
            });
            push_shown(&mut shown, &raw[s.range]);
        }
        let room = (width - para.indent).max(10.);
        let shaped = ShapeLine::new(
            fonts,
            &shown,
            &attrs_for(&pieces, &shown),
            Shaping::Advanced,
            4,
        );
        let mut visual = shaped.layout(
            para.px,
            Some(room + 0.01),
            Wrap::WordOrGlyph,
            None,
            None,
            Hinting::Disabled,
        );
        visual.retain(|l| l.glyphs.iter().any(|g| g.end > prefix));
        let count = visual.len().max(1);
        let mut visual = visual.into_iter();
        let h = para.px * 1.25;
        for n in 0..count {
            let glyphs = visual.next().map(|l| l.glyphs).unwrap_or_default();
            let mut line = Line {
                y,
                h,
                size: para.px,
                x: 0.,
                w: 0.,
                indent: para.indent,
                mark: para.mark.filter(|_| n == 0),
                rtl,
                row,
                source: row_start..row_start + raw.len(),
                runs: Vec::new(),
                glyphs: Vec::with_capacity(glyphs.len()),
            };
            for g in glyphs.iter().filter(|g| g.end > prefix) {
                line.glyphs.push(glyph(g, prefix, &pieces, &shown, |g| {
                    *faces
                        .entry((g.font_id, g.font_weight.0))
                        .or_insert_with(|| {
                            let font = fonts.get_font(g.font_id, g.font_weight);
                            out.fonts.extend(font);
                            out.fonts.len().saturating_sub(1) as u16
                        })
                }));
            }
            place(&mut line, width, n == 0);
            line.runs = runs(&line, &pieces);
            if n > 0 {
                line.source.start = line
                    .glyphs
                    .iter()
                    .map(|g| g.source.start)
                    .min()
                    .unwrap_or(line.source.end);
            }
            if n + 1 < count {
                line.source.end = line
                    .glyphs
                    .iter()
                    .map(|g| g.source.end)
                    .max()
                    .unwrap_or(line.source.start);
            }
            out.w = out.w.max(line.w + line.indent);
            out.lines.push(line);
            y += h + GAP;
        }
        row_start += raw.len() + 1;
    }
    out.h = (y - GAP).max(25.);
    out
}

fn glyph(
    g: &LayoutGlyph,
    prefix: usize,
    pieces: &[Piece],
    shown: &str,
    mut font: impl FnMut(&LayoutGlyph) -> u16,
) -> Glyph {
    let start = g.start.max(prefix);
    let piece = |at: usize| pieces.partition_point(|p| p.shown <= at).saturating_sub(1);
    let (first, last) = (piece(start), piece(g.end - 1));
    let source = |n: usize, at: usize| pieces[n].source.start + (at - pieces[n].shown);
    Glyph {
        x: g.x,
        advance: g.w,
        offset: [g.font_size * g.x_offset, g.y - g.font_size * g.y_offset],
        size: g.font_size,
        source: source(first, start)..source(last, g.end),
        bold: pieces[first].bold,
        rtl: g.level.is_rtl(),
        id: g.glyph_id,
        weight: g.font_weight.0,
        font: font(g),
        blank: shown[start..g.end].chars().all(char::is_whitespace),
        span: first as u16,
    }
}

/// Put a line against its margin. Trailing spaces hang outside, and so do the
/// spaces a wrapped line starts with.
fn place(line: &mut Line, width: f32, first: bool) {
    let rtl = line.rtl;
    let edge = |all: bool| {
        let used = line.glyphs.iter().filter(|g| all || !g.blank);
        let left = used.clone().map(|g| g.x).reduce(f32::min);
        let right = used.map(|g| g.x + g.advance).reduce(f32::max);
        left.zip(right)
    };
    let ink = edge(false);
    // The side where the paragraph starts keeps its indentation.
    let start = if first { edge(true) } else { ink };
    let (left, right) = match (start, ink) {
        (Some(s), Some(i)) if rtl => (i.0, s.1),
        (Some(s), Some(i)) => (s.0, i.1),
        (Some(s), None) => {
            let at = if rtl { s.1 } else { s.0 };
            (at, at)
        }
        _ => (0., 0.),
    };
    let shift = if rtl {
        width - line.indent - right
    } else {
        line.indent - left
    };
    let shift = if line.glyphs.is_empty() {
        if rtl {
            width - line.indent
        } else {
            line.indent
        }
    } else {
        shift
    };
    for g in &mut line.glyphs {
        g.x += shift;
    }
    line.x = left + shift;
    line.w = right - left;
}

fn runs(line: &Line, pieces: &[Piece]) -> Vec<Run> {
    let mut seen: Vec<&Glyph> = line.glyphs.iter().collect();
    seen.sort_by(|a, b| a.x.total_cmp(&b.x));
    seen.chunk_by(|a, b| a.span == b.span)
        .filter_map(|run| {
            let left = run.iter().map(|g| g.x).fold(f32::MAX, f32::min).max(line.x);
            let right = run
                .iter()
                .map(|g| g.x + g.advance)
                .fold(f32::MIN, f32::max)
                .min(line.x + line.w);
            let piece = &pieces[usize::from(run[0].span)];
            (right > left).then(|| Run {
                x: left,
                w: right - left,
                bold: piece.bold,
                link: piece.link.clone(),
                source: run.iter().map(|g| g.source.start).min().unwrap_or(0)
                    ..run.iter().map(|g| g.source.end).max().unwrap_or(0),
            })
        })
        .collect()
}
