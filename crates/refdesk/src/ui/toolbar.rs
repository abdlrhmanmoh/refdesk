//! The bars around the board, laid out as in the GTK editor: the board and the
//! tools above, what is going on and the view below. A narrow window leaves out
//! what the board menu has too.

use super::icons::{Icon, IconButton, swatch};
use super::{Asked, BoardApp, Pick, dialog, lock, name_of, pin, scrolled, slideshow};
use crate::company::{items, whom};
use crate::theme::{self, Look};
use egui::accesskit::{HasPopup, Role};
use egui::{Align, Color32, Layout, RichText, Ui};
use refdesk_core::Shape;
use refdesk_engine::{board::Board, platform};
use refdesk_ui::{Command, Tool};
use std::time::Duration;

/// The inks of the GTK editor.
pub const INKS: [(&str, &str); 6] = [
    (refdesk_core::CORAL, "Coral"),
    (refdesk_core::PAPER, "Sand"),
    ("#8ae0b4", "Mint"),
    ("#89bfff", "Blue"),
    ("#c9a4ff", "Lilac"),
    ("#f5f5f3", "White"),
];

const TOOLS: [(Tool, &str, &str); 8] = [
    (Tool::Select, "Select", "V"),
    (Tool::Hand, "Hand", "H"),
    (Tool::Pen, "Pen", "P"),
    (Tool::Arrow, "Arrow", "A"),
    (Tool::Rect, "Rectangle", "R"),
    (Tool::Note, "Note", "N"),
    (Tool::Eraser, "Eraser", "E"),
    (Tool::Picker, "Color picker", "I"),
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
const LIST_ROOM: f32 = 140.;

/// Around a menu that is as high as the window.
pub(super) const MENU_ROOM: f32 = 60.;

/// Something to read over the board.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Help {
    Shortcuts,
    Assistants,
    Settings,
}

/// What a button or menu entry asks for, done once the bars are drawn.
enum Press {
    Command(Command),
    UndoAi,
    Find,
    Slideshow,
    Help,
    OnTop,
    Assistants,
    Settings,
    /// The selection's menu, below this point.
    Edit(egui::Pos2),
}

