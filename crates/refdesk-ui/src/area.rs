//! Where the board is in the window.

use egui::{Pos2, Rect, vec2};
use refdesk_core::{Pt, View};

/// The window counts in egui's points, which grow with the size the person gave
/// the controls. The view of a board counts in the pixels of the system's scale:
/// it is stored, and the pictures stay as large as they are. Whatever goes from
/// one to the other goes through here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    /// In points.
    pub rect: Rect,
    /// The view's pixels in a point.
    pub scale: f64,
}

impl Area {
    pub(crate) fn new(ctx: &egui::Context, rect: Rect) -> Self {
        Self {
            rect,
            scale: ctx.zoom_factor().into(),
        }
    }
    /// In the view's pixels.
    pub fn size(&self) -> Pt {
        [self.rect.width(), self.rect.height()].map(|v| f64::from(v) * self.scale)
    }
    /// The view's pixels from the top left corner to a point of the window.
    pub fn pixel(&self, at: Pos2) -> Pt {
        let from = at - self.rect.min;
        [from.x, from.y].map(|v| f64::from(v) * self.scale)
    }
    /// The board point at a point of the window.
    pub fn world(&self, view: View, at: Pos2) -> Pt {
        view.world(self.pixel(at), self.size())
    }
    /// The point of the window at a board point.
    pub fn at(&self, view: View, p: Pt) -> Pos2 {
        let [x, y] = view.screen(p, self.size()).map(|v| v / self.scale);
        self.rect.min + vec2(x as f32, y as f32)
    }
    /// Points to a board unit, for what is as large as the controls.
    pub fn zoom(&self, view: View) -> f64 {
        view.zoom / self.scale
    }
}
