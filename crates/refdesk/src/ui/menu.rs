//! The right-click menu of the selection.

use super::actions::{Action, Needs};
use super::{BoardApp, lock};
use egui::{Key, PointerButton, Pos2};
use refdesk_core::arrange;
use refdesk_ui::{Command, Tool};

/// A right press waiting to see whether it is a click or a pan, and the menu.
#[derive(Default)]
pub(super) struct Menu {
    press: Option<Pos2>,
    /// Where the menu is open.
    pub(super) at: Option<Pos2>,
    /// The menu's own area, to tell clicks inside it from outside.
    area: Option<egui::Rect>,
    /// Opened this frame: the click that opened it is not one outside it.
    fresh: bool,
}

impl Menu {
    /// Show the menu at a point, such as under the Edit button.
    pub(super) fn show_at(&mut self, at: Pos2) {
        self.at = Some(at);
        self.fresh = true;
    }

    /// Where a right click ended, if it was one: a right press that moved 4 px
    /// at most, as a right drag pans instead.
    fn clicked(&mut self, events: &[egui::Event], board: egui::Rect) -> Option<Pos2> {
        let mut clicked = None;
        for event in events {
            if let egui::Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed,
                ..
            } = event
            {
                if *pressed {
                    self.press = board.contains(*pos).then_some(*pos);
                } else if let Some(from) = self.press.take()
                    && from.distance(*pos) <= 4.
                {
                    clicked = Some(*pos);
                }
            }
        }
        clicked
    }
}

impl BoardApp {
    /// Open the menu on a right click and show it while it is open. `quiet`
    /// is while a text field is typing or the board is being left; `busy` is
    /// while a gesture is under way, whose press still has to be followed so
    /// that a right drag is told from a right click.
    pub(super) fn menu(&mut self, ctx: &egui::Context, quiet: bool, busy: bool) {
        if quiet {
            self.menu.at = None;
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        if let Some(at) = self.menu.clicked(&events, self.widget.rect())
            && !busy
        {
            self.open_menu(at);
        }
        let Some(at) = self.menu.at else {
            return;
        };
        let [any, image, one_image, several] = {
            let board = lock(&self.board);
            [
                Needs::Any.met(&board),
                Needs::Image.met(&board),
                Needs::OneImage.met(&board),
                Needs::Several.met(&board),
            ]
        };
        let mut action = None;
        let mut crop = false;
        let mut command = None;
        let mut ask = false;
        let can_ask = self.can_ask();
        let shown = egui::Area::new(egui::Id::unique("item_menu"))
            .fixed_pos(at)
            .order(egui::Order::Foreground)
            .role(egui::accesskit::Role::Menu)
            .accessible_name(if any {
                "Edit the selection"
            } else {
                "The board"
            })
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(200.);
                    if can_ask {
                        let about = match any {
                            true => "Ask AI about this…",
                            false => "Ask AI here…",
                        };
                        ask = entry(ui, about, "/");
                        ui.separator();
                    }
                    if !any {
                        for (what, name, keys) in [
                            (Command::AddImages, "Add images…", "Ctrl O"),
                            (Command::SelectAll, "Select all", "Ctrl A"),
                            (Command::Fit, "See everything", "F"),
                        ] {
                            if entry(ui, name, keys) {
                                command = Some(what);
                            }
                        }
                        return;
                    }
                    let strip = [
                        (arrange::How::Left, "L", "Align left"),
                        (arrange::How::CenterX, "C", "Align centres"),
                        (arrange::How::Right, "R", "Align right"),
                        (arrange::How::SpreadX, "H", "Space evenly across"),
                        (arrange::How::Top, "T", "Align top"),
                        (arrange::How::CenterY, "M", "Align middles"),
                        (arrange::How::Bottom, "B", "Align bottom"),
                        (arrange::How::SpreadY, "V", "Space evenly down"),
                    ];
                    ui.horizontal(|ui| {
                        for (how, label, tip) in strip {
                            if ui
                                .add_enabled(several, egui::Button::new(label))
                                .accessible_name(tip)
                                .on_hover_text(tip)
                                .clicked()
                            {
                                action = Some(Action::Arrange(how));
                            }
                        }
                    });
                    if several {
                        for (how, name, keys) in [
                            (arrange::How::Tidy, "Tidy into rows", "Ctrl P"),
                            (arrange::How::SameWidth, "Match widths", ""),
                            (arrange::How::SameHeight, "Match heights", ""),
                        ] {
                            if entry(ui, name, keys) {
                                action = Some(Action::Arrange(how));
                            }
                        }
                        ui.separator();
                    }
                    if one_image && entry(ui, "Crop", "C") {
                        crop = true;
                    }
                    if image {
                        if entry(ui, "Rotate", "T") {
                            action = Some(Action::Rotate);
                        }
                        if entry(ui, "Mirror", "M") {
                            action = Some(Action::Mirror);
                        }
                    }
                    if any {
                        for (what, name, keys) in [
                            (Action::Duplicate, "Duplicate", "Ctrl D"),
                            (Action::Front, "Bring to front", "]"),
                            (Action::Back, "Send to back", "["),
                        ] {
                            if entry(ui, name, keys) {
                                action = Some(what);
                            }
                        }
                        if entry(ui, "Save as picture…", "") {
                            command = Some(Command::ExportSelection);
                        }
                        if entry(ui, "Delete", "Del") {
                            action = Some(Action::Delete);
                        }
                    }
                });
            });
        self.menu.area = Some(shown.response.rect);
        if !std::mem::take(&mut self.menu.fresh) {
            let outside = ctx.input(|i| {
                i.pointer
                    .any_click()
                    .then(|| i.pointer.interact_pos())
                    .flatten()
                    .is_some_and(|p| self.menu.area.is_none_or(|area| !area.contains(p)))
            });
            if outside || ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.menu.at = None;
            }
        }
        if let Some(action) = action {
            self.menu.at = None;
            self.act(action);
        }
        if ask {
            self.menu.at = None;
            let here = self.board_point(at);
            self.ask_at(at, Some(here));
            ctx.request_repaint();
        }
        if let Some(command) = command {
            self.menu.at = None;
            self.command(command);
            ctx.request_repaint();
        }
        if crop {
            self.menu.at = None;
            self.command(Command::Crop);
            // The crop appears in the next frame.
            ctx.request_repaint();
        }
    }

    /// Open the menu where the right click landed, taking the item under it
    /// alone unless it is already selected. With nothing selected it is about
    /// the board.
    fn open_menu(&mut self, at: Pos2) {
        let world = self.board_point(at);
        let mut board = lock(&self.board);
        let under = board
            .doc
            .items
            .iter()
            .rposition(|i| !i.hidden && i.hit(world, 5. / board.doc.view.zoom));
        if let Some(n) = under {
            let id = board.doc.items[n].id;
            if !board.selection.contains(&id) {
                board.selection = vec![id];
            }
        }
        drop(board);
        self.widget.tools.set_tool(Tool::Select);
        self.menu.show_at(at);
    }
}

/// One menu entry, with its keys after it.
fn entry(ui: &mut egui::Ui, name: &str, keys: &str) -> bool {
    let label = if keys.is_empty() {
        name.to_owned()
    } else {
        format!("{name}   {keys}")
    };
    ui.button(label).clicked()
}
