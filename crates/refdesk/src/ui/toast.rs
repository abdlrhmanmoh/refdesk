//! A short message over the board that goes away by itself, as in GTK.

use egui::{Align2, Color32, RichText};
use std::time::Duration;

/// How long a message stays, in seconds.
const SHOWN: f64 = 2.4;

#[derive(Default)]
pub(super) struct Toast {
    /// Empty while there is nothing to say.
    text: String,
    /// When it goes, in egui's time; unknown until it is first drawn.
    until: Option<f64>,
}

impl Toast {
    /// Say `text`, instead of whatever is showing.
    pub(super) fn show(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.until = None;
    }

    /// Draw the message at the top of the board.
    pub(super) fn ui(&mut self, ctx: &egui::Context, board: egui::Rect) {
        if self.text.is_empty() {
            return;
        }
        let now = ctx.input(|i| i.time);
        let until = *self.until.get_or_insert(now + SHOWN);
        if now >= until {
            self.text.clear();
            return;
        }
        // An idle window draws nothing: ask for the frame that takes it away.
        ctx.request_repaint_after(Duration::from_secs_f64(until - now));
        egui::Area::new(egui::Id::unique("toast"))
            .order(egui::Order::Foreground)
            .interactable(false)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(board.center_top() + egui::vec2(0., 16.))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgb(0x38, 0x3b, 0x40))
                    .corner_radius(5.)
                    .inner_margin(egui::vec2(14., 8.))
                    .show(ui, |ui| {
                        let ink = Color32::from_rgb(0xf4, 0xf4, 0xf1);
                        let text = RichText::new(&self.text).color(ink).size(13.);
                        ui.add(egui::Label::new(text).extend());
                    });
            });
    }
}
