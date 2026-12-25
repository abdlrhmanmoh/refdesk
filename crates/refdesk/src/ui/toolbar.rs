//! The bars around the board, laid out as in the GTK editor: the board and the
//! tools above, what is going on and the view below. Where they get narrow they
//! leave out what the board menu has too, and then take a row more.

use super::icons::{BUTTON, Icon, IconButton, LEAST, logo};
use super::{
    Asked, BoardApp, Pick, dialog, lock, name_of, pin, props, scrolled, slideshow, width_for,
};
use crate::company::{items, whom};
use crate::theme::{self, Look};
use egui::accesskit::{HasPopup, Role};
use egui::containers::menu::MenuButton;
use egui::{Align, Layout, RichText, Ui};
use refdesk_core::Shape;
use refdesk_engine::{board::Board, platform};
use refdesk_ui::{Command, Tool};
use std::time::Duration;

/// What an AI reads, so it is only there with them.
const COMMENT: Tool = Tool::Comment;
const TOOLS: [(Tool, &str, &str); 10] = [
    (Tool::Select, "Select", "V"),
    (Tool::Hand, "Hand", "H"),
    (Tool::Pen, "Pen", "P"),
    (Tool::Arrow, "Arrow", "A"),
    (Tool::Rect, "Rectangle", "R"),
    (Tool::Note, "Note", "N"),
    (COMMENT, "Comment", "/"),
    (Tool::Eraser, "Eraser", "E"),
    (Tool::Picker, "Color picker", "I"),
    (Tool::Crop, "Crop", "C"),
];

const SHORTCUTS: &[(&str, &str)] = &[
    ("Select / pan", "V / H"),
    ("Pen / arrow / note", "P / A / N"),
    ("Rectangle, again for a circle", "R"),
    ("Draw or move straight, or an even shape", "Shift + drag"),
    ("Eraser / color picker", "E / I"),
    ("Select several", "Drag or Shift click"),
    ("Move without snapping", "Ctrl + drag"),
    ("Select all / duplicate", "Ctrl A / Ctrl D"),
    ("Copy / paste items or pictures", "Ctrl C / Ctrl V"),
    ("Undo / redo", "Ctrl Z / Ctrl Shift Z"),
    ("Tidy selection into rows, or everything", "Ctrl P"),
    ("Group / ungroup", "Ctrl G"),
    ("Lock / unlock", "L / right-click"),
    ("Selected images in grayscale", "Alt G"),
    ("Crop image", "C"),
    ("Rotate / mirror / flip image", "T / M / Shift M"),
    ("Send back / bring front", "[ / ]"),
    ("Pan / zoom", "Space + drag / wheel"),
    ("Frame all / selection", "F / Shift F"),
    ("Zoom to 100% / grid / grayscale", "1 / G / Shift G"),
    ("Edit note / look at image and return", "Double-click"),
    ("Open a link in a note", "Ctrl + click"),
    ("Previous / next image", "Page Up / Page Down"),
    ("Return to previous view", "Alt Left"),
    ("Find, save views and sets", "Ctrl F"),
    (
        "Earlier versions of the board",
        "Menu with the board's name",
    ),
    (
        "Slideshow: pause / previous / next / end",
        "Space / Left / Right / Esc",
    ),
    ("Finish note", "Ctrl Enter or click out"),
    ("Hide controls / cancel", "Tab / Esc"),
    ("Size of the controls", "Ctrl + / Ctrl − / Ctrl 0"),
    ("This list", "?"),
];

/// What a dialog has around a list that scrolls by itself, so that its button is
/// always there.
pub(super) const LIST_ROOM: f32 = 140.;

const ADD: &str = "Add images…";
const EDIT: &str = "Edit";
const UNDO_AI: &str = "Undo AI";

/// Around a menu that is as high as the window.
pub(super) const MENU_ROOM: f32 = 60.;

/// Something to read over the board.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Help {
    Shortcuts,
    Assistants,
    Settings,
    About,
}

/// What a button or menu entry asks for, done once the bars are drawn.
enum Press {
    Command(Command),
    Earlier,
    UndoAi,
    Find,
    Slideshow,
    Help,
    OnTop,
    Assistants,
    Settings,
    About,
    /// The selection's menu, below this point.
    Edit(egui::Pos2),
}

/// Between two buttons, and between the parts of a bar.
const GAP: f32 = 2.;
const APART: f32 = 12.;
/// The same where it is narrow.
const NEAR: f32 = 8.;
/// The icon beside the board's name.
const LOGO: f32 = 24.;
/// A line between two groups of buttons.
const LINE: f32 = 13.;
/// How wide the zoom is, whatever it says, so that the buttons around it stay
/// put.
const ZOOM: f32 = 50.;

/// What the bar above has room for.
struct Above {
    name: bool,
    history: bool,
    export: bool,
    words: bool,
    /// How wide the parts to the left and right of the tools are.
    left: f32,
    right: f32,
    /// How wide a tool is, and the menu and adding where they are only pictures.
    tool: f32,
    side: f32,
    /// The rows that the tools have for themselves. None while they are between
    /// the others.
    rows: usize,
}

