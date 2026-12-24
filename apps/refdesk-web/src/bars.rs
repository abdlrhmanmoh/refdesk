//! The bar above the board: its menu, the tools and the zoom, laid out as in the
//! desktop's window.

use crate::icons::{BUTTON, Icon, IconButton};
use crate::memory::MemoryBoard;
use egui::containers::menu::MenuButton;
use egui::{Align, Layout, Rect, RichText, Ui, pos2, vec2};
use refdesk_ui::{BoardSource, Command, Tool, ToolState};

const TOOLS: [(Tool, &str, &str); 9] = [
    (Tool::Select, "Select", "V"),
    (Tool::Hand, "Hand", "H"),
    (Tool::Pen, "Pen", "P"),
    (Tool::Arrow, "Arrow", "A"),
    (Tool::Rect, "Rectangle", "R"),
    (Tool::Note, "Note", "N"),
    (Tool::Eraser, "Eraser", "E"),
    (Tool::Picker, "Color picker", "I"),
    (Tool::Crop, "Crop", "C"),
];

/// Between two buttons, and between the parts of the bar.
const GAP: f32 = 2.;
const APART: f32 = 12.;
/// How wide the zoom is, whatever it says, so that the buttons stay put.
const PERCENT: f32 = 50.;
const MENU: f32 = 130.;
const TOOLS_WIDTH: f32 = 9. * (BUTTON + GAP) - GAP;
const ZOOM_WIDTH: f32 = PERCENT + 3. * (GAP + BUTTON);
/// Narrower than this, the tools have a row of their own.
const ONE_ROW: f32 = TOOLS_WIDTH + 2. * (ZOOM_WIDTH + APART);

/// The bar, and what was asked for with it.
pub fn bar(ui: &mut Ui, board: &MemoryBoard, tools: &ToolState) -> Option<Command> {
    let mut pressed = None;
    let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(vec2(8., 4.));
    egui::Panel::top("bar").frame(frame).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        ui.spacing_mut().interact_size.y = 30.;
        let width = ui.available_width();
        let row = |ui: &mut Ui| {
            let (row, _) = ui.allocate_exact_size(vec2(width, BUTTON), egui::Sense::empty());
            row
        };
        let first = row(ui);
        menu(&mut within(ui, first, first.left()), board, &mut pressed);
        let second = match width < ONE_ROW {
            true => row(ui),
            false => first,
        };
        let from = second.center().x - TOOLS_WIDTH / 2.;
        tool_buttons(&mut within(ui, second, from), tools, &mut pressed);
        let from = first.right() - ZOOM_WIDTH;
        zoom(&mut within(ui, first, from), board, &mut pressed);
    });
    pressed
}

/// Part of a row that has been allocated, from `left` on.
fn within(ui: &mut Ui, row: Rect, left: f32) -> Ui {
    let row = Rect::from_min_max(pos2(left, row.top()), row.max);
    let layout = Layout::left_to_right(Align::Center);
    ui.new_child(egui::UiBuilder::new().max_rect(row).layout(layout))
}

fn menu(ui: &mut Ui, board: &MemoryBoard, pressed: &mut Option<Command>) {
    let name = RichText::new(&board.name).strong();
    // The bar is no place for a long name.
    let arrow = egui::Atom::paint(vec2(16., 16.), |ui, args| {
        let ink = args.fallback_text_color;
        Icon::Open.paint(ui.painter(), args.rect.center(), 16., ink);
    });
    let button = egui::Button::new((name, arrow))
        .truncate()
        .min_size(vec2(0., 30.));
    ui.set_max_width(MENU);
    let (menu, _) = MenuButton::from_button(button).ui(ui, |ui| {
        ui.set_min_width(200.);
        ui.visuals_mut().weak_text_color = Some(ui.visuals().text_color());
        let apple = ui.ctx().os().is_mac();
        let mut entry = |ui: &mut Ui, on, name: &str, keys: &str, command| {
            let keys = match apple {
                true => keys.replace("Ctrl", "Cmd"),
                false => keys.to_owned(),
            };
            let button = egui::Button::new(name).shortcut_text(keys);
            if ui.add_enabled(on, button).clicked() {
                *pressed = Some(command);
            }
        };
        // Browsers keep the desktop's key for a new board to themselves.
        entry(ui, true, "New", "", Command::New);
        entry(ui, true, "Open…", "Ctrl Shift O", Command::Open);
        entry(ui, true, "Save", "Ctrl S", Command::Save);
        ui.separator();
        entry(ui, true, "Add images…", "Ctrl O", Command::AddImages);
        ui.separator();
        entry(ui, board.can_undo(), "Undo", "Ctrl Z", Command::Undo);
        entry(ui, board.can_redo(), "Redo", "Ctrl Shift Z", Command::Redo);
        ui.separator();
        ui.label(RichText::new(concat!("Version ", env!("CARGO_PKG_VERSION"))).size(12.));
    });
    menu.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Board menu"));
}

