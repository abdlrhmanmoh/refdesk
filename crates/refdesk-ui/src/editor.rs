//! The note being typed, in place on the board and laid out like the finished
//! one.
//!
//! egui's `TextEdit` does the typing: input methods, selection, clipboard and
//! its own undo. It is never seen. It is given the rows of the note's own
//! layout, so that its cursor moves as the note wraps, and the note, the
//! selection and the caret are drawn here with the layout and the rasterizer
//! that draw the finished note.
//!
//! The board is only changed when the typing ends. What others change until
//! then stays, and the person's text is not lost: it becomes a new note if its
//! own is gone or closed to them.

use crate::{Area, BoardSource};
use egui::{
    Color32, CursorIcon, Galley, Id, Key, Modifiers, Pos2, Sense, Shape as Painted, Stroke,
    TextBuffer, TextFormat,
    epaint::text::{CharIndex, cursor::CCursor},
    pos2,
    text::{CCursorRange, LayoutJob},
    text_edit::TextEditState,
    vec2,
};
use refdesk_core::{Change, Edit, Item, Pt, Rect, Shape, View, inside, rotate};
use refdesk_text::{Layout, from_layout, note_bounds, source_layout, to_layout, words_ink};
use std::{
    any::TypeId,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    sync::Arc,
};

/// The most bytes a note holds.
const LONGEST: usize = 8192;
/// The frame around the note: its width and distance in points.
const FRAME: f64 = 2.;
const GAP: f64 = 4.;
/// How near the edge of the board area the caret may come before it moves.
const MARGIN: f32 = 12.;

/// What is typed, kept within what a note may hold.
struct Typed(String);

impl TextBuffer for Typed {
    fn is_mutable(&self) -> bool {
        true
    }
    fn as_str(&self) -> &str {
        &self.0
    }
    fn insert_text(&mut self, text: &str, at: CharIndex) -> usize {
        let mut room = LONGEST.saturating_sub(self.0.len());
        let fits: String = text
            .chars()
            .filter(|&c| c != '\r' && c != '\0')
            .take_while(|c| {
                let fits = c.len_utf8() <= room;
                room = room.saturating_sub(c.len_utf8());
                fits
            })
            .collect();
        let at = self.byte_index_from_char_index(at).0;
        self.0.insert_str(at, &fits);
        fits.chars().count()
    }
    fn delete_char_range(&mut self, range: Range<CharIndex>) {
        let [from, to] = [range.start, range.end].map(|c| self.byte_index_from_char_index(c).0);
        self.0.replace_range(from..to, "");
    }
    fn type_id(&self) -> TypeId {
        TypeId::of::<Self>()
    }
}

/// What is being typed, for a shell to keep in case the program does not live to
/// see the end of it.
#[derive(Clone, Debug)]
pub struct Draft {
    /// The note with the words typed so far; id 0 for one not on the board yet.
    pub note: Item,
    /// The words the person started from.
    pub before: String,
}

impl Draft {
    /// The words typed so far.
    pub fn text(&self) -> &str {
        words(&self.note)
    }

    /// Put the words back on the board, as one undo step: in their note, if that
    /// still reads as when the typing began, or else in a new one, so that nothing
    /// newer is lost. False when the board has them already, or none were typed.
    pub fn put_back(mut self, source: &mut dyn BoardSource) -> bool {
        let text = self.text().to_owned();
        if text.trim().is_empty() || text == self.before {
            return false;
        }
        let items = source.items();
        let here = items
            .iter()
            .find(|i| i.id == self.note.id && matches!(i.shape, Shape::Note { .. }));
        if here.is_some_and(|i| words(i) == text) {
            return false;
        }
        if here.is_none_or(|i| words(i) != self.before || i.locked || i.hidden) {
            self.note.id = 0;
            if let Some(here) = here.filter(|i| !i.hidden) {
                // Below what is there now, and not over it.
                let [x, y, _, h] = here.outline();
                (self.note.bounds[0], self.note.bounds[1]) = (x, y + h + here.size);
            }
            // The typing ended, and the draft was only not taken away in time.
            let place = fitted(&self.note, &text).corners()[0];
            let same = |i: &Item| {
                let at = i.corners()[0];
                words(i) == text && (0..2).all(|n| (at[n] - place[n]).abs() < 1e-6)
            };
            if items.iter().any(same) {
                return false;
            }
        }
        let mut editor = NoteEditor::new(self.note);
        editor.original = self.before;
        editor.save(source)
    }
}