impl Above {
    /// `all` is how many tools there are, and `name`, `add` and `history` how wide
    /// these are.
    fn new(width: f32, all: usize, name: f32, add: f32, history: f32) -> Self {
        // Leaves out as little as it takes for `middle` to fit between.
        let around = |middle: f32| {
            let mut above = Self {
                name: true,
                history: true,
                export: true,
                words: true,
                left: 0.,
                right: 0.,
                tool: BUTTON,
                side: BUTTON,
                rows: 0,
            };
            let leave: [fn(&mut Self); 5] = [
                |_| {},
                |a| a.export = false,
                |a| a.history = false,
                |a| a.words = false,
                |a| a.name = false,
            ];
            for leave in leave {
                leave(&mut above);
                above.left = if above.name {
                    LOGO + GAP + name
                } else {
                    BUTTON
                };
                above.left += if above.history { history } else { 0. };
                above.right = if above.words { add } else { BUTTON };
                above.right += if above.export { GAP + BUTTON } else { 0. };
                if above.left + middle + above.right <= width {
                    return (above, true);
                }
            }
            (above, false)
        };
        let (mut above, fits) = around(width_of_buttons(all, BUTTON) + 2. * APART);
        if fits {
            return above;
        }
        // Only pictures are left, which can all be narrower.
        let room = width - 2. * NEAR - width_of_buttons(all, 0.);
        let button = (room / (all as f32 + 2.)).floor();
        if button >= LEAST {
            let button = button.min(BUTTON);
            (above.tool, above.side) = (button, button);
            (above.left, above.right) = (button, button);
            return above;
        }
        (above, _) = around(APART);
        above.rows = all.div_ceil(((width + GAP) / (LEAST + GAP)).max(1.) as usize);
        let each = all.div_ceil(above.rows) as f32;
        above.tool = ((width + GAP) / each - GAP).floor().min(BUTTON);
        above
    }
}

/// The same bar above and below, so that the board is in the middle of the window
/// however large they are.
fn bar(ui: &mut Ui, panel: egui::Panel, contents: impl FnOnce(&mut Ui)) {
    let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::vec2(8., 4.));
    panel.frame(frame).show(ui, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
        ui.spacing_mut().interact_size.y = 30.;
        contents(ui);
    });
}

/// The width of a button with these words.
fn width_of(ui: &Ui, words: &str) -> f32 {
    let font = egui::TextStyle::Body;
    let words = egui::WidgetText::from(words);
    let words = words.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, font);
    (words.size().x + 2. * ui.spacing().button_padding.x).ceil()
}

/// The width of `n` buttons beside each other.
fn width_of_buttons(n: usize, button: f32) -> f32 {
    n as f32 * (button + GAP) - GAP
}

/// Part of a row that has been allocated, from `left` on.
fn within(ui: &mut Ui, row: egui::Rect, left: f32) -> Ui {
    let row = egui::Rect::from_min_max(egui::pos2(left, row.top()), row.max);
    let layout = Layout::left_to_right(Align::Center);
    ui.new_child(egui::UiBuilder::new().max_rect(row).layout(layout))
}

fn line(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(LINE, 20.), egui::Sense::empty());
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter().vline(rect.center().x, rect.y_range(), stroke);
}

fn help_button(ui: &mut Ui, width: f32, press: &mut Option<Press>) {
    let button = IconButton::new(Icon::Help, "Keyboard shortcuts", "?").width(width);
    if ui.add(button).clicked() {
        *press = Some(Press::Help);
    }
}

impl BoardApp {
    pub(super) fn toolbar(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let mut press = None;
        bar(ui, egui::Panel::top("toolbar"), |ui| {
            part(ui, Role::Toolbar, "Tools");
            let width = ui.available_width();
            let [name, add] = [&self.menu_name(), ADD].map(|words| width_of(ui, words));
            let undo_ai = match lock(&self.board).can_undo_ai() {
                true => GAP + width_of(ui, UNDO_AI),
                false => 0.,
            };
            let history = LINE + width_of_buttons(2, BUTTON) + 2. * GAP + undo_ai;
            let ai = self.ai();
            let tools = TOOLS.into_iter().filter(|t| ai || t.0 != COMMENT);
            let tools: Vec<_> = tools.collect();
            let above = Above::new(width, tools.len(), name, add, history);

            let size = egui::vec2(width, BUTTON);
            let (row, _) = ui.allocate_exact_size(size, egui::Sense::empty());
            let left = &mut within(ui, row, row.left());
            self.board_menu(left, frame, &above, &mut press);
            if above.history {
                line(left);
                self.history_buttons(left, &mut press);
            }
            if above.rows == 0 {
                let middle = width_of_buttons(tools.len(), above.tool);
                // The true middle of the window, or as near to it as there is room.
                let from = (row.center().x - middle / 2.)
                    .min(row.right() - above.right - NEAR - middle)
                    .max(row.left() + above.left + NEAR);
                self.tools(&mut within(ui, row, from), &tools, above.tool, &mut press);
            } else {
                for tools in tools.chunks(tools.len().div_ceil(above.rows)) {
                    let (row, _) = ui.allocate_exact_size(size, egui::Sense::empty());
                    let from = row.center().x - width_of_buttons(tools.len(), above.tool) / 2.;
                    self.tools(&mut within(ui, row, from), tools, above.tool, &mut press);
                }
            }
            let right = &mut within(ui, row, row.right() - above.right);
            self.adding_buttons(right, &above, &mut press);
        });
        self.press(ui.ctx(), press);
    }

    fn tools(
        &self,
        ui: &mut Ui,
        tools: &[(Tool, &'static str, &'static str)],
        width: f32,
        press: &mut Option<Press>,
    ) {
        let tool = self.widget.tools.tool();
        for &(of, name, keys) in tools {
            let (shown, name) = match (of, self.widget.tools.rect_or_ellipse()) {
                (Tool::Rect, Tool::Ellipse) => (Tool::Ellipse, "Circle"),
                _ => (of, name),
            };
            let button = IconButton::new(Icon::Tool(shown), name, keys).width(width);
            if ui.add(button.chosen(tool == shown)).clicked() {
                *press = Some(Press::Command(match of {
                    Tool::Crop => Command::Crop,
                    _ => Command::Tool(of),
                }));
            }
        }
    }

