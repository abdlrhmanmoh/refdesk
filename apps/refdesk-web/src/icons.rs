//! Buttons that are pictures: those of the desktop, drawn at the pixels they have
//! on the screen.

use crate::look;
use egui::{
    Color32, Context, Id, Painter, Pos2, Rect, Response, TextureHandle, Ui, Widget, pos2, vec2,
};
use refdesk_ui::Tool;

/// The side of a picture, in points: that of Lucide's own grid.
const SIDE: f32 = 24.;
pub const BUTTON: f32 = 36.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Tool(Tool),
    Plus,
    Minus,
    Fit,
    Paper,
    /// Below something that opens a menu.
    Open,
}

impl Icon {
    fn svg(self) -> &'static [u8] {
        macro_rules! lucide {
            ($name:literal) => {
                include_bytes!(concat!(
                    "../../../crates/refdesk/assets/icons/",
                    $name,
                    ".svg"
                ))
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
            // Not offered here: comments are for AIs, and none comes to a page.
            Self::Tool(Tool::Comment) => lucide!("message-square"),
            Self::Tool(Tool::Eraser) => lucide!("eraser"),
            Self::Tool(Tool::Picker) => lucide!("pipette"),
            Self::Tool(Tool::Crop) => lucide!("crop"),
            Self::Plus => lucide!("plus"),
            Self::Minus => lucide!("minus"),
            Self::Fit => lucide!("maximize"),
            Self::Paper => lucide!("paint-bucket"),
            Self::Open => lucide!("chevron-down"),
        }
    }

    /// Paint it around `center`, `side` points large.
    pub fn paint(self, painter: &Painter, center: Pos2, side: f32, ink: Color32) {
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

    /// Drawn the first time it is needed at a size, and kept. White, to be tinted.
    fn texture(self, ctx: &Context, side: u32) -> TextureHandle {
        let id = Id::unique(("icon", self, side));
        if let Some(texture) = ctx.data(|d| d.get_temp(id)) {
            return texture;
        }
        let options = egui::TextureOptions::LINEAR;
        let texture = ctx.load_texture(format!("{self:?}"), draw(self.svg(), side), options);
        ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    }
}

fn draw(svg: &[u8], side: u32) -> egui::ColorImage {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default(), &usvg::Resolvers::default());
    let mut pixels = tiny_skia::Pixmap::new(side, side);
    if let (Ok(tree), Some(pixels)) = (&tree, &mut pixels) {
        let scale = side as f32 / tree.size().width();
        let scale = tiny_skia::Transform::from_scale(scale, scale);
        resvg::render(tree, scale, &mut pixels.as_mut());
    }
    let pixels = pixels.iter().flat_map(|p| p.pixels());
    let pixels = pixels.map(|p| Color32::from_white_alpha(p.alpha()));
    egui::ColorImage::new([side as usize; 2], pixels.collect())
}

/// A picture to click. Its name is shown with its key to whoever rests the pointer
/// on it.
pub struct IconButton {
    pub icon: Icon,
    pub name: &'static str,
    pub keys: &'static str,
    /// Whether it is on, for a button that stays on.
    pub chosen: Option<bool>,
}

impl Widget for IconButton {
    fn ui(self, ui: &mut Ui) -> Response {
        let (rect, response) = ui.allocate_exact_size(vec2(BUTTON, BUTTON), egui::Sense::click());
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
            true => look::CHOSEN_ICON,
            false => visuals.fg_stroke.color,
        };
        self.icon.paint(ui.painter(), rect.center(), SIDE, ink);
        response.on_hover_text(match self.keys {
            "" => name.into(),
            keys => format!("{name}   {keys}"),
        })
    }
}

/// A round of ink, ringed when it is the one in use.
pub fn swatch(ui: &mut Ui, color: &str, name: &str, chosen: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(26., BUTTON), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, name));
    let ink = Color32::from_hex(color).unwrap_or(Color32::WHITE);
    ui.painter().circle_filled(rect.center(), 8., ink);
    if chosen || response.has_focus() {
        let ring = egui::Stroke::new(1.5, look::PALE);
        ui.painter().circle_stroke(rect.center(), 11., ring);
    }
    response.on_hover_text(name)
}