/// How the person ended the typing with the keyboard.
pub(crate) enum End {
    Save,
    Cancel,
}

pub(crate) struct NoteEditor {
    /// The note as last seen on the board; id 0 for one that is not on it yet.
    note: Item,
    text: Typed,
    /// The words the person started from, to tell whether they changed any.
    original: String,
    /// Set until the field has been given its caret and a fresh undo history.
    fresh: bool,
    /// An input method is composing: Esc is its own.
    composing: bool,
    /// The note's picture and what it was drawn from.
    picture: Option<(u64, egui::TextureHandle)>,
}

pub(crate) fn field() -> Id {
    Id::unique("note_editor")
}

fn words(item: &Item) -> &str {
    match &item.shape {
        Shape::Note { text, .. } => text,
        _ => "",
    }
}

fn layout_of(note: &Item, text: &str) -> Arc<Layout> {
    let width = refdesk_text::wrap_width(note.bounds[2], note.size);
    source_layout(text, width)
}

/// `note` with these words, in the box it has once they are saved. Its top left
/// corner stays where it is, also when it is turned.
fn fitted(note: &Item, text: &str) -> Item {
    let mut out = note.clone();
    let Shape::Note {
        text: words,
        min_height,
    } = &mut out.shape
    else {
        return out;
    };
    text.clone_into(words);
    let [x, y, w, _] = note.bounds;
    let bounds = note_bounds([x, y], text, note.size, Some(w), *min_height);
    resize(&mut out, bounds);
    out
}

/// Give `item` another box, keeping its top left corner in place.
fn resize(item: &mut Item, bounds: Rect) {
    let anchor = item.corners()[0];
    item.bounds = bounds;
    let now = item.corners()[0];
    item.bounds[0] += anchor[0] - now[0];
    item.bounds[1] += anchor[1] - now[1];
}

/// The corners of a note's box, `pad` points outside it.
fn corners(item: &Item, area: Area, view: View, pad: f64) -> [Pos2; 4] {
    let pad = pad / area.zoom(view);
    let [x, y, w, h] = item.bounds;
    let mut wide = item.clone();
    wide.bounds = [x - pad, y - pad, w + 2. * pad, h + 2. * pad];
    wide.corners().map(|p| area.at(view, p))
}

impl NoteEditor {
    pub fn new(note: Item) -> Self {
        // Letters of other scripts need the system's fonts; look for them now.
        refdesk_text::preload_system_fonts();
        let original = words(&note).to_owned();
        Self {
            note,
            text: Typed(original.clone()),
            original,
            fresh: true,
            composing: false,
            picture: None,
        }
    }

    /// The id of the note being typed, 0 for a new one.
    pub fn id(&self) -> u64 {
        self.note.id
    }

    pub fn draft(&self) -> Draft {
        let mut note = self.note.clone();
        if let Shape::Note { text, .. } = &mut note.shape {
            text.clone_from(&self.text.0);
        }
        Draft {
            note,
            before: self.original.clone(),
        }
    }

    /// Take in what others did to the note. Until the person types, their
    /// words are shown too; after that the person's stay.
    pub fn follow(&mut self, items: &[Item]) {
        let Some(item) = items.iter().find(|i| i.id == self.note.id) else {
            return;
        };
        if !matches!(item.shape, Shape::Note { .. }) || self.note == *item {
            return;
        }
        if self.text.0 == self.original {
            words(item).clone_into(&mut self.original);
            self.text.0.clone_from(&self.original);
        }
        self.note = item.clone();
    }

    /// The note as it is shown: as saved, but never too short for the text as
    /// typed, which markup can make longer.
    fn shown(&self) -> Item {
        let mut item = fitted(&self.note, &self.text.0);
        let typed = layout_of(&self.note, &self.text.0).h;
        let typed = (f64::from(typed) / 20. + 1.6) * item.size;
        let [x, y, w, h] = item.bounds;
        if typed > h {
            resize(&mut item, [x, y, w, typed]);
        }
        item
    }

    /// Whether a point of the screen is on the note, so that a press there
    /// does not end the typing.
    pub fn covers(&self, area: Area, view: View, p: Pos2) -> bool {
        let item = self.shown();
        let at = rotate(area.world(view, p), item.center(), -item.rot);
        area.rect.contains(p) && inside(item.bounds, at, (GAP + FRAME) / area.zoom(view))
    }