    fn adding_buttons(&self, ui: &mut Ui, above: &Above, press: &mut Option<Press>) {
        let free = self.dialog.is_none() && self.leaving.is_none();
        if above.export {
            let export = IconButton::new(Icon::Export, "Export PNG", "Ctrl E");
            let can = free && !self.files.exporting();
            if ui.add_enabled(can, export).clicked() {
                *press = Some(Press::Command(Command::Export));
            }
        }
        let add = match above.words {
            true => {
                let hint = platform::keys("Add images   Ctrl O");
                let add = ui.add_enabled(free, egui::Button::new(ADD));
                add.on_hover_text(hint)
            }
            false => {
                let add = IconButton::new(Icon::Add, ADD, "Ctrl O");
                ui.add_enabled(free, add.width(above.side))
            }
        };
        if add.clicked() {
            *press = Some(Press::Command(Command::AddImages));
        }
    }

    fn history_buttons(&mut self, ui: &mut Ui, press: &mut Option<Press>) {
        let board = lock(&self.board);
        let (undo, redo, ai) = (board.can_undo(), board.can_redo(), board.can_undo_ai());
        drop(board);
        let button = IconButton::new(Icon::Undo, "Undo", "Ctrl Z");
        if ui.add_enabled(undo, button).clicked() {
            *press = Some(Press::Command(Command::Undo));
        }
        let button = IconButton::new(Icon::Redo, "Redo", "Ctrl Shift Z");
        if ui.add_enabled(redo, button).clicked() {
            *press = Some(Press::Command(Command::Redo));
        }
        if ai {
            let hint = self.last_change();
            if ui.button(UNDO_AI).on_hover_text(hint).clicked() {
                *press = Some(Press::UndoAi);
            }
        }
    }

    /// What the button of the board menu says. The spaces are the room for the
    /// mark beside it.
    fn menu_name(&self) -> String {
        let name = name_of(&lock(&self.board).root);
        let name = name.strip_suffix(".refdesk").unwrap_or(&name);
        match name.chars().count() {
            0..=24 => format!("{name}      "),
            _ => format!("{}…      ", name.chars().take(23).collect::<String>()),
        }
    }

    /// What "Undo AI" would take back.
    fn last_change(&self) -> String {
        let board = lock(&self.board);
        let id = board.last_ai().map(str::to_owned);
        let step = id.as_ref().and_then(|id| board.last_step(id));
        drop(board);
        if let Some(what) = step.and_then(|step| self.company.change(step)) {
            return format!("Take back: {what}");
        }
        let name = id.and_then(|id| self.company.name(&id));
        let name = whom(name.as_deref().unwrap_or_default());
        format!("Take back the last change by {name}")
    }

    /// Everything the window can do with the board as a whole.
    fn board_menu(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        above: &Above,
        press: &mut Option<Press>,
    ) {
        let board = lock(&self.board);
        let name = name_of(&board.root);
        let (undo, redo, ai) = (board.can_undo(), board.can_redo(), board.can_undo_ai());
        let versions = board.earlier().is_some();
        drop(board);
        let name = name.strip_suffix(".refdesk").unwrap_or(&name);
        let assistants = self.ai();
        let free = self.dialog.is_none() && self.leaving.is_none();
        let other = free && self.opening.is_none();
        if above.name {
            logo(ui, LOGO);
        }
        let button = match above.name {
            true => egui::Button::new(RichText::new(self.menu_name()).strong()),
            false => egui::Button::new("").min_size(egui::vec2(above.side, 30.)),
        };
        let (menu, shown) = MenuButton::from_button(button).ui(ui, |ui| {
            ui.set_min_width(width_for(ui.ctx(), 230.));
            legible_keys(ui);
            scrolled(ui, MENU_ROOM, |ui| {
                let mut entry = |ui: &mut Ui, on, name: &str, keys: &str, what| {
                    let button = egui::Button::new(name).shortcut_text(platform::keys(keys));
                    if ui.add_enabled(on, button).clicked() {
                        *press = Some(what);
                    }
                };
                for (on, name, keys, command) in [
                    (other, "New…", "Ctrl Shift N", Command::New),
                    (other, "Open…", "Ctrl Shift O", Command::Open),
                    (true, "Save", "Ctrl S", Command::Save),
                    (free, "Save as…", "Ctrl Shift S", Command::SaveAs),
                ] {
                    entry(ui, on, name, keys, Press::Command(command));
                }
                entry(
                    ui,
                    free && versions,
                    "Earlier versions…",
                    "",
                    Press::Earlier,
                );
                ui.separator();
                for (on, name, keys, command) in [
                    (free, "Add images…", "Ctrl O", Command::AddImages),
                    (free, "Add folder…", "Ctrl I", Command::AddFolder),
                    (
                        free && !self.files.exporting(),
                        "Export PNG…",
                        "Ctrl E",
                        Command::Export,
                    ),
                ] {
                    entry(ui, on, name, keys, Press::Command(command));
                }
                ui.separator();
                for (on, name, keys, command) in [
                    (undo, "Undo", "Ctrl Z", Command::Undo),
                    (redo, "Redo", "Ctrl Shift Z", Command::Redo),
                    (true, "Select all", "Ctrl A", Command::SelectAll),
                ] {
                    entry(ui, on, name, keys, Press::Command(command));
                }
                // Also with AIs switched off, as that may be just why.
                if assistants || ai {
                    entry(ui, ai, "Undo the AI's last change", "", Press::UndoAi);
                }
                entry(ui, true, "Find…", "Ctrl F", Press::Find);
                if slideshow::possible(&lock(&self.board)) {
                    entry(ui, true, "Slideshow…", "", Press::Slideshow);
                }
                ui.separator();
                // Read once each time the menu opens, as the desktop can change it.
                let state = *self
                    .on_top
                    .seen
                    .get_or_insert_with(|| pin::state(frame, self.on_top.wanted));
                // Not there where the desktop does not leave it to us.
                if let Some(on) = state {
                    let state = if on { "On" } else { "Off" };
                    entry(ui, true, "Always on top", state, Press::OnTop);
                }
                if assistants {
                    entry(ui, true, "AI assistants…", "", Press::Assistants);
                }
                entry(ui, true, "Settings…", "", Press::Settings);
                entry(ui, true, "Keyboard shortcuts", "?", Press::Help);
                entry(ui, true, "About Refdesk", "", Press::About);
            });
        });
        if shown.is_none() {
            self.on_top.seen = None;
        }
        let ink = ui.style().interact(&menu).fg_stroke.color;
        let (icon, at, side) = match above.name {
            true => (
                Icon::Open,
                menu.rect.right_center() - egui::vec2(14., 0.),
                16.,
            ),
            false => (Icon::Menu, menu.rect.center(), 24.),
        };
        icon.paint(ui.painter(), at, side, ink);
        // The board's name does not say that there is a menu.
        ui.ctx().accesskit_node_builder(menu.id, |node| {
            node.set_label("Board menu");
            node.set_description(name);
            node.set_has_popup(HasPopup::Menu);
            node.set_expanded(shown.is_some());
        });
    }