impl BoardApp {
    pub(super) fn toolbar(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let mut press = None;
        let width = ui.available_width();
        egui::Panel::top("toolbar").show(ui, |ui| {
            part(ui, Role::Toolbar, "Tools");
            // As high as the pictures, so that all is on one line.
            ui.spacing_mut().interact_size.y = 28.;
            ui.horizontal(|ui| {
                self.board_menu(ui, frame, width, &mut press);
                if width >= 750. {
                    ui.separator();
                    self.history_buttons(ui, &mut press);
                }
                ui.separator();
                let tool = self.widget.tools.tool();
                for (of, name, keys) in TOOLS {
                    let (shown, name) = match (of, self.widget.tools.rect_or_ellipse()) {
                        (Tool::Rect, Tool::Ellipse) => (Tool::Ellipse, "Circle"),
                        _ => (of, name),
                    };
                    let button = IconButton::new(Icon::Tool(shown), name, keys);
                    if ui.add(button.chosen(tool == shown)).clicked() {
                        press = Some(Press::Command(Command::Tool(of)));
                    }
                }
                let crop = IconButton::new(Icon::Tool(Tool::Crop), "Crop", "C");
                if ui.add(crop.chosen(tool == Tool::Crop)).clicked() {
                    press = Some(Press::Command(Command::Crop));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let free = self.dialog.is_none() && self.leaving.is_none();
                    let hint = platform::keys("Add images   Ctrl O");
                    let add = match width >= 620. {
                        true => egui::Button::new("Add images…"),
                        false => egui::Button::new("+"),
                    };
                    let add = ui.add_enabled(free, add).accessible_name("Add images…");
                    if add.on_hover_text(hint).clicked() {
                        press = Some(Press::Command(Command::AddImages));
                    }
                    if width >= 620. {
                        let export = IconButton::new(Icon::Export, "Export PNG", "Ctrl E");
                        if ui
                            .add_enabled(free && !self.files.exporting(), export)
                            .clicked()
                        {
                            press = Some(Press::Command(Command::Export));
                        }
                    }
                });
            });
        });
        self.press(ui.ctx(), press);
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
            let hint = format!("Take back the last change by {}", self.last_ai());
            if ui.button("Undo AI").on_hover_text(hint).clicked() {
                *press = Some(Press::UndoAi);
            }
        }
    }

    /// The AI that "Undo AI" is about, in the middle of a sentence.
    fn last_ai(&self) -> String {
        let id = lock(&self.board).last_ai().map(str::to_owned);
        let name = id.and_then(|id| self.company.name(&id));
        whom(&name.unwrap_or_default()).to_owned()
    }

    /// Everything the window can do with the board as a whole.
    fn board_menu(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        width: f32,
        press: &mut Option<Press>,
    ) {
        let board = lock(&self.board);
        let name = name_of(&board.root);
        let (undo, redo, ai) = (board.can_undo(), board.can_redo(), board.can_undo_ai());
        drop(board);
        let name = name.strip_suffix(".refdesk").unwrap_or(&name);
        // The spaces are the room for the mark drawn below.
        let compact = width < 650.;
        let shown = match name.chars().count() {
            _ if compact => "      ".into(),
            0..=24 => format!("{name}      "),
            _ => format!("{}…      ", name.chars().take(23).collect::<String>()),
        };
        let assistants = self.ai();
        let free = self.dialog.is_none() && self.leaving.is_none();
        let other = free && self.opening.is_none();
        let menu = ui.menu_button(RichText::new(shown).strong(), |ui| {
            let small = ui.ctx().content_rect().width() - 40.;
            ui.set_min_width(230_f32.min(small));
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
            });
        });
        if menu.inner.is_none() {
            self.on_top.seen = None;
        }
        let ink = ui.style().interact(&menu.response).fg_stroke.color;
        let rect = menu.response.rect;
        if compact {
            for y in [-5., 0., 5.] {
                let ends = [-6., 6.].map(|x| rect.center() + egui::vec2(x, y));
                ui.painter().line_segment(ends, (1.5, ink));
            }
        } else {
            let tip = rect.right_center() + egui::vec2(-12., 2.);
            let points = [[-4., -4.], [0., 0.], [4., -4.]].map(|p| tip + p.into());
            ui.painter().line(points.to_vec(), (1.5, ink));
        }
        // The board's name does not say that there is a menu.
        ui.ctx().accesskit_node_builder(menu.response.id, |node| {
            node.set_label("Board menu");
            node.set_description(name);
            node.set_has_popup(HasPopup::Menu);
            node.set_expanded(menu.inner.is_some());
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
            Some(Press::Find) => self.find(),
            Some(Press::Slideshow) => self.ask_slideshow(),
            Some(Press::Help) => self.help = Some(Help::Shortcuts),
            Some(Press::Assistants) => self.help = Some(Help::Assistants),
            Some(Press::Settings) => self.help = Some(Help::Settings),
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
        let width = ui.available_width();
        egui::Panel::bottom("status").show(ui, |ui| {
            part(ui, Role::Status, "Status");
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            self.messages(ui);
            ui.spacing_mut().interact_size.y = 28.;
            // Too narrow for the inks beside the buttons.
            let inks_above = width < 660. && self.palette_shown();
            if inks_above {
                ui.horizontal(|ui| self.palette(ui));
            }
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.view_buttons(ui, &mut press);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        self.status(ui, width, !inks_above);
                    });
                });
            });
        });
        self.press(ui.ctx(), press);
    }

    /// From right to left.
    fn view_buttons(&mut self, ui: &mut Ui, press: &mut Option<Press>) {
        let mut command = None;
        if ui
            .add(IconButton::new(Icon::Help, "Keyboard shortcuts", "?"))
            .clicked()
        {
            *press = Some(Press::Help);
        }
        ui.separator();
        if ui
            .add(IconButton::new(Icon::Fit, "Frame all", "F"))
            .clicked()
        {
            command = Some(Command::Fit);
        }
        if ui
            .add(IconButton::new(Icon::Plus, "Zoom in", "+"))
            .clicked()
        {
            command = Some(Command::ZoomIn);
        }
        let zoom = lock(&self.board).doc.view.zoom * 100.;
        let zoom = match zoom < 1. {
            true => format!("{zoom:.1}%"),
            false => format!("{zoom:.0}%"),
        };
        let button = egui::Button::new(RichText::new(zoom).size(12.)).frame(false);
        // As wide for every zoom, so that the buttons around it stay put.
        if ui
            .add_sized([46., 28.], button)
            .on_hover_text("Zoom to 100%   1")
            .clicked()
        {
            command = Some(Command::Actual);
        }
        if ui
            .add(IconButton::new(Icon::Minus, "Zoom out", "−"))
            .clicked()
        {
            command = Some(Command::ZoomOut);
        }
        ui.separator();
        let grid = IconButton::new(Icon::Grid, "Grid", "G").chosen(self.widget.grid);
        if ui.add(grid).clicked() {
            command = Some(Command::Grid);
        }
        let gray = IconButton::new(Icon::Gray, "Grayscale", "Shift G").chosen(self.widget.gray);
        if ui.add(gray).clicked() {
            command = Some(Command::Gray);
        }
        let cropping = self.widget.tools.tool() == Tool::Crop;
        let edit = ui.add_enabled(!cropping, egui::Button::new("Edit"));
        let at = edit.rect.left_top();
        if edit.on_hover_text("Edit the selection").clicked() {
            // The menu keeps itself on the screen.
            *press = Some(Press::Edit(at));
        }
        if let Some(command) = command {
            *press = Some(Press::Command(command));
        }
    }

    /// Whether the tool in use draws in the ink and size of the palette.
    fn palette_shown(&self) -> bool {
        !self.widget.editing()
            && matches!(
                self.widget.tools.tool(),
                Tool::Pen | Tool::Arrow | Tool::Rect | Tool::Ellipse | Tool::Note
            )
    }

    /// The `inks` of a tool that draws, or else what is going on, and which AI
    /// is there.
    fn status(&mut self, ui: &mut Ui, width: f32, inks: bool) {
        let mut find = false;
        let compact = width < 900.;
        if self.palette_shown() && inks {
            self.palette(ui);
        } else {
            let button = IconButton::new(Icon::Find, "Find", "Ctrl F");
            find = ui.add(button).clicked();
            if self.slow_to_load(ui.ctx()) {
                ui.add(egui::Spinner::new().size(14.))
                    .on_hover_text("Loading pictures…");
            }
            let line = self.status_line();
            // Leaves room for who is there.
            let room = ui.available_width() - if compact { 40. } else { 270. };
            let text = egui::Label::new(RichText::new(line).size(12.)).truncate();
            ui.scope(|ui| {
                ui.set_max_width(room.max(0.));
                ui.add(text);
            });
        }
        self.busy(ui);
        // The board menu has it too.
        if width >= 420. && self.ai() {
            self.who_is_there(ui, compact);
        }
        if find {
            self.find();
        }
    }

    fn palette(&mut self, ui: &mut Ui) {
        let tools = &mut self.widget.tools;
        for (color, name) in INKS {
            if swatch(ui, color, name, tools.color == color).clicked() {
                tools.color = color.into();
            }
        }
        let mut picked = Color32::from_hex(&tools.color).unwrap_or(Color32::WHITE);
        let alpha = egui::color_picker::Alpha::Opaque;
        if egui::color_picker::color_edit_button_srgba(ui, &mut picked, alpha)
            .on_hover_text("Another color")
            .changed()
        {
            tools.color = format!("#{:02x}{:02x}{:02x}", picked.r(), picked.g(), picked.b());
        }
        let size = tools.weight;
        // For a note the size is that of its letters.
        let shown = match tools.tool() {
            Tool::Note => size * 2. + 12.,
            _ => size,
        };
        let button = ui.button(format!("{shown} px"));
        let button = button.accessible_name(format!("Size: {shown} px"));
        if button.on_hover_text("Cycle size").clicked() {
            tools.weight = match size as i32 {
                1 => 3.,
                3 => 6.,
                6 => 10.,
                _ => 1.,
            };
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
            Tool::Crop => return "Drag the edges · Enter to crop · Esc to cancel".into(),
            Tool::Eraser => return "Erase whole strokes, rectangles or arrows".into(),
            Tool::Picker => return "Click to pick the original color".into(),
            _ => {}
        }
        let board = lock(&self.board);
        match (
            &board.selection[..],
            board.doc.items.len() - board.doc.unknown_items(),
        ) {
            (_, 0) => "Space + drag to pan · Scroll to zoom".into(),
            (&[id], n) => picture_line(&board, id).unwrap_or_else(|| items(n)),
            ([], n) => items(n),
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
            (-14., "Drop images or a board here", 22.),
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
        };
        let shown = dialog("help", name).show(ctx, |ui| {
            let mut close = false;
            match help {
                Help::Shortcuts => {
                    ui.heading(name);
                    ui.add_space(8.);
                    let ai = self.ai().then_some(("Write to the AI, here", "/"));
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
            }
            ui.add_space(8.);
            close |= ui.button("Close").clicked();
            close
        });
        if shown.inner || shown.should_close() {
            self.help = None;
            self.copied = None;
            ctx.request_repaint();
        }
    }

    /// What the dialog with the settings shows.
    fn settings(&mut self, ui: &mut Ui) {
        ui.set_width(340_f32.min(ui.ctx().content_rect().width() - 60.));
        ui.spacing_mut().interact_size.y = 28.;
        ui.add_space(8.);
        let wide = ui.available_width() - 72.;
        let rows = egui::Grid::new("settings").num_columns(2);
        rows.spacing([24., 10.]).show(ui, |ui| {
            let label = ui.label("Colors");
            let choice = egui::ComboBox::from_id_salt("colors")
                .selected_text(self.look.name())
                .width(wide)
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
                .width(wide);
            let choice = choice.show_ui(ui, |ui| {
                for size in theme::SIZES {
                    ui.selectable_value(&mut self.look.size, size, format!("{size}%"));
                }
            });
            choice.response.labelled_by(label.id);
            ui.end_row();
        });
        ui.add_space(4.);
        self.ai_switch(ui);
        ui.weak("AI apps on this computer can then see and edit your board.");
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
            Command::AddImages => (Asked::Add, Pick::Files),
            Command::AddFolder => (Asked::Folder, Pick::Folder),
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
    const GAP: f32 = 32.;
    let width = 490_f32.min(ui.ctx().content_rect().width() - 40.) - GAP;
    let grid = egui::Grid::new("shortcuts").num_columns(2);
    grid.spacing([GAP, 6.]).show(ui, |ui| {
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
        for width in [360., 500., 620., 749., 750., 999., 1000., 1280., 1920.] {
            for tool in [Tool::Select, Tool::Pen] {
                let (_dir, mut h) = window(width);
                h.state_mut().widget.tools.set_tool(tool);
                h.run();
                let screen = h.ctx.content_rect();
                let buttons: Vec<_> = h
                    .query_all_by_role(Role::Button)
                    .map(|b| (b.accesskit_node().label().unwrap_or_default(), b.rect()))
                    .collect();
                assert!(buttons.len() > 15, "{buttons:?}");
                for (n, (name, rect)) in buttons.iter().enumerate() {
                    assert!(
                        screen.contains_rect(*rect),
                        "{name} at {rect} of {width}, {tool:?}"
                    );
                    for (other, at) in &buttons[..n] {
                        let shared = rect.shrink(1.).intersect(at.shrink(1.));
                        assert!(
                            !shared.is_positive(),
                            "{name} is on {other} at {width}, {tool:?}"
                        );
                    }
                }
            }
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
        // Typed into the message it is a question mark.
        super::super::tests::write_to_ai(&mut h);
        h.key_press_modifiers(Modifiers::SHIFT, Key::Questionmark);
        h.run();
        assert!(!shows(&h, "Tidy selection into rows"));
        assert!(h.state().help.is_none());
    }

    #[test]
    fn a_dialog_keeps_its_size_so_that_its_button_can_be_clicked() {
        for help in [Help::Shortcuts, Help::Assistants, Help::Settings] {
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
        assert!(shows(&h, "Erase whole strokes"));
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
