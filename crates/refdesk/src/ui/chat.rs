//! What the person and the AIs said to each other, above the lamp that tells who
//! is there. The message itself is written in the same box as for a spot on the
//! board, below.

use super::assistants::title;
use super::{BoardApp, lock};
use crate::company::{Said, who};
use crate::theme;
use egui::{Label, RichText, ScrollArea, Ui};

/// The height of the conversation, where the window has room for it.
const LOG: f32 = 320.;

impl BoardApp {
    /// Open the conversation above the lamp, or close it.
    pub(super) fn toggle_chat(&mut self, lamp: egui::Rect) {
        match self.ask.is_chat() {
            true => self.ask.close(),
            false => self.ask_at(lamp.left_top(), None, true),
        }
    }

    /// Comments that are open and all that was said, the latest at the bottom.
    pub(super) fn chat(&mut self, ui: &mut Ui) {
        // What an AI says is read here, and not in the bar as well.
        self.company.put_away();
        let said = self.company.said();
        let open = lock(&self.board).doc.comments.iter().any(|c| !c.done);
        if said.is_empty() && !open {
            return;
        }
        let room = (self.widget.rect().height() - 220.).clamp(60., LOG);
        ScrollArea::vertical()
            .max_height(room)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.list_comments(ui);
                if open && !said.is_empty() {
                    title(ui, "Messages");
                }
                for said in &said {
                    line(ui, said);
                }
            });
        ui.separator();
    }
}

fn line(ui: &mut Ui, said: &Said) {
    let (name, ink) = match &said.by {
        Some(ai) => (who(ai), theme::colors(ui.ctx()).accent),
        None => ("You", ui.visuals().strong_text_color()),
    };
    ui.label(RichText::new(name).strong().size(12.).color(ink));
    ui.add(Label::new(&said.text).wrap().selectable(true));
    ui.add_space(6.);
}