    fn press(&mut self, ctx: &egui::Context, press: Option<Press>) {
        match press {
            None => return,
            Some(Press::Command(command)) => self.command(command),
            Some(Press::UndoAi) => {
                self.widget.end_crop();
                if let Err(e) = lock(&self.board).undo_ai() {
                    self.error = Some(format!("{e:#}"));
                }
            }
            Some(Press::Earlier) => self.list_versions(),
            Some(Press::Find) => self.find(),
            Some(Press::Slideshow) => self.ask_slideshow(),
            Some(Press::Help) => self.help = Some(Help::Shortcuts),
            Some(Press::Assistants) => self.help = Some(Help::Assistants),
            Some(Press::Settings) => self.help = Some(Help::Settings),
            Some(Press::About) => self.help = Some(Help::About),
            Some(Press::OnTop) => {
                use egui::viewport::WindowLevel;
                let on = self.on_top.seen.take().flatten() == Some(true);
                self.on_top.wanted = !on;
                let level = match on {
                    true => WindowLevel::Normal,
                    false => WindowLevel::AlwaysOnTop,
                };
                ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
                self.on_top.check = Some(ctx.input(|i| i.time) + 0.5);
            }
            Some(Press::Edit(at)) => {
                if !lock(&self.board).selection.is_empty() {
                    self.menu.show_at(at);
                    self.widget.tools.set_tool(Tool::Select);
                }
            }
        }
        // Part of the window has been drawn as it was.
        ctx.request_repaint();
    }

    /// Say so if the desktop ignored the wish to be on top.
    pub(super) fn check_on_top(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(at) = self.on_top.check else {
            return;
        };
        let now = ctx.input(|i| i.time);
        if now < at {
            ctx.request_repaint_after(Duration::from_secs_f64(at - now));
            return;
        }
        self.on_top.check = None;
        if pin::state(frame, self.on_top.wanted) != Some(self.on_top.wanted) {
            self.toast.show("Your desktop does not allow this");
            ctx.request_repaint();
        }
    }

    pub(super) fn status_bar(&mut self, ui: &mut Ui) {
        let mut press = None;
        bar(ui, egui::Panel::bottom("status"), |ui| {
            part(ui, Role::Status, "Status");
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            let width = ui.available_width();
            let size = egui::vec2(width, BUTTON);
            let row = |ui: &mut Ui| ui.allocate_exact_size(size, egui::Sense::empty()).0;
            let inks = self.draws();
            let seeing = |b: f32| width_of(ui, EDIT) + 2. * (GAP + b);
            let zoom = |b: f32| ZOOM + 3. * (GAP + b);
            let help = |b: f32| 2. * GAP + LINE + b;
            let all = |b: f32| seeing(b) + 2. * GAP + LINE + zoom(b) + help(b);
            // To the left are the inks and who is there, or else a button and words
            // that can go.
            let lamp = if self.shows_who(width) { 48. } else { 0. };
            let left = |b: f32| {
                if inks {
                    props::ALL + lamp + APART
                } else {
                    b + lamp + NEAR
                }
            };
            let mut button = BUTTON;
            while button > LEAST && left(button) + all(button) > width {
                button -= 1.;
            }
            let together = left(button) + all(button) <= width;
            let whole = all(button) <= width;
            let [all, seeing] = [all(button), seeing(button)];
            let help = zoom(button) + help(button) <= width;

            // Those that are not together with the others come above them.
            if inks && !together {
                ui.horizontal_wrapped(|ui| self.properties(ui, f32::INFINITY));
            }
            let first = row(ui);
            let two = if inks { !whole } else { !together };
            // What is selected takes the place of the zoom where there is no more:
            // another row would move the board under the pointer.
            let zoomed = two || width - all >= button + NEAR + props::FEW || !self.has_properties();
            let from = match two || !zoomed {
                true => first.right() - seeing,
                false => (first.right() - all).max(first.left()),
            };
            if !inks || together {
                let mut status = within(ui, first, first.left());
                let room = first.with_max_x((from - NEAR).max(first.left()));
                status.set_max_width(room.width());
                // Work in progress says more than there may be room for.
                status.shrink_clip_rect(room);
                self.status(&mut status, button, width);
            }
            let mut buttons = within(ui, first, from);
            self.seeing_buttons(&mut buttons, button, &mut press);
            if !zoomed {
                return;
            }
            if two {
                let second = row(ui);
                buttons = within(ui, second, second.left());
            } else {
                line(&mut buttons);
            }
            self.zoom_buttons(&mut buttons, button, &mut press);
            // The board menu has it too.
            if help {
                line(&mut buttons);
                help_button(&mut buttons, button, &mut press);
            }
        });
        self.press(ui.ctx(), press);
    }

