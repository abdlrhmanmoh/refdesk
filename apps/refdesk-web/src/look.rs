//! The desktop's set of colors called Dark, and its fonts. The desktop's table is
//! in `crates/refdesk/src/theme.rs`.

use egui::{Color32, Context};

const fn c(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
pub const PALE: Color32 = c(0xf4f4f1);
pub const TOAST: Color32 = c(0x383b40);
pub const CHOSEN_ICON: Color32 = c(0xff855e);

pub fn apply(ctx: &Context) {
    // The browser has its own zoom.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx.set_theme(egui::ThemePreference::Dark);
    // Only these: those of egui would make the page a quarter larger.
    let mut fonts = egui::FontDefinitions::empty();
    for (name, file) in refdesk_text::CONTROLS {
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.into());
        }
        let data = egui::FontData::from_static(file);
        fonts.font_data.insert(name.into(), data.into());
    }
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|style| {
        style.visuals = egui::Visuals::dark();
        let v = &mut style.visuals;
        v.panel_fill = c(0x242629);
        v.window_fill = v.panel_fill;
        v.window_stroke.color = c(0x45474a);
        v.extreme_bg_color = c(0x181a1f);
        v.selection.bg_fill = c(0x573b31);
        v.selection.stroke.color = c(0xfff2eb);
        v.weak_text_color = Some(c(0x8b8d90));
        v.error_fg_color = c(0xff8080);
        v.widgets.noninteractive.bg_stroke.color = c(0x444548);
        v.widgets.noninteractive.fg_stroke.color = c(0xccced0);
        for (state, fill, ink) in [
            (&mut v.widgets.inactive, 0x36393d, 0xe4e5e5),
            (&mut v.widgets.hovered, 0x45484d, 0xf4f4f1),
            (&mut v.widgets.active, 0x50545a, 0xffffff),
            (&mut v.widgets.open, 0x484b50, 0xf4f4f1),
        ] {
            state.weak_bg_fill = c(fill);
            state.bg_fill = c(fill);
            state.fg_stroke.color = c(ink);
            state.corner_radius = 5.into();
        }
        style.spacing.item_spacing.x = 4.;
    });
}
