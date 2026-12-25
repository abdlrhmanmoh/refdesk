//! The colors of the window: one table with a row for each set, and the choice
//! the person made. Nothing here is saved in a board: inks and the colors of
//! notes are the board's own.

use crate::system;
use egui::{Color32, Context, Id, Theme, ThemePreference};

/// What each color of the controls is for.
pub struct Colors {
    pub name: &'static str,
    pub dark: bool,
    /// Bars, menus and dialogs, and fields to type in.
    pub panel: Color32,
    pub field: Color32,
    /// Buttons: at rest, under the pointer, pressed, and with their menu open.
    pub button: Color32,
    pub hovered: Color32,
    pub pressed: Color32,
    pub open: Color32,
    pub toast: Color32,
    /// Around menus and dialogs, and between the parts of a bar.
    pub border: Color32,
    pub line: Color32,

    pub text: Color32,
    pub button_text: Color32,
    /// Also on what is open, and on a toast.
    pub hovered_text: Color32,
    /// Also for what is pressed.
    pub strong: Color32,
    pub weak: Color32,
    pub good: Color32,
    pub error: Color32,
    pub accent: Color32,

    /// The tool in use, a chosen row, and selected letters.
    pub chosen: Color32,
    pub chosen_text: Color32,
    pub chosen_icon: Color32,
    /// The board where it has no color of its own, and what is drawn over it: the
    /// marks of the selection, a comment that has been answered, the lines that
    /// things snap to, and words.
    pub board: Color32,
    pub mark: Color32,
    pub mark_text: Color32,
    pub answered: Color32,
    pub guide: Color32,
    pub pale: Color32,
}

