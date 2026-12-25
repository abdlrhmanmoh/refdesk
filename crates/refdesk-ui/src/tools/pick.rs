//! The color picker: a click asks for the color of the originals under it,
//! which the shell reads, as that means decoding them. And the tool for comments,
//! where the click only says which spot is meant.

use super::{Cx, Effect, Handler, Pointer, Preview};

pub(super) struct Picker;

impl Handler for Picker {
    fn press(&mut self, _cx: &Cx, p: Pointer) -> Vec<Effect> {
        vec![Effect::Sample(p.world)]
    }

    fn preview(&self, _cx: &Cx, _hover: Option<Pointer>, out: &mut Preview) {
        out.cursor = egui::CursorIcon::Crosshair;
    }
}

pub(super) struct Place;

impl Handler for Place {
    fn release(&mut self, _cx: &Cx, p: Pointer) -> Vec<Effect> {
        vec![Effect::Place(p.world)]
    }

    fn preview(&self, _cx: &Cx, _hover: Option<Pointer>, out: &mut Preview) {
        out.cursor = egui::CursorIcon::Crosshair;
    }
}