    /// The menu of the selection, and how the board is seen.
    fn seeing_buttons(&self, ui: &mut Ui, width: f32, press: &mut Option<Press>) {
        let cropping = self.widget.tools.tool() == Tool::Crop;
        let edit = ui.add_enabled(!cropping, egui::Button::new(EDIT));
        let at = edit.rect.left_top();
        if edit.on_hover_text("Edit the selection").clicked() {
            // The menu keeps itself on the screen.
            *press = Some(Press::Edit(at));
        }
        for (icon, name, keys, on, command) in [
            (
                Icon::Gray,
                "Grayscale",
                "Shift G",
                self.widget.gray,
                Command::Gray,
            ),
            (Icon::Grid, "Grid", "G", self.widget.grid, Command::Grid),
        ] {
            let button = IconButton::new(icon, name, keys).width(width);
            if ui.add(button.chosen(on)).clicked() {
                *press = Some(Press::Command(command));
            }
        }
    }

    fn zoom_buttons(&self, ui: &mut Ui, width: f32, press: &mut Option<Press>) {
        let mut button = |ui: &mut Ui, icon, name, keys, command| {
            let button = IconButton::new(icon, name, keys).width(width);
            if ui.add(button).clicked() {
                *press = Some(Press::Command(command));
            }
        };
        button(ui, Icon::Minus, "Zoom out", "−", Command::ZoomOut);
        let zoom = lock(&self.board).doc.view.zoom * 100.;
        let zoom = match zoom < 1. {
            true => format!("{zoom:.1}%"),
            false => format!("{zoom:.0}%"),
        };
        let shown = egui::Button::new(RichText::new(zoom).size(13.)).frame(false);
        let shown = ui.add_sized([ZOOM, 30.], shown);
        let actual = shown.on_hover_text("Zoom to 100%   1").clicked();
        button(ui, Icon::Plus, "Zoom in", "+", Command::ZoomIn);
        button(ui, Icon::Fit, "Frame all", "F", Command::Fit);
        if actual {
            *press = Some(Press::Command(Command::Actual));
        }
    }

    fn shows_who(&self, width: f32) -> bool {
        width >= 420. && self.ai()
    }

    /// The inks of a tool that draws, or else what is going on, and which AI is
    /// there.
    fn status(&mut self, ui: &mut Ui, button: f32, width: f32) {
        let mut find = false;
        let compact = width < 900.;
        if self.draws() {
            self.properties(ui, props::ALL);
        } else {
            let search = IconButton::new(Icon::Find, "Find", "Ctrl F");
            find = ui.add(search.width(button)).clicked();
            if self.slow_to_load(ui.ctx()) {
                ui.add(egui::Spinner::new().size(14.))
                    .on_hover_text("Loading pictures…");
            }
            self.properties(ui, ui.available_width());
            let line = self.status_line();
            // Leaves room for who is there.
            let room = ui.available_width() - if compact { 52. } else { 270. };
            if room > 40. {
                ui.add_space(4.);
                let text = egui::Label::new(RichText::new(line).size(13.)).truncate();
                ui.scope(|ui| {
                    ui.set_max_width(room);
                    ui.add(text);
                });
            }
        }
        self.busy(ui);
        // The board menu has it too.
        if self.shows_who(width) {
            ui.add_space(NEAR);
            self.who_is_there(ui, compact);
        }
        if find {
            self.find();
        }
    }

    /// Whether pictures have been on their way for longer than a blink.
    fn slow_to_load(&mut self, ctx: &egui::Context) -> bool {
        if !self.widget.loading() {
            self.loading_since = None;
            return false;
        }
        let now = ctx.input(|i| i.time);
        now - *self.loading_since.get_or_insert(now) >= 0.25
    }

    /// What can be done now, or what is selected.
    fn status_line(&self) -> String {
        if self.widget.editing() {
            return platform::keys("Ctrl+Enter saves · Esc cancels");
        }
        match self.widget.tools.tool() {
            _ if self.widget.crop_waits() => return "Click a picture to crop".into(),
            Tool::Crop => return "Drag the edges · Enter to crop · Esc to cancel".into(),
            Tool::Eraser => return "Rub out lines · Arrows and rectangles go whole".into(),
            Tool::Picker => return "Click to pick the original color".into(),
            Tool::Comment => return "Click what it is about · Esc to cancel".into(),
            _ => {}
        }
        let board = lock(&self.board);
        match (
            &board.selection[..],
            board.doc.items.len() - board.doc.unknown_items(),
        ) {
            (_, 0) => "Space + drag to pan · Scroll to zoom".into(),
            ([], n) => items(n),
            (&[id], _) => picture_line(&board, id).unwrap_or_else(|| "1 selected".into()),
            (several, _) => format!("{} selected", several.len()),
        }
    }

    /// Nothing on the board yet: say how to begin.
    pub(super) fn welcome(&self, ui: &Ui) {
        if self.hidden || self.widget.busy() || self.widget.editing() {
            return;
        }
        if !lock(&self.board).doc.items.is_empty() {
            return;
        }
        let center = self.widget.rect().center();
        let hint = platform::keys("Paste with Ctrl+V, or press P to sketch");
        for (y, text, size) in [
            (-14., "Drop images, PDFs or a board here", 22.),
            (18., &hint, 14.),
        ] {
            ui.painter().text(
                center + egui::vec2(0., y),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(size),
                self.widget.colors.pale,
            );
        }
    }