/// The rows of the table, in the order of the fields. `Dark` is as Refdesk has
/// always been. The others have the published colors of their sets, moved towards
/// white or black only as far as it takes to read them.
///
/// Around pictures the light sets have a neutral gray, by which values can be
/// judged: the lightest on which the darkest ink still has a contrast of 3 to 1.
pub static SETS: [Colors; 11] = [
    set(
        "Light",
        false,
        [
            0xf3f3f2, 0xffffff, 0xe2e3e5, 0xd5d7da, 0xc7cacd, 0xd0d2d5, 0xfcfcfb, 0xbfc2c5,
            0xd2d4d6, 0x383b3f, 0x26282c, 0x17191c, 0x0c0d0f, 0x63676c, 0x1b7a4b, 0xb3261e,
            0xb8432a, 0xf7c9b8, 0x3a150a, 0x9c3216, 0x575757, 0xff855e, 0x181a1f, 0xffe4a1,
            0x68e1ff, 0xf4f4f1,
        ],
    ),
    set(
        "Dark",
        true,
        [
            0x242629, 0x181a1f, 0x36393d, 0x45484d, 0x50545a, 0x484b50, 0x383b40, 0x45474a,
            0x444548, 0xccced0, 0xe4e5e5, 0xf4f4f1, 0xffffff, 0x8b8d90, 0x8ae0b4, 0xff8080,
            0xff855e, 0x573b31, 0xfff2eb, 0xff855e, 0x181a1f, 0xff855e, 0x181a1f, 0xffe4a1,
            0x68e1ff, 0xf4f4f1,
        ],
    ),
    set(
        "Nord",
        true,
        [
            0x3b4252, 0x2e3440, 0x4c566a, 0x56617a, 0x616e88, 0x56617a, 0x434c5e, 0x4c566a,
            0x4c566a, 0xd8dee9, 0xe5e9f0, 0xeceff4, 0xeef1f5, 0x96b1cc, 0xa3be8c, 0xd9a0a6,
            0x88c0d0, 0x4c5e6e, 0xeef1f5, 0x94c6d5, 0x2e3440, 0x88c0d0, 0x2e3440, 0xebcb8b,
            0xd08770, 0xeceff4,
        ],
    ),
    set(
        "Dracula",
        true,
        [
            0x21222c, 0x282a36, 0x343746, 0x44475a, 0x6272a4, 0x44475a, 0x44475a, 0x44475a,
            0x343746, 0xf8f8f2, 0xf8f8f2, 0xf8f8f2, 0xffffff, 0x8591b8, 0x50fa7b, 0xff5555,
            0xbd93f9, 0x433b59, 0xffffff, 0xbd93f9, 0x282a36, 0xbd93f9, 0x21222c, 0xf1fa8c,
            0x8be9fd, 0xf8f8f2,
        ],
    ),
    set(
        "Catppuccin Mocha",
        true,
        [
            0x181825, 0x11111b, 0x313244, 0x45475a, 0x585b70, 0x45475a, 0x313244, 0x45475a,
            0x313244, 0xcdd6f4, 0xcdd6f4, 0xcdd6f4, 0xcdd6f4, 0x9399b2, 0xa6e3a1, 0xf38ba8,
            0xcba6f7, 0x3c344f, 0xcdd6f4, 0xcba6f7, 0x1e1e2e, 0xcba6f7, 0x11111b, 0xf9e2af,
            0x89dceb, 0xcdd6f4,
        ],
    ),
    set(
        "Catppuccin Latte",
        false,
        [
            0xe6e9ef, 0xeff1f5, 0xccd0da, 0xbcc0cc, 0xacb0be, 0xbcc0cc, 0xeff1f5, 0xbcc0cc,
            0xccd0da, 0x4a4d67, 0x4c4f69, 0x4a4d67, 0x404258, 0x64677c, 0x2f7620, 0xd00f38,
            0x8738ed, 0xcab6ee, 0x404258, 0x7731d1, 0x575757, 0xec84d0, 0x11111b, 0xe29831,
            0x2cb3e9, 0xeff1f5,
        ],
    ),
    set(
        "Gruvbox",
        true,
        [
            0x32302f, 0x1d2021, 0x504945, 0x665c54, 0x7c6f64, 0x665c54, 0x504945, 0x504945,
            0x504945, 0xebdbb2, 0xebdbb2, 0xfbf1c7, 0xfdf7dd, 0xa89984, 0xb8bb26, 0xfc6857,
            0xfe8019, 0x65442a, 0xfdf7dd, 0xfe8827, 0x282828, 0xfe8019, 0x1d2021, 0xfabd2f,
            0x83a598, 0xfbf1c7,
        ],
    ),
    set(
        "Solarized Dark",
        true,
        [
            0x00212b, 0x002b36, 0x073642, 0x17465a, 0x586e75, 0x17465a, 0x073642, 0x1c4a57,
            0x073642, 0xa4b0b0, 0x93a1a1, 0xeee8d5, 0xfdf6e3, 0x839496, 0x859900, 0xe25754,
            0x2aa198, 0x0b4247, 0xfdf6e3, 0x2ea39a, 0x002b36, 0x2aa198, 0x002b36, 0xb58900,
            0x268bd2, 0xeee8d5,
        ],
    ),
    set(
        "Solarized Light",
        false,
        [
            0xeee8d5, 0xfdf6e3, 0xddd6c1, 0xd0c9b4, 0xc1baa5, 0xd0c9b4, 0xfdf6e3, 0xc9c2ae,
            0xddd6c1, 0x073642, 0x073642, 0x073642, 0x002b36, 0x566c73, 0x606e00, 0xc42c2a,
            0x1e746d, 0xaec4b5, 0x002b36, 0x1a6660, 0x575757, 0x59b6af, 0x002b36, 0xc6a43b,
            0x69afe0, 0xfdf6e3,
        ],
    ),
    set(
        "Tokyo Night",
        true,
        [
            0x16161e, 0x1a1b26, 0x292e42, 0x3b4261, 0x545c7e, 0x3b4261, 0x292e42, 0x3b4261,
            0x292e42, 0xa9b1d6, 0xc0caf5, 0xc0caf5, 0xced6f7, 0x7b82a8, 0x9ece6a, 0xf7768e,
            0x7aa2f7, 0x2d3650, 0xced6f7, 0x7aa2f7, 0x1a1b26, 0x7aa2f7, 0x16161e, 0xe0af68,
            0xff9e64, 0xc0caf5,
        ],
    ),
    set(
        "Rosé Pine",
        true,
        [
            0x1f1d2e, 0x191724, 0x403d52, 0x524f67, 0x6e6a86, 0x524f67, 0x403d52, 0x524f67,
            0x403d52, 0xe0def4, 0xe0def4, 0xe0def4, 0xf0effa, 0x908caa, 0x9ccfd8, 0xeb6f92,
            0xc4a7e7, 0x403953, 0xf0effa, 0xc4a7e7, 0x191724, 0xc4a7e7, 0x191724, 0xf6c177,
            0xebbcba, 0xe0def4,
        ],
    ),
];

