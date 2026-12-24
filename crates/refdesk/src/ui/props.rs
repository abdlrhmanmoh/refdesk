//! The properties at the lower left: color, size, opacity and a note's paper, of
//! what the tool in use draws next or of what is selected.

use super::actions::common;
use super::icons::{Icon, IconButton, SWATCH, swatch};
use super::{BoardApp, lock};
use egui::{Button, Color32, Popup, PopupCloseBehavior, Slider, Ui};
use refdesk_core::{CORAL, Item, Shape};
use refdesk_engine::board::Board;
use refdesk_ui::Tool;
use std::ops::RangeInclusive;

pub const INKS: [(&str, &str); 6] = [
    ("#ff855e", "Coral"),
    ("#ffe4a1", "Butter"),
    ("#8ae0b4", "Mint"),
    ("#89bfff", "Sky"),
    ("#c9a2ff", "Violet"),
    ("#f4f4f1", "White"),
];

/// Of lines and of letters, in points on the screen.
const LINES: RangeInclusive<f64> = 1.0..=60.0;
const LETTERS: RangeInclusive<f64> = 8.0..=160.0;
/// In percent. Nothing can be made to vanish.
const OPACITY: RangeInclusive<f64> = 5.0..=100.0;

/// The widths of the parts, with the space after each.
const COLORS: f32 = 6. * (SWATCH + 2.);
const COLOR: f32 = 34.;
const VALUE: f32 = 58.;
const PAPER: f32 = 30.;
/// The word that tells the opacity from the zoom, where there is room for it.
const WORD: f32 = 46.;
/// All of them, so that the bar is laid out alike for every tool.
pub(super) const ALL: f32 = COLORS + FEW + WORD;
/// Without the colors to choose at once.
pub(super) const FEW: f32 = COLOR + 2. * VALUE + PAPER;

/// What there is to change. A value is `None` where the selected items differ.
struct Props {
    color: Option<Option<String>>,
    size: Option<Option<f64>>,
    /// The size is that of letters.
    letters: bool,
    opacity: Option<f64>,
    plain: Option<Option<bool>>,
}

/// A value that was chosen.
enum Change {
    Color(String),
    /// In points on the screen.
    Size(f64),
    Opacity(f64),
    Plain(bool),
}

/// Notes and what is drawn: the rest has colors of its own.
fn is_inked(item: &Item) -> bool {
    !item.is_media()
}
fn is_note(item: &Item) -> bool {
    matches!(item.shape, Shape::Note { .. })
}

impl Props {
    fn of(board: &Board) -> Self {
        let at = board.chosen();
        let items = || at.iter().map(|&n| &board.doc.items[n]);
        let inked = || items().filter(|i| is_inked(i));
        let notes = inked().filter(|i| is_note(i)).count();
        // Letters and lines are not measured alike.
        let sized = notes == 0 || notes == inked().count();
        let zoom = board.doc.view.zoom;
        let some = inked().next().is_some();
        Self {
            color: some.then(|| common(inked().map(|i| &i.color)).cloned()),
            size: (some && sized).then(|| common(inked().map(|i| (i.size * zoom).round()))),
            letters: notes > 0,
            opacity: common(items().map(|i| (i.opacity * 100.).round())),
            plain: (notes > 0).then(|| common(inked().filter(|i| is_note(i)).map(|i| i.plain))),
        }
    }
}

impl Change {
    fn make(&self, item: &mut Item, zoom: f64) {
        match self {
            Self::Color(color) if is_inked(item) => item.color.clone_from(color),
            Self::Size(size) if is_note(item) => {
                // With its box, so that its lines stay as they are.
                let corner = item.corners()[0];
                item.scale_about(corner, size / zoom / item.size);
            }
            Self::Size(size) if is_inked(item) => item.size = size / zoom,
            Self::Opacity(opacity) => item.opacity = *opacity,
            Self::Plain(plain) if is_note(item) => item.plain = *plain,
            _ => {}
        }
    }
}

impl BoardApp {
    /// Whether the tool in use draws something that has these properties.
    pub(super) fn draws(&self) -> bool {
        !self.widget.editing()
            && matches!(
                self.widget.tools.tool(),
                Tool::Pen | Tool::Arrow | Tool::Rect | Tool::Ellipse | Tool::Note
            )
    }

