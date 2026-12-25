//! A short message over the board that goes away by itself, as in GTK.

use crate::theme;
use egui::{Align2, RichText};
use std::time::Duration;

/// The shortest and the longest that a message stays, in seconds.
const SHOWN: [f64; 2] = [2.4, 8.];

/// How long `text` stays: a moment to notice it, and the time to read it.
fn time(text: &str) -> f64 {
    let read = text.chars().count() as f64 * 0.06;
    (1. + read).clamp(SHOWN[0], SHOWN[1])
}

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
        let until = *self.until.get_or_insert(now + time(&self.text));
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
                    .fill(theme::colors(ctx).toast)
                    .corner_radius(5.)
                    .inner_margin(egui::vec2(14., 8.))
                    .show(ui, |ui| {
                        let ink = theme::colors(ctx).hovered_text;
                        let text = RichText::new(&self.text).color(ink).size(13.);
                        ui.add(egui::Label::new(text).extend());
                    });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_stays_as_long_as_it_takes_to_read() {
        assert_eq!(time("Pi added 1 item"), 2.4);
        let long = time("Pi changed 12 items and moved your view · Alt Left goes back");
        assert!((4. ..5.).contains(&long), "{long}");
        assert_eq!(time(&"word ".repeat(100)), 8.);
    }
}