    /// Put what was typed on the board, as one undo step. False when the board
    /// did not take it, and the typing goes on.
    pub fn save(&self, source: &mut dyn BoardSource) -> bool {
        let text = &self.text.0;
        let items = source.items();
        let here = items.iter().find(|i| i.id == self.note.id);
        let id = here.map(|i| i.id);
        let open = here.filter(|i| !i.locked && !i.hidden);
        // As in GTK, an emptied note keeps its words and a new one is dropped.
        let unchanged = *text == self.original;
        if text.trim().is_empty() || (unchanged && id.is_some()) {
            source.select(id.as_slice(), false);
            return true;
        }
        if let Some(item) = open {
            let id = item.id;
            let change = Change::Text {
                text: text.clone(),
                bounds: fitted(item, text).bounds,
            };
            source.apply(Edit::Change(vec![(id, change)]));
            source.select(&[id], false);
            return source
                .items()
                .iter()
                .any(|i| i.id == id && words(i) == text);
        }
        let mut note = fitted(&self.note, text);
        (note.group, note.locked, note.hidden) = (None, false, false);
        let newest = items.iter().map(|i| i.id).max().unwrap_or(0);
        source.apply(Edit::Add(vec![note]));
        let added = source.items().iter().find(|i| i.id > newest).map(|i| i.id);
        source.select(added.as_slice(), false);
        added.is_some()
    }

