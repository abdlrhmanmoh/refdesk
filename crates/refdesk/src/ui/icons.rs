//! The buttons of the window. Their pictures are those of Lucide, in
//! `assets/icons` with their licence, drawn at the pixels they have on the screen.

use crate::company::Doing;
use crate::theme;
use egui::{
    Color32, Context, Id, Painter, Pos2, Rect, Response, Stroke, TextureHandle, Ui, Widget, pos2,
    vec2,
};
use refdesk_engine::platform;
use refdesk_ui::Tool;

/// The side of a picture, in points: that of Lucide's own grid, so that its lines
/// fall on whole pixels.
const SIDE: f32 = 24.;
/// The height of a button, and its width where there is room.
pub(super) const BUTTON: f32 = 36.;
/// How narrow it gets before the bars change.
pub(super) const LEAST: f32 = 28.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Icon {
    Tool(Tool),
    Undo,
    Redo,
    Export,
    Add,
    Plus,
    Minus,
    Fit,
    Grid,
    Gray,
    Find,
    Help,
    Menu,
    Paper,
    /// Below something that opens a menu.
    Open,
    Close,
}

impl Icon {
    fn svg(self) -> &'static [u8] {
        macro_rules! lucide {
            ($name:literal) => {
                include_bytes!(concat!("../../assets/icons/", $name, ".svg"))
            };
        }
        match self {
            Self::Tool(Tool::Select) => lucide!("mouse-pointer-2"),
            Self::Tool(Tool::Hand) => lucide!("hand"),
            Self::Tool(Tool::Pen) => lucide!("pencil"),
            Self::Tool(Tool::Arrow) => lucide!("move-up-right"),
            Self::Tool(Tool::Rect) => lucide!("square"),
            Self::Tool(Tool::Ellipse) => lucide!("circle"),
            Self::Tool(Tool::Note) => lucide!("sticky-note"),
            Self::Tool(Tool::Comment) => lucide!("message-square"),
            Self::Tool(Tool::Eraser) => lucide!("eraser"),
            Self::Tool(Tool::Picker) => lucide!("pipette"),
            Self::Tool(Tool::Crop) => lucide!("crop"),
            Self::Undo => lucide!("undo-2"),
            Self::Redo => lucide!("redo-2"),
            Self::Export => lucide!("image-down"),
            Self::Add => lucide!("image-plus"),
            Self::Plus => lucide!("plus"),
            Self::Minus => lucide!("minus"),
            Self::Fit => lucide!("maximize"),
            Self::Grid => lucide!("grid-3x3"),
            Self::Gray => lucide!("contrast"),
            Self::Find => lucide!("search"),
            Self::Help => lucide!("keyboard"),
            Self::Menu => lucide!("menu"),
            Self::Paper => lucide!("paint-bucket"),
            Self::Open => lucide!("chevron-down"),
            Self::Close => lucide!("x"),
        }
    }

    /// Paint it around `center`, `side` points large.
    pub(super) fn paint(self, painter: &Painter, center: Pos2, side: f32, ink: Color32) {
        let scale = painter.pixels_per_point();
        let pixels = (side * scale).round();
        let texture = self.texture(painter.ctx(), pixels as u32);
        // From a whole pixel on, or it would be blurred.
        let corner = |v: f32| (v * scale - pixels / 2.).round() / scale;
        let corner = pos2(corner(center.x), corner(center.y));
        let rect = Rect::from_min_size(corner, vec2(pixels, pixels) / scale);
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        painter.image(texture.id(), rect, whole, ink);
    }

    /// Drawn the first time it is needed at a size, and kept: it takes less time
    /// than a line of text. White, to be tinted.
    fn texture(self, ctx: &Context, side: u32) -> TextureHandle {
        let id = Id::unique(("icon", self, side));
        if let Some(texture) = ctx.data(|d| d.get_temp(id)) {
            return texture;
        }
        let image = draw(self.svg(), side);
        let options = egui::TextureOptions::LINEAR;
        let texture = ctx.load_texture(format!("{self:?}"), image, options);
        ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    }
}

