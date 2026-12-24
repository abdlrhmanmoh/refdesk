//! The buttons of the window, with the pictures of the GTK editor. They are
//! drawn, not loaded, so they are sharp at any scale.

use crate::theme;
use egui::{Color32, Painter, Pos2, Rect, Response, Shape, Stroke, Ui, Widget, pos2, vec2};
use refdesk_engine::platform;
use refdesk_ui::Tool;
use std::f32::consts::{FRAC_PI_2, TAU};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Icon {
    Tool(Tool),
    Undo,
    Redo,
    Export,
    Plus,
    Minus,
    Fit,
    Grid,
    Gray,
    Find,
    Help,
}

/// The same lamp, only to look at.
pub(super) fn lamp(ui: &mut Ui, ink: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(12., 18.), egui::Sense::empty());
    ui.painter().circle_filled(rect.center(), 4., ink);
}

/// A lamp to click that says how things are. A `compact` one leaves the words to
/// screen readers and the pointer resting on it.
pub(super) fn dot(ui: &mut Ui, ink: Color32, text: &str, compact: bool) -> Response {
    // The spaces are the room for the lamp drawn below.
    let shown = match compact {
        true => "     ".into(),
        false => format!("     {text}"),
    };
    let label = egui::RichText::new(shown).size(12.);
    let button = ui.button(label).accessible_name(text);
    let at = button.rect.left_center() + vec2(12., 0.);
    ui.painter().circle_filled(at, 4., ink);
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
}

impl IconButton {
    pub(super) fn new(icon: Icon, name: &'static str, keys: &'static str) -> Self {
        Self {
            icon,
            name,
            keys,
            chosen: None,
        }
    }
    /// Lit up, as the tool in use or something that is on.
    pub(super) fn chosen(mut self, chosen: bool) -> Self {
        self.chosen = Some(chosen);
        self
    }
}

impl Widget for IconButton {
    fn ui(self, ui: &mut Ui) -> Response {
        let (rect, response) = ui.allocate_exact_size(vec2(26., 28.), egui::Sense::click());
        let (enabled, name) = (ui.is_enabled(), self.name);
        response.widget_info(|| match self.chosen {
            Some(on) => egui::WidgetInfo::selected(egui::Role::Button, enabled, on, name),
            None => egui::WidgetInfo::labeled(egui::Role::Button, enabled, name),
        });
        let chosen = self.chosen == Some(true);
        let visuals = ui.style().interact_selectable(&response, chosen);
        if chosen || response.hovered() || response.has_focus() {
            ui.painter()
                .rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
        }
        let ink = match chosen {
            true => theme::colors(ui.ctx()).chosen_icon,
            false => visuals.fg_stroke.color,
        };
        let center = rect.center();
        Pen {
            painter: ui.painter(),
            corner: center - vec2(12., 12.) * SCALE,
            ink,
        }
        .draw(self.icon);
        let tip = match self.keys {
            "" => name.into(),
            keys => platform::keys(&format!("{name}   {keys}")),
        };
        response.on_hover_text(tip)
    }
}

/// The pictures are drawn in a square of 24.
const SCALE: f32 = 0.84;

struct Pen<'a> {
    painter: &'a Painter,
    corner: Pos2,
    ink: Color32,
}