    /// Feed this frame's keys, input method and pointer to the field, and move
    /// the view if typing took the caret out of sight.
    pub fn input(
        &mut self,
        ui: &mut egui::Ui,
        source: &mut dyn BoardSource,
        area: Area,
    ) -> Option<End> {
        let id = field();
        if std::mem::take(&mut self.fresh) {
            let mut state = TextEditState::default();
            let end = CCursor::new(self.text.0.chars().count());
            state.cursor.set_char_range(Some(CCursorRange::one(end)));
            state.store(ui.ctx(), id);
        }
        // Also after a press, which takes the focus from a field that is not
        // under the pointer.
        if !ui.memory(|m| m.has_focus(id)) {
            ui.memory_mut(|m| m.request_focus(id));
        }
        for event in ui.input(|i| i.events.clone()) {
            match event {
                egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                    self.composing = !text.is_empty();
                }
                egui::Event::Ime(egui::ImeEvent::Commit(_)) => self.composing = false,
                _ => {}
            }
        }
        let composing = self.composing;
        let (save, cancel) = ui.input_mut(|i| {
            // Tab does not leave the note, nor type into it.
            i.consume_key(Modifiers::NONE, Key::Tab);
            (
                i.consume_key(Modifiers::COMMAND, Key::Enter),
                !composing && i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });

        let view = source.view();
        let item = self.shown();
        let around = egui::Rect::from_points(&corners(&item, area, view, GAP));
        self.pointer(ui, &item, around.intersect(area.rect), area, view);

        let before = self.caret(ui.ctx());
        let typed = self.text.0.clone();
        let note = &self.note;
        let mut layouter =
            |ui: &egui::Ui, text: &dyn TextBuffer, _: f32| rows(ui, note, text.as_str());
        let mut unseen = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("note_field")
                .max_rect(around),
        );
        unseen.set_clip_rect(egui::Rect::NOTHING);
        egui::TextEdit::multiline(&mut self.text)
            .id(id)
            .layouter(&mut layouter)
            .event_filter(egui::EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            })
            .show(&mut unseen);
        self.keep_off_the_wrap(ui.ctx());
        // For screen readers, which see the field and not the drawing.
        ui.ctx()
            .accesskit_node_builder(id, |node| node.set_label("Note text"));

        if typed != self.text.0 || before != self.caret(ui.ctx()) {
            self.reveal(ui.ctx(), source, area);
        }
        if save {
            Some(End::Save)
        } else {
            cancel.then_some(End::Cancel)
        }
    }

    /// Clicks and drags on the note place the caret and select, also on a
    /// turned one, which the field itself could not do.
    fn pointer(
        &mut self,
        ui: &mut egui::Ui,
        item: &Item,
        rect: egui::Rect,
        area: Area,
        view: View,
    ) {
        let response = ui.interact(rect, field().with("area"), Sense::click_and_drag());
        // Only for the pointer: a screen reader has the field.
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_hidden());
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
        let Some(pos) = response.interact_pointer_pos() else {
            return;
        };
        if !ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released()) {
            return;
        }
        let text = &self.text.0;
        let layout = layout_of(item, text);
        let [x, y] = to_layout(item, area.world(view, pos));
        let at = layout.hit([x, y]);
        let line = layout.lines.iter().rfind(|l| f64::from(l.y) <= y);
        let cursor = CCursor {
            index: CharIndex(text[..at].chars().count()),
            prefer_next_row: line.is_none_or(|l| l.source.start == at),
        };
        let galley = rows(ui, item, text);
        let mut state = TextEditState::load(ui.ctx(), field()).unwrap_or_default();
        let dragged = response.dragged();
        if state
            .cursor
            .pointer_interaction(ui, &response, cursor, &galley, dragged)
        {
            // A click ends what an input method was composing.
            if ui.input(|i| i.pointer.any_pressed()) {
                self.composing = false;
                ui.memory_mut(|m| m.interrupt_ime());
            }
            state.store(ui.ctx(), field());
        }
    }

    fn selected(&self, ctx: &egui::Context) -> Option<CCursorRange> {
        TextEditState::load(ctx, field())?.cursor.char_range()
    }

    /// The byte at a character of the text.
    fn byte(&self, c: CCursor) -> usize {
        let text = &self.text.0;
        text.char_indices()
            .nth(c.index.0)
            .map_or(text.len(), |(at, _)| at)
    }

    /// The space a line wraps at hangs past its end, and after it is the next
    /// line: End stays before it.
    fn keep_off_the_wrap(&self, ctx: &egui::Context) {
        let Some(mut state) = TextEditState::load(ctx, field()) else {
            return;
        };
        let Some(range) = state.cursor.char_range() else {
            return;
        };
        let layout = layout_of(&self.note, &self.text.0);
        let back = |mut c: CCursor| {
            let at = self.byte(c);
            if !c.prefer_next_row
                && self.text.0[..at].ends_with(' ')
                && layout.lines.iter().any(|l| l.source.start == at)
            {
                c.index = CharIndex(c.index.0 - 1);
                c.prefer_next_row = true;
            }
            c
        };
        let mut moved = range;
        (moved.primary, moved.secondary) = (back(range.primary), back(range.secondary));
        if (moved.primary, moved.secondary) != (range.primary, range.secondary) {
            state.cursor.set_char_range(Some(moved));
            state.store(ctx, field());
        }
    }

    /// The caret in the note's layout: its top and bottom.
    fn caret(&self, ctx: &egui::Context) -> Option<[Pt; 2]> {
        let cursor = self.selected(ctx)?.primary;
        let at = self.byte(cursor);
        let layout = layout_of(&self.note, &self.text.0);
        let [mut x, mut y, _, h] = layout.caret(at);
        // At the end of a wrapped line, not the start of the next.
        if !cursor.prefer_next_row
            && !self.text.0[..at].ends_with('\n')
            && let Some(n) = layout.lines.iter().position(|l| l.source.start == at)
            && let Some(line) = n.checked_sub(1).map(|n| &layout.lines[n])
        {
            x = f64::from(if line.rtl { line.x } else { line.x + line.w });
            y = line.y.into();
        }
        Some([[x, y], [x, y + h]])
    }

    /// Move the view so that the caret is on screen.
    fn reveal(&self, ctx: &egui::Context, source: &mut dyn BoardSource, area: Area) {
        let Some(caret) = self.caret(ctx) else {
            return;
        };
        let item = self.shown();
        let mut view = source.view();
        let [a, b] = caret.map(|p| area.at(view, from_layout(&item, p)));
        let caret = egui::Rect::from_two_pos(a, b);
        let room = area.rect.shrink(MARGIN);
        let past =
            |low: f32, high: f32, from: f32, to: f32| (high - to).max(0.) + (low - from).min(0.);
        let by = [
            past(caret.left(), caret.right(), room.left(), room.right()),
            past(caret.top(), caret.bottom(), room.top(), room.bottom()),
        ];
        if by != [0., 0.] {
            view.center[0] += f64::from(by[0]) / area.zoom(view);
            view.center[1] += f64::from(by[1]) / area.zoom(view);
            source.set_view(view);
        }
    }

    /// Draw the note with what is typed, its frame, the selection and the
    /// caret, and tell the input method where the caret is.
    pub fn paint(&mut self, ui: &egui::Ui, area: Area, view: View, mark: Color32) {
        let item = self.shown();
        let painter = ui.painter_at(area.rect);
        self.paint_note(ui.ctx(), &painter, &item, area, view);
        painter.add(Painted::closed_line(
            corners(&item, area, view, GAP).to_vec(),
            Stroke::new(FRAME as f32, mark),
        ));
        let at = |p: Pt| area.at(view, from_layout(&item, p));
        if let Some(range) = self.selected(ui.ctx()) {
            let [from, to] = range.sorted_cursors().map(|c| self.byte(c));
            let layout = layout_of(&item, &self.text.0);
            for [x, y, w, h] in layout.selection(from..to) {
                let [right, bottom] = [x + w, y + h];
                if self.composing {
                    // What an input method is composing is underlined.
                    let ink = Color32::from_hex(words_ink(&item)).unwrap_or(Color32::BLACK);
                    let under = [at([x, bottom]), at([right, bottom])];
                    painter.line_segment(under, Stroke::new(1., ink));
                } else {
                    painter.add(Painted::convex_polygon(
                        vec![
                            at([x, y]),
                            at([right, y]),
                            at([right, bottom]),
                            at([x, bottom]),
                        ],
                        Color32::from_rgba_unmultiplied(0x39, 0x5e, 0xa0, 110),
                        Stroke::NONE,
                    ));
                }
            }
        }
        if let Some(caret) = self.caret(ui.ctx()) {
            let line = caret.map(at);
            let ink = Color32::from_hex(words_ink(&item)).unwrap_or(Color32::BLACK);
            painter.line_segment(line, Stroke::new(1.5, ink));
            ui.ctx().output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput {
                    purpose: egui::IMEPurpose::Normal,
                    rect: egui::Rect::from_points(&corners(&item, area, view, 0.)),
                    cursor_rect: egui::Rect::from_two_pos(line[0], line[1]),
                    should_interrupt_composition: false,
                });
            });
        }
    }

    /// The paper and letters: the part in sight, a picture pixel to a screen
    /// pixel, so that any note at any zoom is sharp and cheap to draw.
    fn paint_note(
        &mut self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        item: &Item,
        area: Area,
        view: View,
    ) {
        let [x, y, w, h] = item.bounds;
        let center = item.center();
        let seen = [
            area.rect.left_top(),
            area.rect.right_top(),
            area.rect.right_bottom(),
            area.rect.left_bottom(),
        ]
        .map(|p| rotate(area.world(view, p), center, -item.rot));
        let low = |n: usize| seen.iter().map(|p| p[n]).fold(f64::MAX, f64::min);
        let high = |n: usize| seen.iter().map(|p| p[n]).fold(f64::MIN, f64::max);
        let scale = area.zoom(view) * f64::from(ctx.pixels_per_point());
        // Start on a whole screen pixel, so that upright letters stay sharp.
        let origin = area.at(view, [x, y]);
        let origin = [origin.x, origin.y].map(|v| f64::from(v * ctx.pixels_per_point()));
        // A clear pixel around the paper smooths the edges of a turned note.
        let edge = 1. / scale;
        let start = |n: usize, from: f64| {
            let px = origin[n] + (low(n) - from).max(-edge) * scale;
            (px.floor() - origin[n]) / scale
        };
        let (left, top) = (start(0, x), start(1, y));
        let most = ctx.input(|i| i.max_texture_side).min(4096) as f64;
        let pixels = |from: f64, to: f64| ((to - from) * scale).ceil().min(most);
        let (pw, ph) = (
            pixels(left, (high(0) - x).min(w + edge)),
            pixels(top, (high(1) - y).min(h + edge)),
        );
        if pw < 1. || ph < 1. {
            return;
        }
        let region = [left, top, pw / scale, ph / scale];
        let mut key = DefaultHasher::new();
        (&self.text.0, &item.color, item.plain).hash(&mut key);
        for v in [w, h, item.size, scale].into_iter().chain(region) {
            v.to_bits().hash(&mut key);
        }
        let key = key.finish();
        if self.picture.as_ref().is_none_or(|p| p.0 != key) {
            let Ok(image) = refdesk_render::note_source(item, scale, region) else {
                return;
            };
            let size = [image.width() as usize, image.height() as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
            let options = egui::TextureOptions::LINEAR;
            match &mut self.picture {
                Some((of, texture)) => {
                    texture.set(image, options);
                    *of = key;
                }
                None => self.picture = Some((key, ctx.load_texture("note_editor", image, options))),
            }
        }
        let Some((_, texture)) = &self.picture else {
            return;
        };
        let [right, bottom] = [left + region[2], top + region[3]];
        let mut mesh = egui::Mesh::with_texture(texture.id());
        for (p, uv) in [
            ([left, top], pos2(0., 0.)),
            ([right, top], pos2(1., 0.)),
            ([right, bottom], pos2(1., 1.)),
            ([left, bottom], pos2(0., 1.)),
        ] {
            let world = rotate([x + p[0], y + p[1]], center, item.rot);
            mesh.vertices.push(egui::epaint::Vertex {
                pos: area.at(view, world),
                uv,
                color: Color32::WHITE,
            });
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3]);
        painter.add(Painted::mesh(mesh));
    }
}