    /// `?` opens the list of shortcuts.
    pub(super) fn help_key(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.key_pressed(egui::Key::Questionmark)) {
            self.help = Some(Help::Shortcuts);
        }
    }

    pub(super) fn help_dialog(&mut self, ctx: &egui::Context) {
        let Some(help) = self.help else {
            return;
        };
        let name = match help {
            Help::Shortcuts => "Keyboard shortcuts",
            Help::Assistants => "AI assistants",
            Help::Settings => "Settings",
            Help::About => "About Refdesk",
        };
        let shown = dialog("help", name).show(ctx, |ui| {
            let mut close = false;
            match help {
                Help::Shortcuts => {
                    ui.heading(name);
                    ui.add_space(8.);
                    let ai = [
                        ("Pin a comment, here", "/"),
                        ("Show or hide the comments", "J"),
                    ];
                    let ai = ai.into_iter().filter(|_| self.ai());
                    let keys = SHORTCUTS.iter().copied().chain(ai);
                    scrolled(ui, LIST_ROOM, |ui| shortcuts(ui, keys));
                }
                Help::Assistants => {
                    ui.heading(name);
                    ui.add_space(8.);
                    scrolled(ui, LIST_ROOM, |ui| self.assistants(ui));
                }
                Help::Settings => {
                    ui.heading(name);
                    self.settings(ui);
                }
                Help::About => self.about(ui),
            }
            ui.add_space(8.);
            close |= ui.button("Close").clicked();
            close
        });
        if shown.inner || shown.should_close() {
            self.help = None;
            self.connect.closed();
            ctx.request_repaint();
        }
    }

    fn about(&mut self, ui: &mut Ui) {
        ui.set_width(width_for(ui.ctx(), 260.));
        ui.horizontal(|ui| {
            logo(ui, 48.);
            ui.add_space(8.);
            ui.vertical(|ui| {
                ui.heading("Refdesk");
                ui.label(format!("Version {}", crate::VERSION));
            });
        });
        ui.add_space(8.);
        let page = "https://github.com/abdlrhmanmoh/refdesk";
        if ui.link("Website").on_hover_text(page).clicked() {
            self.open_link(page.into());
        }
        ui.weak("Free and open source, MIT license");
    }

    /// What the dialog with the settings shows.
    fn settings(&mut self, ui: &mut Ui) {
        ui.set_width(width_for(ui.ctx(), 380.));
        ui.spacing_mut().interact_size.y = 28.;
        ui.add_space(8.);
        let wide = (ui.available_width() - 64.).max(0.);
        let rows = egui::Grid::new("settings").num_columns(2);
        rows.spacing([24., 10.]).show(ui, |ui| {
            let label = ui.label("Colors");
            let choice = egui::ComboBox::from_id_salt("colors")
                .selected_text(self.look.name())
                .width(wide)
                .truncate()
                .height(400_f32.min(ui.ctx().content_rect().height() - 40.))
                // To look at one after the other.
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            let choice = choice.show_ui(ui, |ui| {
                let sets = theme::SETS.iter().map(|c| c.name);
                for name in [Look::SYSTEM].into_iter().chain(sets) {
                    let chosen = self.look.name() == name;
                    if ui.selectable_label(chosen, name).clicked() {
                        self.look = self.look.named(name);
                        // The bars have been drawn already.
                        ui.ctx().request_repaint();
                    }
                }
            });
            choice.response.labelled_by(label.id);
            ui.end_row();
            let label = ui.label("Size");
            let choice = egui::ComboBox::from_id_salt("size")
                .selected_text(format!("{}%", self.look.size))
                .width(wide)
                .truncate();
            let choice = choice.show_ui(ui, |ui| {
                for size in theme::SIZES {
                    ui.selectable_value(&mut self.look.size, size, format!("{size}%"));
                }
            });
            choice.response.labelled_by(label.id);
            ui.end_row();
            if self.ai() {
                let label = ui.label("Comments");
                let side = self.look.pane.side;
                let choice = egui::ComboBox::from_id_salt("pane")
                    .selected_text(side.name())
                    .width(wide)
                    .truncate();
                let choice = choice.show_ui(ui, |ui| {
                    for side in theme::Side::ALL {
                        let chosen = &mut self.look.pane.side;
                        if ui.selectable_value(chosen, side, side.name()).clicked() {
                            // The pane has been drawn already.
                            ui.ctx().request_repaint();
                        }
                    }
                });
                choice.response.labelled_by(label.id);
                ui.end_row();
            }
        });
        ui.add_space(8.);
        self.ai_switch(ui);
        ui.weak("AI apps on this computer can then see and edit your board, and add files to it.");
        if self.ai() && ui.button("Connect an AI…").clicked() {
            self.help = Some(Help::Assistants);
        }
    }

    /// What `command` asks the person for, if it is about files.
    pub(super) fn wanted(&self, command: Command) -> Option<(Asked, Pick)> {
        let storage = || lock(&self.board).storage.clone();
        let selection = || lock(&self.board).selection.clone();
        Some(match command {
            Command::New => (Asked::New, Pick::New),
            Command::Open => (Asked::Open, Pick::Board),
            Command::SaveAs => (Asked::SaveAs(storage()), Pick::SaveAs(self.near("refdesk"))),
            Command::AddImages => (Asked::Add(storage()), Pick::Files),
            Command::AddFolder => (Asked::Add(storage()), Pick::Folder),
            Command::Export if !self.files.exporting() => (
                Asked::Export(storage(), None),
                Pick::Export(self.near("png")),
            ),
            Command::ExportSelection if !self.files.exporting() => (
                Asked::Export(storage(), Some(selection())),
                Pick::Selection(self.near("png")),
            ),
            _ => return None,
        })
    }
}