impl Pen<'_> {
    fn at(&self, [x, y]: [f32; 2]) -> Pos2 {
        self.corner + vec2(x, y) * SCALE
    }
    fn dot(&self, center: [f32; 2], radius: f32) {
        self.painter
            .circle_filled(self.at(center), radius * SCALE, self.ink);
    }
    /// A line with round ends and corners, which egui's own lines lack.
    fn thick(&self, points: &[[f32; 2]], width: f32) {
        let line = points.iter().map(|&p| self.at(p)).collect();
        let stroke = Stroke::new(width * SCALE, self.ink);
        self.painter.add(Shape::line(line, stroke));
        for &p in points {
            self.dot(p, width / 2.);
        }
    }
    fn line(&self, points: &[[f32; 2]]) {
        self.thick(points, 1.8);
    }
    fn frame(&self, x: f32, y: f32, w: f32, h: f32) {
        let rect = Rect::from_min_max(self.at([x, y]), self.at([x + w, y + h]));
        let stroke = Stroke::new(1.8 * SCALE, self.ink);
        self.painter
            .rect_stroke(rect, 2. * SCALE, stroke, egui::StrokeKind::Middle);
    }
    fn fill(&self, points: impl Iterator<Item = [f32; 2]>) {
        let points = points.map(|p| self.at(p)).collect();
        self.painter
            .add(Shape::convex_polygon(points, self.ink, Stroke::NONE));
    }

    fn draw(&self, icon: Icon) {
        match icon {
            Icon::Tool(tool) => self.tool(tool),
            Icon::Undo | Icon::Redo => {
                let x = |x: f32| if icon == Icon::Redo { 24. - x } else { x };
                self.line(&[[x(9.), 5.], [x(4.), 10.], [x(9.), 15.]]);
                let bow = curve([4., 10.], [15., 9.], [19., 10.], [20., 18.]);
                self.line(&bow.map(|p| [x(p[0]), p[1]]));
            }
            Icon::Export => {
                self.line(&[[4., 15.], [4., 20.], [20., 20.], [20., 15.]]);
                self.line(&[[12., 3.], [12., 15.]]);
                self.line(&[[7., 10.], [12., 15.], [17., 10.]]);
            }
            Icon::Plus | Icon::Minus => {
                self.line(&[[6., 12.], [18., 12.]]);
                if icon == Icon::Plus {
                    self.line(&[[12., 6.], [12., 18.]]);
                }
            }
            Icon::Fit => {
                for (x, y) in [(4., 4.), (20., 4.), (20., 20.), (4., 20.)] {
                    let inward = |v: f32| if v < 12. { v + 5. } else { v - 5. };
                    self.line(&[[x, inward(y)], [x, y], [inward(x), y]]);
                }
            }
            Icon::Grid => {
                for x in [5., 12., 19.] {
                    for y in [5., 12., 19.] {
                        self.dot([x, y], 1.4);
                    }
                }
            }
            // Half dark, half light: values without color.
            Icon::Gray => {
                let stroke = Stroke::new(1.8 * SCALE, self.ink);
                self.painter
                    .circle_stroke(self.at([12., 12.]), 8.5 * SCALE, stroke);
                self.fill((0..=16).map(|n| {
                    let turn = n as f32 / 32. * TAU - FRAC_PI_2;
                    [12. + 8.5 * turn.cos(), 12. + 8.5 * turn.sin()]
                }));
            }
            Icon::Find => {
                let stroke = Stroke::new(1.8 * SCALE, self.ink);
                self.painter
                    .circle_stroke(self.at([10.5, 10.5]), 6. * SCALE, stroke);
                self.line(&[[15., 15.], [20., 20.]]);
            }
            Icon::Help => {
                self.frame(2., 5., 20., 14.);
                for x in [6., 10., 14., 18.] {
                    for y in [9., 12.] {
                        self.dot([x, y], 0.9);
                    }
                }
                self.line(&[[8., 15.5], [16., 15.5]]);
            }
        }
    }

    fn tool(&self, tool: Tool) {
        match tool {
            Tool::Select => self.line(&[[5., 3.], [20., 12.], [13., 13.], [10., 20.], [5., 3.]]),
            Tool::Hand => self.line(&[
                [7., 13.],
                [7., 6.],
                [8.5, 5.],
                [10., 6.],
                [10., 11.],
                [10., 3.5],
                [11.5, 2.5],
                [13., 3.5],
                [13., 11.],
                [13., 5.],
                [14.5, 4.],
                [16., 5.],
                [16., 12.],
                [16., 8.],
                [17.5, 7.],
                [19., 8.],
                [19., 16.],
                [16., 21.],
                [10., 21.],
                [3., 13.],
                [4., 11.],
                [7., 14.],
            ]),
            Tool::Pen => {
                self.line(&[
                    [4., 20.],
                    [5., 15.],
                    [16., 4.],
                    [18., 4.],
                    [20., 6.],
                    [20., 8.],
                    [9., 19.],
                    [4., 20.],
                ]);
                self.line(&[[14., 6.], [18., 10.]]);
            }
            Tool::Arrow => {
                self.line(&[[5., 19.], [19., 5.]]);
                self.line(&[[9., 5.], [19., 5.], [19., 15.]]);
            }
            Tool::Rect => self.frame(4., 5., 16., 14.),
            Tool::Ellipse => {
                let stroke = Stroke::new(1.8 * SCALE, self.ink);
                self.painter
                    .circle_stroke(self.at([12., 12.]), 8. * SCALE, stroke);
            }
            Tool::Note => {
                self.line(&[
                    [4., 4.],
                    [20., 4.],
                    [20., 14.],
                    [14., 20.],
                    [4., 20.],
                    [4., 4.],
                ]);
                self.line(&[[14., 20.], [14., 14.], [20., 14.]]);
                self.line(&[[8., 9.], [15., 9.]]);
            }
            Tool::Eraser => {
                self.line(&[
                    [3., 13.],
                    [12., 4.],
                    [14., 4.],
                    [20., 10.],
                    [20., 12.],
                    [12., 20.],
                    [8., 20.],
                    [3., 15.],
                    [3., 13.],
                ]);
                self.line(&[[7., 9.], [15., 17.]]);
                self.line(&[[12., 20.], [21., 20.]]);
            }
            Tool::Picker => {
                self.line(&[
                    [12., 8.],
                    [4., 16.],
                    [4., 18.],
                    [3., 21.],
                    [6., 20.],
                    [8., 20.],
                    [16., 12.],
                ]);
                self.line(&[[10., 6.], [18., 14.]]);
                let bulb = curve([16., 4.], [19., 1.], [23., 5.], [20., 8.]);
                self.fill([[12., 8.]].into_iter().chain(bulb).chain([[16., 12.]]));
            }
            // The two corners of a cropping frame.
            Tool::Crop => {
                self.line(&[[7., 2.], [7., 17.], [22., 17.]]);
                self.line(&[[2., 7.], [17., 7.], [17., 22.]]);
            }
        }
    }
}

/// Points along a Bézier curve.
fn curve(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> [[f32; 2]; 13] {
    std::array::from_fn(|n| {
        let t = n as f32 / 12.;
        let s = 1. - t;
        [0, 1].map(|i| {
            s * s * s * a[i] + 3. * s * s * t * b[i] + 3. * s * t * t * c[i] + t * t * t * d[i]
        })
    })
}

/// A round of ink, ringed when it is the one in use.
pub(super) fn swatch(ui: &mut Ui, color: &str, name: &str, chosen: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(22., 28.), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, name));
    let ink = Color32::from_hex(color).unwrap_or(Color32::WHITE);
    let center = pos2(rect.center().x, rect.center().y);
    let colors = theme::colors(ui.ctx());
    // The edge is for the light inks on a light panel.
    ui.painter().circle(center, 7., ink, (1., colors.border));
    if chosen || response.has_focus() {
        let ring = Stroke::new(1.5, colors.hovered_text);
        ui.painter().circle_stroke(center, 9.5, ring);
    }
    response.on_hover_text(name)
}