/// So many AIs can be told apart by a color.
pub const AIS: usize = 6;
/// Those colors, for dark sets and for light ones. Blue, orange, green, pink,
/// yellow or else teal, and violet, each to be read on the panels of all of these sets. They
/// never say anything that words do not say too.
static AI_COLORS: [[Color32; AIS]; 2] = [
    [
        Color32::from_rgb(0x9e, 0xcb, 0xff),
        Color32::from_rgb(0xff, 0xb2, 0x7a),
        Color32::from_rgb(0x8f, 0xe3, 0x88),
        Color32::from_rgb(0xff, 0x9f, 0xd0),
        Color32::from_rgb(0xf2, 0xdd, 0x6e),
        Color32::from_rgb(0xcd, 0xb4, 0xff),
    ],
    [
        Color32::from_rgb(0x15, 0x58, 0xb0),
        Color32::from_rgb(0x9a, 0x4a, 0x00),
        Color32::from_rgb(0x1c, 0x6b, 0x2c),
        Color32::from_rgb(0xb0, 0x18, 0x6f),
        Color32::from_rgb(0x00, 0x69, 0x72),
        Color32::from_rgb(0x6b, 0x35, 0xc9),
    ],
];

const LIGHT: usize = 0;
const DARK: usize = 1;

const fn set(name: &'static str, dark: bool, colors: [u32; 26]) -> Colors {
    const fn c(hex: u32) -> Color32 {
        Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
    }
    let [
        panel,
        field,
        button,
        hovered,
        pressed,
        open,
        toast,
        border,
        line,
        text,
        button_text,
        hovered_text,
        strong,
        weak,
        good,
        error,
        accent,
        chosen,
        chosen_text,
        chosen_icon,
        board,
        mark,
        mark_text,
        answered,
        guide,
        pale,
    ] = colors;
    Colors {
        name,
        dark,
        panel: c(panel),
        field: c(field),
        button: c(button),
        hovered: c(hovered),
        pressed: c(pressed),
        open: c(open),
        toast: c(toast),
        border: c(border),
        line: c(line),
        text: c(text),
        button_text: c(button_text),
        hovered_text: c(hovered_text),
        strong: c(strong),
        weak: c(weak),
        good: c(good),
        error: c(error),
        accent: c(accent),
        chosen: c(chosen),
        chosen_text: c(chosen_text),
        chosen_icon: c(chosen_icon),
        board: c(board),
        mark: c(mark),
        mark_text: c(mark_text),
        answered: c(answered),
        guide: c(guide),
        pale: c(pale),
    }
}

impl Colors {
    /// The color of an AI, by its number.
    pub fn ai(&self, color: usize) -> Color32 {
        AI_COLORS[usize::from(!self.dark)][color % AIS]
    }

    /// For what the board widget draws.
    pub fn of_board(&self) -> refdesk_ui::Colors {
        refdesk_ui::Colors {
            board: self.board,
            mark: self.mark,
            guide: self.guide,
            pale: self.pale,
        }
    }
}

/// How large the controls can be, in percent of what the system asks for.
pub const SIZES: [u32; 8] = [80, 90, 100, 110, 125, 150, 175, 200];

/// Where in the window the pane with the comments is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Bottom,
}

impl Side {
    pub const ALL: [Self; 3] = [Self::Left, Self::Right, Self::Bottom];

    /// As it is shown and kept.
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Bottom => "Bottom",
        }
    }
}

/// The pane with the comments and what the AIs changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pane {
    pub side: Side,
    pub open: bool,
    /// In points: at a side, and at the bottom.
    pub width: u32,
    pub height: u32,
}

impl Pane {
    pub const WIDTH: std::ops::RangeInclusive<u32> = 260..=600;
    pub const HEIGHT: std::ops::RangeInclusive<u32> = 170..=600;
}