    /// Whether something is selected that has properties to change.
    pub(super) fn has_properties(&self) -> bool {
        self.widget.tools.tool() == Tool::Select
            && !self.widget.editing()
            && !lock(&self.board).chosen().is_empty()
    }

    fn props(&self) -> Option<Props> {
        let tools = &self.widget.tools;
        if self.draws() {
            let note = tools.tool() == Tool::Note;
            return Some(Props {
                color: Some(Some(tools.color.clone())),
                size: Some(Some(if note { tools.letters } else { tools.weight })),
                letters: note,
                opacity: Some((tools.opacity * 100.).round()),
                plain: note.then_some(Some(tools.plain)),
            });
        }
        self.has_properties().then(|| Props::of(&lock(&self.board)))
    }

    /// As many of the properties as there is room for.
    pub(super) fn properties(&mut self, ui: &mut Ui, room: f32) {
        self.end_change(ui.ctx());
        let Some(props) = self.props() else {
            return;
        };
        let mut chosen = None;
        let plain = if props.plain.is_some() { PAPER } else { 0. };
        let size = if props.size.is_some() { VALUE } else { 0. };
        let values = size + VALUE + plain;
        if let Some(color) = &props.color {
            if room >= COLORS + COLOR + values {
                colors(ui, color.as_deref(), &mut chosen);
            }
            if room >= COLOR + values {
                other_color(ui, color.as_deref(), &mut chosen);
            }
        }
        if let Some(size) = props.size
            && room >= values
        {
            let range = if props.letters { LETTERS } else { LINES };
            if let Some(size) = value(ui, "Size", " px", size, range, false) {
                chosen = Some(Change::Size(size));
            }
        }
        let colors = if props.color.is_some() {
            COLORS + COLOR
        } else {
            0.
        };
        let word = room >= colors + values + WORD;
        if room >= VALUE
            && let Some(opacity) = value(ui, "Opacity", "%", props.opacity, OPACITY, word)
        {
            chosen = Some(Change::Opacity(opacity / 100.));
        }
        if let Some(plain) = props.plain
            && room >= values
        {
            let paper = IconButton::new(Icon::Paper, "Background", "");
            if ui.add(paper.chosen(plain == Some(false))).clicked() {
                chosen = Some(Change::Plain(plain == Some(false)));
            }
        }
        if let Some(change) = chosen {
            self.change_property(change);
            self.end_change(ui.ctx());
            // The board and the bar show it in the next frame.
            ui.ctx().request_repaint();
        }
    }

    fn change_property(&mut self, change: Change) {
        if self.draws() {
            let tools = &mut self.widget.tools;
            match change {
                Change::Color(color) => tools.color = color,
                Change::Size(size) if tools.tool() == Tool::Note => tools.letters = size,
                Change::Size(size) => tools.weight = size,
                Change::Opacity(opacity) => tools.opacity = opacity,
                Change::Plain(plain) => tools.plain = plain,
            }
            return;
        }
        let mut board = lock(&self.board);
        let (at, zoom) = (board.chosen(), board.doc.view.zoom);
        if !self.changing && board.is_live() {
            return;
        }
        self.changing = true;
        board.begin();
        let items = board.doc.items_mut();
        for n in at {
            change.make(&mut items[n], zoom);
        }
    }

    /// Everything until the button is released is one undo step.
    fn end_change(&mut self, ctx: &egui::Context) {
        if !self.changing || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        self.changing = false;
        let mut board = lock(&self.board);
        if let Err(e) = board.commit() {
            self.toast.show(format!("{e:#}"));
        }
        self.wake.after_save(&board);
    }
}

fn colors(ui: &mut Ui, current: Option<&str>, chosen: &mut Option<Change>) {
    for (color, name) in INKS {
        if swatch(ui, color, name, current == Some(color)).clicked() {
            *chosen = Some(Change::Color(color.into()));
        }
    }
}