/// The program's own icon, `side` points large, in its colors.
pub(super) fn logo(ui: &mut Ui, side: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(side, side), egui::Sense::empty());
    let pixels = (side * ui.pixels_per_point()).round() as u32;
    let id = Id::unique(("logo", pixels));
    let kept = ui.data(|d| d.get_temp(id));
    let texture: TextureHandle = kept.unwrap_or_else(|| {
        let svg = include_bytes!("../../../../assets/io.refdesk.Refdesk.svg");
        let image = colored(svg, pixels);
        let options = egui::TextureOptions::LINEAR;
        let texture = ui.ctx().load_texture("logo", image, options);
        ui.data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    });
    let whole = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
    ui.painter()
        .image(texture.id(), rect, whole, Color32::WHITE);
}

fn draw(svg: &[u8], side: u32) -> egui::ColorImage {
    let image = colored(svg, side);
    let white = |p: &Color32| Color32::from_white_alpha(p.a());
    egui::ColorImage::new(
        image.resolution(),
        image.pixels().iter().map(white).collect(),
    )
}

fn colored(svg: &[u8], side: u32) -> egui::ColorImage {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default(), &usvg::Resolvers::default());
    let mut pixels = tiny_skia::Pixmap::new(side, side);
    if let (Ok(tree), Some(pixels)) = (&tree, &mut pixels) {
        let scale = side as f32 / tree.size().width();
        let scale = tiny_skia::Transform::from_scale(scale, scale);
        resvg::render(tree, scale, &mut pixels.as_mut());
    }
    let pixels = pixels.iter().flat_map(|p| p.pixels());
    let pixels =
        pixels.map(|p| Color32::from_rgba_premultiplied(p.red(), p.green(), p.blue(), p.alpha()));
    egui::ColorImage::new([side as usize; 2], pixels.collect())
}

/// The light of an AI: a ring while it is only there, and a dot in it while it
/// works. Its color says which AI it is.
fn light(painter: &Painter, at: Pos2, ink: Color32, doing: Doing) {
    match doing {
        Doing::Working => {
            painter.circle_filled(at, 2., ink);
            painter.circle_stroke(at, 4., (1.2, ink));
        }
        Doing::Here | Doing::Nothing => drop(painter.circle_stroke(at, 3.5, (1.4, ink))),
    }
}

/// The same lamp, only to look at.
pub(super) fn lamp(ui: &mut Ui, ink: Color32, doing: Doing) {
    let (rect, _) = ui.allocate_exact_size(vec2(12., 18.), egui::Sense::empty());
    light(ui.painter(), rect.center(), ink, doing);
}

/// A bit of the color of an AI, before what it did.
pub(super) fn bead(ui: &mut Ui, ink: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(8., 14.), egui::Sense::empty());
    ui.painter().circle_filled(rect.center(), 2.5, ink);
}

/// A lamp to click that says how things are. A `compact` one leaves the words to
/// screen readers and the pointer resting on it.
pub(super) fn dot(ui: &mut Ui, ink: Color32, doing: Doing, text: &str, compact: bool) -> Response {
    // The spaces are the room for the lamp drawn below.
    let shown = match compact {
        true => "     ".into(),
        false => format!("     {text}"),
    };
    let label = egui::RichText::new(shown).size(12.);
    let button = ui.button(label).accessible_name(text);
    let at = match compact {
        true => button.rect.center(),
        false => button.rect.left_center() + vec2(12., 0.),
    };
    light(ui.painter(), at, ink, doing);
    match compact {
        true => button.on_hover_text(text),
        false => button,
    }
}

/// A picture to click. Its name is told to screen readers and, with its key,
/// to whoever rests the pointer on it.
pub(super) struct IconButton {
    icon: Icon,
    name: &'static str,
    keys: &'static str,
    /// Whether it is on, for a button that stays on.
    chosen: Option<bool>,
    width: f32,
}