/// The rows of the note's layout as an egui galley, which is all `TextEdit`
/// knows of where text is. Nothing of it is painted.
fn rows(ui: &egui::Ui, note: &Item, text: &str) -> Arc<Galley> {
    let layout = layout_of(note, text);
    let format = TextFormat {
        color: Color32::TRANSPARENT,
        ..TextFormat::default()
    };
    // egui's own row and letter, to be copied: their types have private parts.
    let sample =
        ui.fonts_mut(|f| f.layout_job(LayoutJob::single_section("x".into(), format.clone())));
    let mut galley = (*sample).clone();
    galley.rows.clear();
    // Where the row before ended. Every letter has to be in exactly one row,
    // also where mixed directions put a wrapped line's first byte out of order.
    let mut start = 0;
    for (n, line) in layout.lines.iter().enumerate() {
        let next = layout.lines.get(n + 1);
        let wraps = next.is_some_and(|l| l.row == line.row);
        if n > 0 && layout.lines[n - 1].row != line.row {
            start = line.source.start;
        }
        let end = match next {
            Some(next) if wraps => next.source.start,
            _ => line.source.end,
        };
        let end = end.max(start);
        // A right-to-left line is mirrored: egui takes letters to go rightwards.
        let across = |x: f32| if line.rtl { layout.width - x } else { x };
        let mut starts: Vec<(usize, f32)> = line
            .glyphs
            .iter()
            .map(|g| {
                let leading = if g.rtl { g.x + g.advance } else { g.x };
                (g.source.start, across(leading))
            })
            .collect();
        starts.sort_by_key(|s| s.0);
        let first = across(if line.rtl { line.x + line.w } else { line.x });
        let last = line
            .glyphs
            .iter()
            .map(|g| across(if line.rtl { g.x } else { g.x + g.advance }))
            .fold(first, f32::max);
        let chars = &text[start..end];
        let xs: Vec<f32> = chars
            .char_indices()
            .map(|(at, _)| {
                let at = start + at;
                let n = starts.partition_point(|s| s.0 <= at);
                n.checked_sub(1).map_or(first, |n| starts[n].1)
            })
            .chain([last])
            .collect();
        let mut row = (*sample.rows[0].row).clone();
        let letter = row.glyphs[0];
        row.glyphs = chars
            .chars()
            .zip(xs.windows(2))
            .map(|(chr, x)| {
                let mut glyph = letter;
                glyph.chr = chr;
                glyph.pos = pos2(x[0], 0.);
                glyph.advance_width = (x[1] - x[0]).max(0.);
                (glyph.line_height, glyph.font_ascent) = (line.h, 0.);
                glyph
            })
            .collect();
        row.size = vec2(last, line.h);
        row.visuals = Default::default();
        let mut placed = sample.rows[0].clone();
        placed.pos = pos2(0., line.y);
        placed.row = Arc::new(row);
        placed.ends_with_newline = next.is_some() && !wraps;
        galley.rows.push(placed);
        start = end;
    }
    galley.rect = egui::Rect::from_min_size(Pos2::ZERO, vec2(layout.width, layout.h));
    galley.job = Arc::new(LayoutJob::single_section(text.to_owned(), format));
    Arc::new(galley)
}