fn other_color(ui: &mut Ui, current: Option<&str>, chosen: &mut Option<Change>) {
    let mut picked = Color32::from_hex(current.unwrap_or(CORAL)).unwrap_or(Color32::WHITE);
    let alpha = egui::color_picker::Alpha::Opaque;
    let other = ui.scope(|ui| {
        ui.spacing_mut().interact_size = egui::vec2(30., 20.);
        egui::color_picker::color_edit_button_srgba(ui, &mut picked, alpha)
    });
    if other.inner.on_hover_text("Another color").changed() {
        let [r, g, b, _] = picked.to_array();
        *chosen = Some(Change::Color(format!("#{r:02x}{g:02x}{b:02x}")));
    }
}

/// A value that opens a slider, and what was chosen with it.
fn value(
    ui: &mut Ui,
    name: &str,
    unit: &str,
    current: Option<f64>,
    range: RangeInclusive<f64>,
    word: bool,
) -> Option<f64> {
    let shown = current.map_or("Mixed".into(), |v| format!("{v}{unit}"));
    let (width, text) = match word {
        true => (VALUE + WORD, format!("{name} {shown}")),
        false => (VALUE, shown.clone()),
    };
    let button = ui.add_sized([width - 4., 28.], Button::new(text));
    let button = button.accessible_name(format!("{name}: {shown}"));
    let button = button.on_hover_text(name);
    // From the middle, if they differ, and from the nearest end where it is out of
    // reach: a slider must not change anything by being shown.
    let mut value = current.unwrap_or(*range.end() / 2.);
    value = value.clamp(*range.start(), *range.end());
    let popup = Popup::menu(&button).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let slid = popup.show(|ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = 180.;
            let label = ui.label(name);
            let slider = Slider::new(&mut value, range)
                .logarithmic(name == "Size")
                .step_by(1.)
                .show_value(false);
            ui.add(slider).labelled_by(label.id).changed()
        })
    });
    slid.is_some_and(|s| s.inner.inner).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::super::menu::tests::Window;
    use super::*;
    use egui::accesskit::Role;
    use egui::{Key, Modifiers, vec2};
    use egui_kittest::kittest::Queryable;

    /// The window of the menu's tests, where 3 is a note, and 5 a line.
    fn window() -> Window {
        Window::with(|items| {
            let shape = Shape::Stroke {
                points: vec![[200., 100.], [280., 100.]],
                pressure: vec![],
            };
            items.push(Item::path(5, shape, "#ff855e", 3.));
        })
    }
    fn shows(w: &Window, name: &str) -> bool {
        w.h.query_by_label(name).is_some()
    }
    /// Take the slider of a value to `part` of its length, bit by bit.
    fn slide(w: &mut Window, value: &str, part: f32, release: bool) {
        w.pick(value);
        let slider = w.h.get_by_role(Role::Slider).rect();
        let at = |part: f32| slider.left_center() + vec2(slider.width() * part, 0.);
        let button = egui::PointerButton::Primary;
        w.h.hover_at(at(0.9));
        w.h.run();
        w.press(at(0.9), button, true);
        w.h.run();
        w.h.hover_at(at((0.9 + part) / 2.));
        w.h.run();
        w.h.hover_at(at(part));
        w.h.run();
        if release {
            w.press(at(part), button, false);
            w.h.run();
            // Its button closes it again.
            let name = value.split(' ').next().unwrap();
            w.h.get_by_label_contains(name).click();
            w.h.run();
        }
    }

    #[test]
    fn a_line_that_is_selected_takes_another_color_and_width() {
        let mut w = window();
        assert!(!shows(&w, "Mint") && !shows(&w, "Opacity: 100%"));
        w.select(&[5]);
        assert!(shows(&w, "Size: 3 px") && !shows(&w, "Background"));
        let after = w.one_step(|w| w.pick("Mint"));
        assert_eq!(after[4].color, "#8ae0b4");
        w.select(&[5]);
        let after = w.one_step(|w| slide(w, "Size: 3 px", 0.5, true));
        assert!(after[4].size > 5. && after[4].size < 12., "{:?}", after[4]);
        assert_eq!(after[4].bounds, [200., 100., 80., 0.]);
        // What is drawn next stays as it was.
        assert_eq!(w.h.state().widget.tools.color, CORAL);
        assert_eq!(w.h.state().widget.tools.weight, 3.);
    }

    #[test]
    fn a_slider_shows_its_effect_at_once_and_is_one_undo_step() {
        let mut w = window();
        w.select(&[2, 3]);
        let revision = w.board(|b| b.doc.revision);
        let after = w.one_step(|w| {
            slide(w, "Opacity: 100%", 0.5, false);
            let now = [w.item(2).opacity, w.item(3).opacity];
            assert!(now[0] > 0.4 && now[0] < 0.6 && now[0] == now[1], "{now:?}");
            assert_eq!(w.board(|b| b.doc.revision), revision, "not yet");
            let at = w.h.ctx.input(|i| i.pointer.latest_pos()).unwrap();
            w.press(at, egui::PointerButton::Primary, false);
            w.h.run();
            w.key(Modifiers::NONE, Key::Escape);
        });
        assert_eq!(after[0].opacity, 1.);
        assert_eq!(after[1].opacity, after[2].opacity);
    }

    #[test]
    fn what_differs_is_mixed_and_a_picture_has_no_color() {
        let mut w = window();
        w.select(&[2]);
        assert!(shows(&w, "Opacity: 100%") && !shows(&w, "Mint"));
        w.select(&[2, 3, 5]);
        // Letters and a line have no size in common.
        assert!(!shows(&w, "Size: Mixed") && shows(&w, "Background"));
        let after = w.one_step(|w| w.pick("Sky"));
        let color = |n: usize| after[n].color.as_str();
        assert_eq!(
            [color(1), color(2), color(4)],
            ["#ffffff", "#89bfff", "#89bfff"]
        );
        w.board(|b| {
            b.change(|items| {
                items[1].opacity = 0.5;
                Ok(())
            })
            .unwrap()
        });
        w.select(&[2, 3]);
        let revision = w.board(|b| b.doc.revision);
        w.pick("Opacity: Mixed");
        w.key(Modifiers::NONE, Key::Escape);
        assert_eq!(w.board(|b| b.doc.revision), revision, "only looked at");
    }

    #[test]
    fn a_note_can_do_without_its_paper_and_grows_with_its_letters() {
        let mut w = window();
        w.select(&[3]);
        let after = w.one_step(|w| w.pick("Background"));
        assert!(after[2].plain && !after[1].plain);
        w.select(&[3]);
        let [x, y, width, height] = after[2].bounds;
        let after = w.one_step(|w| slide(w, "Size: 16 px", 0.7, true));
        let k = after[2].size / 16.;
        assert!(k > 1.5, "{k}");
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} {b}");
        near(after[2].bounds[0], x);
        near(after[2].bounds[1], y);
        near(after[2].bounds[2], width * k);
        near(after[2].bounds[3], height * k);
    }

    #[test]
    fn a_tool_draws_with_its_properties() {
        let mut w = window();
        w.key(Modifiers::NONE, Key::P);
        w.pick("Violet");
        slide(&mut w, "Opacity: 100%", 0.5, true);
        w.drag([-300., 250.], vec2(100., 0.));
        let line = w.board(|b| b.doc.items.last().unwrap().clone());
        assert_eq!(line.color, "#c9a2ff");
        assert!(line.opacity > 0.4 && line.opacity < 0.6);
        w.key(Modifiers::NONE, Key::N);
        assert!(shows(&w, "Size: 18 px"));
        w.pick("Background");
        assert!(w.h.state().widget.tools.plain);
    }

    /// Else the board would jump under the pointer at every click.
    #[test]
    fn selecting_does_not_move_the_board() {
        for width in [360., 500., 660., 800., 1000., 1280.] {
            let mut w = window();
            w.h.set_size(vec2(width, 700.));
            w.select(&[]);
            let board = w.h.state().widget.rect();
            for ids in [&[2][..], &[3], &[5], &[2, 3, 5]] {
                w.select(ids);
                assert_eq!(w.h.state().widget.rect(), board, "{ids:?} at {width}");
                assert!(
                    w.h.query_by_label_contains("Opacity: ").is_some(),
                    "{width}"
                );
            }
        }
    }
}