impl IconButton {
    pub(super) fn new(icon: Icon, name: &'static str, keys: &'static str) -> Self {
        Self {
            icon,
            name,
            keys,
            chosen: None,
            width: BUTTON,
        }
    }
    pub(super) fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
    /// Lit up, as the tool in use or something that is on.
    pub(super) fn chosen(mut self, chosen: bool) -> Self {
        self.chosen = Some(chosen);
        self
    }
}

impl Widget for IconButton {
    fn ui(self, ui: &mut Ui) -> Response {
        let (rect, response) =
            ui.allocate_exact_size(vec2(self.width, BUTTON), egui::Sense::click());
        let (enabled, name) = (ui.is_enabled(), self.name);
        response.widget_info(|| match self.chosen {
            Some(on) => egui::WidgetInfo::selected(egui::Role::Button, enabled, on, name),
            None => egui::WidgetInfo::labeled(egui::Role::Button, enabled, name),
        });
        let chosen = self.chosen == Some(true);
        let visuals = ui.style().interact_selectable(&response, chosen);
        if chosen || response.hovered() || response.has_focus() {
            ui.painter().rect_filled(rect, 7., visuals.weak_bg_fill);
        }
        let ink = match chosen {
            true => theme::colors(ui.ctx()).chosen_icon,
            false => visuals.fg_stroke.color,
        };
        self.icon.paint(ui.painter(), rect.center(), SIDE, ink);
        let tip = match self.keys {
            "" => name.into(),
            keys => platform::keys(&format!("{name}   {keys}")),
        };
        response.on_hover_text(tip)
    }
}

/// A small cross that takes something away, called `name`.
pub(super) fn cross(ui: &mut Ui, name: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(22., 22.), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let visuals = ui.style().interact(&response);
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 5., visuals.weak_bg_fill);
    }
    let ink = visuals.fg_stroke.color;
    Icon::Close.paint(ui.painter(), rect.center(), 16., ink);
    response.on_hover_text(name)
}

/// The width of an ink to choose.
pub(super) const SWATCH: f32 = 26.;

/// A round of ink, ringed when it is the one in use.
pub(super) fn swatch(ui: &mut Ui, color: &str, name: &str, chosen: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(SWATCH, BUTTON), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, name));
    let ink = Color32::from_hex(color).unwrap_or(Color32::WHITE);
    let center = rect.center();
    let colors = theme::colors(ui.ctx());
    // The edge is for the light inks on a light panel.
    ui.painter().circle(center, 8., ink, (1., colors.border));
    if chosen || response.has_focus() {
        let ring = Stroke::new(1.5, colors.hovered_text);
        ui.painter().circle_stroke(center, 11., ring);
    }
    response.on_hover_text(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Icon; 26] = [
        Icon::Tool(Tool::Select),
        Icon::Tool(Tool::Hand),
        Icon::Tool(Tool::Pen),
        Icon::Tool(Tool::Arrow),
        Icon::Tool(Tool::Rect),
        Icon::Tool(Tool::Ellipse),
        Icon::Tool(Tool::Note),
        Icon::Tool(Tool::Comment),
        Icon::Tool(Tool::Eraser),
        Icon::Tool(Tool::Picker),
        Icon::Tool(Tool::Crop),
        Icon::Undo,
        Icon::Redo,
        Icon::Export,
        Icon::Add,
        Icon::Plus,
        Icon::Minus,
        Icon::Fit,
        Icon::Grid,
        Icon::Gray,
        Icon::Paper,
        Icon::Find,
        Icon::Help,
        Icon::Menu,
        Icon::Open,
        Icon::Close,
    ];

    #[test]
    fn every_picture_is_drawn_at_the_size_asked_for_and_none_twice() {
        for side in [19, 24, 48] {
            let drawn = ALL.map(|icon| draw(icon.svg(), side));
            for (n, image) in drawn.iter().enumerate() {
                assert_eq!(image.resolution(), [side as usize; 2]);
                let strong = image.pixels().iter().filter(|p| p.a() > 200).count();
                assert!(strong > side as usize / 4, "{:?} at {side}", ALL[n]);
                assert!(!drawn[..n].contains(image), "{:?}", ALL[n]);
            }
        }
    }
}