fn shortcuts<'a>(ui: &mut Ui, all: impl Iterator<Item = (&'a str, &'a str)>) {
    let width = width_for(ui.ctx(), 490.);
    let gap = if width < 300. { 12. } else { 32. };
    let width = (width - gap).max(0.);
    let grid = egui::Grid::new("shortcuts").num_columns(2);
    grid.spacing([gap, 6.]).show(ui, |ui| {
        let cell = |ui: &mut Ui, part: f32, text: RichText| {
            ui.vertical(|ui| {
                ui.set_max_width(width * part);
                ui.add(egui::Label::new(text).wrap());
            });
        };
        for (name, keys) in all {
            cell(ui, 0.55, name.into());
            cell(ui, 0.45, RichText::new(platform::keys(keys)).weak());
            ui.end_row();
        }
    });
}

/// In a menu the keys are also read on the entry under the pointer, where weak
/// text would be too faint.
pub(super) fn legible_keys(ui: &mut Ui) {
    ui.visuals_mut().weak_text_color = Some(ui.visuals().text_color());
}

/// Tell screen readers what a part of the window is.
fn part(ui: &Ui, role: Role, name: &str) {
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(role);
        node.set_label(name);
    });
}

/// Where a picture came from and its size.
fn picture_line(board: &Board, id: u64) -> Option<String> {
    let Shape::Image(picture) = &board.get(id)?.shape else {
        return None;
    };
    let from = picture.source.as_ref().unwrap_or(&picture.name);
    Some(match picture.pixels {
        Some([w, h]) => format!("{from} · {w} × {h} px"),
        None => from.clone(),
    })
}

/// Always on top, as far as we know.
#[derive(Default)]
pub(super) struct OnTop {
    /// What was asked for last.
    wanted: bool,
    /// What the desktop said when the menu was opened.
    seen: Option<Option<bool>>,
    /// When to look whether the desktop did it, in egui's time.
    check: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::super::jobs::Task;
    use super::super::looks::sized;
    use super::super::tests::{SETTLES, board};
    use super::*;
    use egui::{Key, Modifiers, vec2};
    use egui_kittest::{Harness, kittest::NodeT, kittest::Queryable};

    type Window = Harness<'static, BoardApp>;

    /// The folder comes first, so that it goes last: the server waits for its
    /// socket when the window closes.
    fn window(width: f32) -> (tempfile::TempDir, Window) {
        let (board, dir) = board();
        let socket = dir.path().join("live.sock");
        let mut h = Harness::builder()
            .with_size(vec2(width, 700.))
            .with_max_steps(SETTLES)
            .build_eframe(|_| BoardApp::with_socket(board, &socket));
        h.run();
        (dir, h)
    }

    fn shows(h: &Window, part: &str) -> bool {
        h.query_all_by_label_contains(part).next().is_some()
    }

    fn click(h: &mut Window, name: &str) {
        h.get_by_label(name).click();
        h.run();
    }

    fn pick(h: &mut Window, entry: &str) {
        click(h, "Board menu");
        h.get_by_label_contains(entry).click();
        h.run();
    }

    #[test]
    fn no_button_is_out_of_reach_or_on_another_at_any_width() {
        let widths = [360., 500., 620., 749., 750., 999., 1000., 1280., 1920.];
        for (width, size) in widths
            .into_iter()
            .flat_map(|width| [80, 100, 125, 200].map(|size| (width, size)))
        {
            let (_dir, mut h) = window(width);
            sized(&mut h, size, vec2(width, 700.));
            for (tool, undo_ai) in [
                (Tool::Select, false),
                (Tool::Pen, false),
                (Tool::Hand, true),
            ] {
                h.state_mut().widget.tools.set_tool(tool);
                if undo_ai {
                    let op =
                        serde_json::json!({"ops": [{"op": "note", "x": 0, "y": 0, "text": "a"}]});
                    let socket = _dir.path().join("live.sock");
                    refdesk_mcp::call(&socket, "board_edit", op).unwrap();
                }
                h.run();
                let when = format!("{width} at {size}%, {tool:?}");
                let screen = h.ctx.content_rect();
                let buttons: Vec<_> = h
                    .query_all_by_role(Role::Button)
                    .map(|b| (b.accesskit_node().label().unwrap_or_default(), b.rect()))
                    .collect();
                // The rest is in the menu too.
                let always = ["Board menu", "Edit", "Grid", "Grayscale", "Zoom in"];
                for name in always.into_iter().chain([ADD]).chain(TOOLS.map(|t| t.1)) {
                    assert!(buttons.iter().any(|b| b.0 == name), "no {name}: {when}");
                }
                for (n, (name, rect)) in buttons.iter().enumerate() {
                    assert!(screen.contains_rect(*rect), "{name} at {rect}: {when}");
                    for (other, at) in &buttons[..n] {
                        let shared = rect.shrink(1.).intersect(at.shrink(1.));
                        assert!(!shared.is_positive(), "{name} is on {other}: {when}");
                    }
                }
            }
        }
    }

    /// A tiling desktop can make a window as small as it likes.
    #[test]
    fn a_window_too_small_for_anything_is_no_trouble() {
        for (width, height) in [(1., 1.), (40., 700.), (120., 90.), (200., 60.)] {
            let (_dir, mut h) = window(1280.);
            // Work that is under way is told beside the buttons.
            let (_go, wait) = std::sync::mpsc::channel::<()>();
            let copying = Task::start(&h.state().wake, move || {
                let _ = wait.recv();
                Err(String::new())
            });
            h.state_mut().copying = Some((0, copying));
            sized(&mut h, 200, vec2(1280., 700.));
            h.set_size(vec2(width, height));
            for help in [None, Some(Help::Settings), Some(Help::Shortcuts)] {
                h.state_mut().help = help;
                for tool in [Tool::Select, Tool::Pen] {
                    h.state_mut().widget.tools.set_tool(tool);
                    h.run_steps(3);
                }
            }
            sized(&mut h, 100, vec2(1280., 700.));
            assert!(shows(&h, "3 items") || shows(&h, "Size: 3 px"));
        }
    }