impl Default for Pane {
    fn default() -> Self {
        Self {
            side: Side::Right,
            open: false,
            width: 340,
            height: 250,
        }
    }
}

/// How the person wants the window to look.
#[derive(Clone, Copy)]
pub struct Look {
    /// `None` for light or dark as the system is.
    pub colors: Option<&'static Colors>,
    /// One of `SIZES`.
    pub size: u32,
    pub pane: Pane,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            colors: None,
            size: 100,
            pane: Pane::default(),
        }
    }
}

impl PartialEq for Look {
    fn eq(&self, other: &Self) -> bool {
        (self.name(), self.size, self.pane) == (other.name(), other.size, other.pane)
    }
}

impl Look {
    pub const SYSTEM: &str = "Same as system";

    /// As it is shown and kept.
    pub fn name(&self) -> &'static str {
        self.colors.map_or(Self::SYSTEM, |c| c.name)
    }

    /// A name we do not know, such as one from a later version, is no choice.
    pub fn named(self, name: &str) -> Self {
        Self {
            colors: SETS.iter().find(|c| c.name == name),
            ..self
        }
    }

    /// The same for a size.
    pub fn sized(self, percent: u64) -> Self {
        let size = SIZES.into_iter().find(|&s| u64::from(s) == percent);
        Self {
            size: size.unwrap_or(Self::default().size),
            ..self
        }
    }

    /// The next size up or down, if there is one.
    pub fn step(self, up: bool) -> Self {
        let mut sizes = SIZES.into_iter();
        let next = match up {
            true => sizes.find(|&s| s > self.size),
            false => sizes.rfind(|&s| s < self.size),
        };
        Self {
            size: next.unwrap_or(self.size),
            ..self
        }
    }

    /// Make the window look like this, if it does not already.
    pub fn apply(self, ctx: &Context) {
        let wanted = self.colors.unwrap_or_else(|| {
            system::follow(ctx);
            match system::theme(ctx) {
                Some(Theme::Light) => &SETS[LIGHT],
                _ => &SETS[DARK],
            }
        });
        let now: Option<&'static Colors> = ctx.data(|d| d.get_temp(Id::NULL));
        if now.is_none() {
            fonts(ctx);
            // Its steps are not ours, and it keeps none of them.
            ctx.options_mut(|o| o.zoom_with_keyboard = false);
        }
        ctx.set_zoom_factor(self.size as f32 / 100.);
        // The title bar goes along. Told a theme, winit would no longer say when
        // the system changes, which it does everywhere but on Linux.
        ctx.set_theme(match self.colors {
            None if cfg!(not(target_os = "linux")) => ThemePreference::System,
            _ if wanted.dark => ThemePreference::Dark,
            _ => ThemePreference::Light,
        });
        if now.is_none_or(|c| c.name != wanted.name) {
            ctx.data_mut(|d| d.insert_temp(Id::NULL, wanted));
            style(ctx, wanted);
            ctx.request_repaint();
        }
    }
}

/// The colors the window has now.
pub fn colors(ctx: &Context) -> &'static Colors {
    ctx.data(|d| d.get_temp(Id::NULL)).unwrap_or(&SETS[DARK])
}

fn fonts(ctx: &Context) {
    let mut fonts = egui::FontDefinitions::default();
    let family = fonts.families.entry(egui::FontFamily::Proportional);
    let family = family.or_default();
    for (n, (name, file)) in refdesk_text::CONTROLS.into_iter().enumerate() {
        family.insert(n, name.into());
        let data = egui::FontData::from_static(file);
        fonts.font_data.insert(name.into(), data.into());
    }
    ctx.set_fonts(fonts);
}