fn tool_buttons(ui: &mut Ui, tools: &ToolState, pressed: &mut Option<Command>) {
    for (of, name, keys) in TOOLS {
        let (shown, name) = match (of, tools.rect_or_ellipse()) {
            (Tool::Rect, Tool::Ellipse) => (Tool::Ellipse, "Circle"),
            _ => (of, name),
        };
        let button = IconButton {
            icon: Icon::Tool(shown),
            name,
            keys,
            chosen: Some(tools.tool() == shown),
        };
        if ui.add(button).clicked() {
            *pressed = Some(match of {
                Tool::Crop => Command::Crop,
                _ => Command::Tool(of),
            });
        }
    }
}

fn zoom(ui: &mut Ui, board: &MemoryBoard, pressed: &mut Option<Command>) {
    let mut button = |ui: &mut Ui, icon, name, keys, command| {
        let button = IconButton {
            icon,
            name,
            keys,
            chosen: None,
        };
        if ui.add(button).clicked() {
            *pressed = Some(command);
        }
    };
    button(ui, Icon::Minus, "Zoom out", "−", Command::ZoomOut);
    let zoom = board.view().zoom * 100.;
    let zoom = match zoom < 1. {
        true => format!("{zoom:.1}%"),
        false => format!("{zoom:.0}%"),
    };
    let shown = egui::Button::new(RichText::new(zoom).size(13.)).frame(false);
    let shown = ui.add_sized([PERCENT, 30.], shown);
    let actual = shown.on_hover_text("Zoom to 100%   1").clicked();
    button(ui, Icon::Plus, "Zoom in", "+", Command::ZoomIn);
    button(ui, Icon::Fit, "Frame all", "F", Command::Fit);
    if actual {
        *pressed = Some(Command::Actual);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_core::{Edit, Item, Shape};

    fn harness(width: f32) -> Harness<'static, (MemoryBoard, ToolState, Vec<Command>)> {
        let mut board = MemoryBoard::new();
        board.name = "A board with a name that is much too long for a bar".into();
        let shape = Item::new(0, Shape::Rect, [0., 0., 10., 10.], "#ffffff", 1.);
        board.apply(Edit::Add(vec![shape]));
        let state = (board, ToolState::default(), vec![]);
        Harness::builder()
            .with_size(vec2(width, 400.))
            .build_ui_state(
                |ui, (board, tools, pressed)| pressed.extend(bar(ui, board, tools)),
                state,
            )
    }

    #[test]
    fn everything_is_there_has_a_name_and_does_not_overlap_at_any_width() {
        for width in [360., 500., 700., 1200.] {
            let mut h = harness(width);
            h.run();
            let names = TOOLS.map(|t| t.1);
            let others = ["Board menu", "Zoom out", "100%", "Zoom in", "Frame all"];
            let rects: Vec<Rect> = (names.iter().chain(&others))
                .map(|name| h.get_by_label(name).rect())
                .collect();
            for (n, rect) in rects.iter().enumerate() {
                let inside = rect.left() >= 0. && rect.right() <= width;
                assert!(inside, "{n} at {width}: {rect:?}");
                let apart = |other: &Rect| !other.shrink(0.5).intersects(*rect);
                assert!(rects[..n].iter().all(apart), "{n} at {width}: {rect:?}");
            }
        }
    }

    #[test]
    fn the_menu_and_the_buttons_ask_for_what_they_say() {
        let mut h = harness(900.);
        h.run();
        for (name, command) in [
            ("Pen", Command::Tool(Tool::Pen)),
            ("Crop", Command::Crop),
            ("100%", Command::Actual),
        ] {
            h.get_by_label(name).click();
            h.run();
            assert_eq!(h.state_mut().2.pop(), Some(command), "{name}");
        }
        for (name, command) in [
            ("New", Command::New),
            ("Open…", Command::Open),
            ("Save", Command::Save),
            ("Add images…", Command::AddImages),
            ("Undo", Command::Undo),
        ] {
            h.get_by_label("Board menu").click();
            h.run();
            h.get_by_label_contains(name).click();
            h.run();
            assert_eq!(h.state_mut().2.pop(), Some(command), "{name}");
        }
    }
}