    #[test]
    fn the_tools_are_in_the_middle_of_the_window_until_they_have_to_move() {
        let middle = |h: &Window| {
            let first = h.get_by_label("Select").rect();
            let last = h.get_by_label("Crop").rect();
            assert_eq!(first.top(), last.top());
            (first.left() + last.right()) / 2. - h.ctx.content_rect().center().x
        };
        let named = |name: &str, width: f32| {
            let dir = tempfile::tempdir().unwrap();
            let board = Board::open(dir.path().join(name)).unwrap();
            let socket = dir.path().join("live.sock");
            let mut h = Harness::builder()
                .with_size(vec2(width, 700.))
                .build_eframe(|_| BoardApp::with_socket(board, &socket));
            h.run();
            (dir, h)
        };
        // Whatever the board is called.
        for name in ["A", "Hands holding a teacup"] {
            for (width, size) in [(1000., 100), (1280., 100), (1920., 150)] {
                let (_dir, mut h) = named(name, width);
                sized(&mut h, size, vec2(width, 700.));
                let off = middle(&h);
                assert!(off.abs() < 0.6, "{name}, {width} at {size}%: {off}");
            }
        }
        // Aside, and no further than it takes.
        let (_dir, h) = named("Hands holding a teacup", 830.);
        assert!(middle(&h) > 1.);
        let gap = h.get_by_label("Select").rect().left() - h.get_by_label("Redo").rect().right();
        assert!((NEAR..=APART).contains(&gap), "{gap}");
    }

    #[test]
    fn both_bars_are_as_high_so_that_the_board_keeps_its_middle() {
        for size in [100, 200] {
            let (_dir, mut h) = window(1920.);
            sized(&mut h, size, vec2(1920., 700.));
            let (board, screen) = (h.state().widget.rect(), h.ctx.content_rect());
            assert_eq!(board.center(), screen.center(), "{size}%");
        }
    }

    #[test]
    fn the_board_menu_undoes_redoes_and_selects() {
        let (_dir, mut h) = window(1280.);
        let count = |h: &Window| lock(&h.state().board).doc.items.len();
        pick(&mut h, "Select all");
        assert_eq!(lock(&h.state().board).selection.len(), 3);
        h.key_press(Key::Delete);
        h.run();
        assert_eq!(count(&h), 0);
        pick(&mut h, "Undo Ctrl Z");
        assert_eq!(count(&h), 3);
        pick(&mut h, "Redo Ctrl Shift Z");
        assert_eq!(count(&h), 0);
    }

    #[test]
    fn the_shortcuts_open_with_a_key_and_take_the_others() {
        let (_dir, mut h) = window(1280.);
        h.key_press_modifiers(Modifiers::SHIFT, Key::Questionmark);
        h.run();
        assert!(shows(&h, "Tidy selection into rows"));
        h.key_press(Key::P);
        h.run();
        assert_eq!(h.state().widget.tools.tool(), Tool::Select);
        h.key_press(Key::Escape);
        h.run();
        assert!(!shows(&h, "Tidy selection into rows"));
        // Typed into a comment it is a question mark.
        super::super::tests::begin_comment(&mut h);
        h.key_press_modifiers(Modifiers::SHIFT, Key::Questionmark);
        h.run();
        assert!(!shows(&h, "Tidy selection into rows"));
        assert!(h.state().help.is_none());
    }

    #[test]
    fn a_dialog_keeps_its_size_so_that_its_button_can_be_clicked() {
        for help in [
            Help::Shortcuts,
            Help::Assistants,
            Help::Settings,
            Help::About,
        ] {
            let (_dir, mut h) = window(1280.);
            h.state_mut().help = Some(help);
            // Measured, then drawn.
            h.step();
            h.step();
            h.step();
            let at = h.get_by_label("Close").rect();
            for _ in 0..5 {
                h.step();
            }
            assert_eq!(h.get_by_label("Close").rect(), at);
            click(&mut h, "Close");
            assert!(h.state().help.is_none());
        }
    }

    /// The harness has no real window, so it is as where the desktop decides.
    #[cfg(target_os = "linux")]
    #[test]
    fn always_on_top_is_only_offered_where_it_works() {
        let (_dir, mut h) = window(1280.);
        click(&mut h, "Board menu");
        assert!(shows(&h, "Keyboard shortcuts") && !shows(&h, "Always on top"));
    }

    #[test]
    fn the_status_says_what_can_be_done_and_what_is_selected() {
        let (_dir, mut h) = window(1280.);
        assert!(shows(&h, "3 items"));
        lock(&h.state().board).selection = vec![1, 2];
        h.run();
        assert!(shows(&h, "2 selected"));
        click(&mut h, "Eraser");
        assert!(shows(&h, "Rub out lines"));
        click(&mut h, "Color picker");
        assert!(shows(&h, "Click to pick"));
        click(&mut h, "Pen");
        click(&mut h, "Mint");
        assert_eq!(h.state().widget.tools.color, "#8ae0b4");
    }

    #[test]
    fn the_buttons_below_change_how_the_board_is_seen() {
        let (_dir, mut h) = window(1280.);
        click(&mut h, "Grid");
        click(&mut h, "Grayscale");
        assert!(h.state().widget.grid && h.state().widget.gray);
        lock(&h.state().board).doc.view.zoom = 0.5;
        h.run();
        click(&mut h, "50%");
        assert_eq!(lock(&h.state().board).doc.view.zoom, 1.);
        click(&mut h, "Zoom in");
        assert!(lock(&h.state().board).doc.view.zoom > 1.);
    }
}