fn style(ctx: &Context, c: &Colors) {
    ctx.all_styles_mut(|style| {
        // For the shadows and how letters are smoothed.
        style.visuals = match c.dark {
            true => egui::Visuals::dark(),
            false => egui::Visuals::light(),
        };
        let v = &mut style.visuals;
        v.panel_fill = c.panel;
        v.window_fill = c.panel;
        v.window_stroke.color = c.border;
        v.extreme_bg_color = c.field;
        v.selection.bg_fill = c.chosen;
        v.selection.stroke.color = c.chosen_text;
        v.weak_text_color = Some(c.weak);
        v.error_fg_color = c.error;
        v.widgets.noninteractive.bg_stroke.color = c.line;
        v.widgets.noninteractive.fg_stroke.color = c.text;
        for (state, fill, ink) in [
            (&mut v.widgets.inactive, c.button, c.button_text),
            (&mut v.widgets.hovered, c.hovered, c.hovered_text),
            (&mut v.widgets.active, c.pressed, c.strong),
            (&mut v.widgets.open, c.open, c.hovered_text),
        ] {
            state.weak_bg_fill = fill;
            state.bg_fill = fill;
            state.fg_stroke.color = ink;
            state.corner_radius = 5.into();
        }
        style.spacing.item_spacing.x = 4.;
    });
}

/// Contrast as the web's guidelines define it, from 1 to 21.
#[cfg(test)]
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let light = |c: Color32| {
        let [r, g, b, _] = egui::Rgba::from(c).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::INKS;

    #[test]
    fn every_word_can_be_read_on_what_it_is_written_on_in_every_set() {
        for c in &SETS {
            for (what, ink, on) in [
                ("text", c.text, c.panel),
                ("the keys of a menu entry", c.text, c.hovered),
                ("a button", c.button_text, c.button),
                ("a menu entry", c.button_text, c.panel),
                ("a field", c.button_text, c.field),
                ("a hovered button", c.hovered_text, c.hovered),
                ("a hovered label", c.hovered_text, c.panel),
                ("an open button", c.hovered_text, c.open),
                ("a toast", c.hovered_text, c.toast),
                ("a pressed button", c.strong, c.pressed),
                ("a heading", c.strong, c.panel),
                ("weak text", c.weak, c.panel),
                ("a hint in a field", c.weak, c.field),
                ("Copied", c.good, c.panel),
                ("an error", c.error, c.panel),
                ("the last seconds", c.accent, c.panel),
                ("a chosen row", c.chosen_text, c.chosen),
                ("a comment", c.mark_text, c.mark),
                ("an answered comment", c.mark_text, c.answered),
                ("the welcome", c.pale, c.board),
            ] {
                let is = contrast(ink, on);
                assert!(is >= 4.5, "{what} in {}: {is}", c.name);
            }
        }
    }

    #[test]
    fn the_name_of_an_ai_can_be_read_in_its_color_in_every_set() {
        for c in &SETS {
            for color in 0..AIS {
                for on in [c.panel, c.field] {
                    let is = contrast(c.ai(color), on);
                    assert!(is >= 4.5, "{color} in {}: {is}", c.name);
                }
            }
        }
    }

    #[test]
    fn what_is_chosen_and_what_marks_the_board_stand_out_in_every_set() {
        for c in &SETS {
            for (what, ink, on, least) in [
                ("the icon of the tool in use", c.chosen_icon, c.chosen, 3.),
                ("the button of the tool in use", c.chosen, c.panel, 1.3),
                ("the frame of the selection", c.mark, c.board, 3.),
                ("a guide", c.guide, c.board, 3.),
                ("a field being typed in", c.chosen_text, c.panel, 3.),
            ] {
                let is = contrast(ink, on);
                assert!(is >= least, "{what} in {}: {is}", c.name);
            }
        }
    }

    #[test]
    fn every_ink_shows_on_the_empty_board_which_is_neutral_in_light_sets() {
        for c in &SETS {
            for (ink, name) in INKS {
                let is = contrast(Color32::from_hex(ink).unwrap(), c.board);
                assert!(is >= 3., "{name} in {}: {is}", c.name);
            }
            let [r, g, b, _] = c.board.to_array();
            assert!(c.dark || r == g && g == b, "{}", c.name);
        }
    }

    #[test]
    fn a_choice_is_known_by_its_name() {
        for c in &SETS {
            assert_eq!(Look::default().named(c.name).name(), c.name);
        }
        for other in [Look::SYSTEM, "Beige", ""] {
            assert_eq!(Look::default().named(other).name(), Look::SYSTEM);
        }
    }
}
