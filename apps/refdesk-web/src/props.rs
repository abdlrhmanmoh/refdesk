//! The bar below the board: color, size, opacity and a note's paper of what the
//! tool in use draws, as in the desktop's window, or else what can be done. It is
//! always there, or the board would jump when another tool is taken.

use crate::icons::{BUTTON, Icon, IconButton, swatch};
use egui::{Button, Label, Popup, PopupCloseBehavior, RichText, Slider, Ui, vec2};
use refdesk_ui::{BoardWidget, Tool, ToolState};
use std::ops::RangeInclusive;

/// The desktop's, in `ui/props.rs`.
const INKS: [(&str, &str); 6] = [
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

pub fn bar(ui: &mut Ui, widget: &mut BoardWidget) {
    let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(vec2(8., 4.));
    egui::Panel::bottom("props").frame(frame).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(2., 2.);
        ui.horizontal(|ui| {
            ui.set_height(BUTTON);
            let draws = matches!(
                widget.tools.tool(),
                Tool::Pen | Tool::Arrow | Tool::Rect | Tool::Ellipse | Tool::Note
            );
            if draws && !widget.editing() {
                properties(ui, &mut widget.tools);
            } else {
                let hint = match ui.ctx().os().is_mac() {
                    true => hint(widget).replace("Ctrl", "Cmd"),
                    false => hint(widget).into(),
                };
                ui.add(Label::new(RichText::new(hint).size(13.)).truncate());
            }
        });
    });
}

fn hint(widget: &BoardWidget) -> &'static str {
    match widget.tools.tool() {
        _ if widget.editing() => "Ctrl+Enter saves · Esc cancels",
        _ if widget.crop_waits() => "Click a picture to crop",
        Tool::Crop => "Drag the edges · Enter to crop · Esc to cancel",
        Tool::Eraser => "Rub out lines · Arrows and rectangles go whole",
        Tool::Picker => "Click to pick the original color",
        _ => "Space + drag to pan · Scroll to zoom",
    }
}

fn properties(ui: &mut Ui, tools: &mut ToolState) {
    for (color, name) in INKS {
        if swatch(ui, color, name, tools.color == color).clicked() {
            tools.color = color.into();
        }
    }
    let note = tools.tool() == Tool::Note;
    let (size, range) = match note {
        true => (&mut tools.letters, LETTERS),
        false => (&mut tools.weight, LINES),
    };
    value(ui, "Size", " px", size, range);
    let mut percent = (tools.opacity * 100.).round();
    if value(ui, "Opacity", "%", &mut percent, OPACITY) {
        tools.opacity = percent / 100.;
    }
    if note {
        let paper = IconButton {
            icon: Icon::Paper,
            name: "Background",
            keys: "",
            chosen: Some(!tools.plain),
        };
        if ui.add(paper).clicked() {
            tools.plain = !tools.plain;
        }
    }
}

/// A value that opens a slider, and whether it was changed with it.
fn value(ui: &mut Ui, name: &str, unit: &str, value: &mut f64, range: RangeInclusive<f64>) -> bool {
    let shown = format!("{value}{unit}");
    let button = ui.add_sized([54., 28.], Button::new(&shown));
    button.widget_info(|| {
        let name = format!("{name}: {shown}");
        egui::WidgetInfo::labeled(egui::Role::Button, true, name)
    });
    let button = button.on_hover_text(name);
    let popup = Popup::menu(&button).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let slid = popup.show(|ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = 180.;
            let label = ui.label(name);
            let slider = Slider::new(value, range)
                .logarithmic(name == "Size")
                .step_by(1.)
                .show_value(false);
            ui.add(slider).labelled_by(label.id).changed()
        })
    });
    slid.is_some_and(|s| s.inner.inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryBoard;
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_ui::Command;

    fn harness(width: f32, tool: Tool) -> Harness<'static, BoardWidget> {
        let mut widget = BoardWidget::new();
        widget.command(&mut MemoryBoard::new(), Command::Tool(tool));
        let mut h = Harness::builder()
            .with_size(vec2(width, 400.))
            .build_ui_state(bar, widget);
        h.run();
        h
    }

    #[test]
    fn a_tool_draws_with_what_is_chosen() {
        let mut h = harness(360., Tool::Note);
        for name in INKS.map(|i| i.1).into_iter().chain(["Background"]) {
            let rect = h.get_by_label(name).rect();
            assert!(
                rect.left() >= 0. && rect.right() <= 360.,
                "{name}: {rect:?}"
            );
        }
        h.get_by_label("Mint").click();
        h.get_by_label("Background").click();
        h.run();
        assert_eq!(h.state().tools.color, "#8ae0b4");
        assert!(h.state().tools.plain);

        h.get_by_label("Size: 18 px").click();
        h.run();
        let slider = h.get_by_role(egui::accesskit::Role::Slider).rect();
        h.hover_at(slider.center());
        h.drag_at(slider.center());
        h.run();
        h.drop_at(slider.center());
        h.run();
        let tools = &h.state().tools;
        assert!(
            tools.letters > 25. && tools.letters < 50.,
            "{}",
            tools.letters
        );
        assert_eq!((tools.weight, tools.opacity), (3., 1.));
    }

    #[test]
    fn the_board_stays_put_whatever_the_tool_and_crop_says_what_it_waits_for() {
        let top = |tool: Command| {
            let mut widget = BoardWidget::new();
            widget.command(&mut MemoryBoard::new(), tool);
            let show = |ui: &mut Ui, (widget, top): &mut (BoardWidget, f32)| {
                bar(ui, widget);
                *top = ui.available_rect_before_wrap().bottom();
            };
            let mut h = Harness::builder()
                .with_size(vec2(360., 400.))
                .build_ui_state(show, (widget, 0.));
            h.run();
            let waits = h.query_by_label("Click a picture to crop").is_some();
            assert_eq!(waits, tool == Command::Crop);
            h.state().1
        };
        let pen = top(Command::Tool(Tool::Pen));
        for tool in [
            Command::Tool(Tool::Note),
            Command::Tool(Tool::Select),
            Command::Crop,
        ] {
            assert_eq!(top(tool), pen, "{tool:?}");
        }
    }
}
