use crate::{
    gpu::{Batch, Canvas},
    images::Images,
};
use eframe::{
    egui::{self, Color32, FontId, Painter, Pos2, Stroke},
    egui_wgpu,
};
use refdesk_core::{Item, Pt, Rect, Shape, View, arrow_head};
use std::collections::HashMap;

pub fn zoom_at(view: &mut View, at: Pt, size: Pt, factor: f64) {
    let before = view.world(at, size);
    view.zoom = (view.zoom * factor).clamp(0.001, 32.);
    let after = view.world(at, size);
    view.center[0] += before[0] - after[0];
    view.center[1] += before[1] - after[1];
}

fn color(hex: &str) -> Color32 {
    Color32::from_hex(hex).unwrap_or(Color32::WHITE)
}

struct Camera {
    view: View,
    port: egui::Rect,
    size: Pt,
}
impl Camera {
    fn point(&self, p: Pt) -> Pos2 {
        let [x, y] = self.view.screen(p, self.size);
        self.port.min + egui::vec2(x as f32, y as f32)
    }
    fn rect(&self, [x, y, w, h]: Rect) -> egui::Rect {
        egui::Rect::from_min_max(self.point([x, y]), self.point([x + w, y + h]))
    }
    fn mark(&self, painter: &Painter, item: &Item, rect: egui::Rect) {
        let size = (item.size * self.view.zoom) as f32;
        let col = color(&item.color);
        let stroke = Stroke::new(size, col);
        let line = |pts: &[Pt]| {
            painter.add(egui::Shape::line(
                pts.iter().map(|&p| self.point(p)).collect(),
                stroke,
            ));
        };
        match &item.shape {
            Shape::Rect => {
                painter.rect_stroke(rect, 0., stroke, egui::StrokeKind::Middle);
            }
            Shape::Stroke { points } if points.len() == 1 => {
                painter.circle_filled(self.point(points[0]), size / 2., col);
            }
            Shape::Stroke { points } => line(points),
            Shape::Arrow { points } => {
                line(points);
                line(&arrow_head(*points, item.size));
            }
            Shape::Note { text, .. } => {
                painter.rect_filled(rect, size * 0.35, col);
                if size < 2. {
                    return;
                }
                let [r, g, b, _] = col.to_array().map(u32::from);
                let ink = if r * 3 + g * 6 + b > 1377 {
                    Color32::from_rgb(32, 31, 34)
                } else {
                    Color32::WHITE
                };
                // Keep extreme zooms from exhausting the font atlas. Wrapping
                // here is a preview, not a Pango-compatible document reflow.
                let galley = painter.layout(
                    text.clone(),
                    FontId::proportional(size.min(96.)),
                    ink,
                    (rect.width() - 2. * size).max(1.),
                );
                painter.with_clip_rect(rect).galley(
                    rect.min + egui::vec2(size, size * 0.8),
                    galley,
                    ink,
                );
            }
            Shape::Image { .. } => unreachable!(),
        }
    }
}

pub fn paint(
    items: &[Item],
    view: View,
    images: &mut Images,
    painter: &Painter,
    canvas: &Canvas,
    rs: &egui_wgpu::RenderState,
) {
    let port = painter.clip_rect();
    if !port.is_positive() {
        return;
    }
    let camera = Camera {
        view,
        port,
        size: [port.width() as f64, port.height() as f64],
    };
    let mut wanted = HashMap::<&str, u32>::new();
    let mut visible = Vec::new();
    for item in items {
        let rect = camera.rect(item.bounds);
        let halo = if matches!(item.shape, Shape::Image { .. }) {
            0.
        } else {
            (item.size * view.zoom * 5.) as f32
        };
        if !rect.expand(halo).intersects(port) {
            continue;
        }
        if let Shape::Image { asset, .. } = &item.shape {
            let full = camera.rect(item.full().unwrap());
            let pixels =
                (full.width().max(full.height()) * painter.ctx().pixels_per_point()).ceil() as u32;
            let target = wanted.entry(asset).or_default();
            *target = (*target).max(pixels);
        }
        visible.push((item, rect));
    }
    images.update(&wanted, canvas, rs);
    let mut batch = Batch::default();
    for (item, rect) in visible {
        if let Shape::Image {
            asset,
            turns,
            mirror,
            crop,
            ..
        } = &item.shape
        {
            if let Some(tex) = images.get(asset) {
                batch.push(painter, rect, tex, *turns, *mirror, *crop);
                continue;
            }
            batch.flush(painter, canvas, &rs.device);
            painter.rect_filled(rect, 2., Color32::from_gray(49));
            if images.failed(asset) {
                painter.with_clip_rect(rect).text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Image unavailable",
                    FontId::proportional(14.),
                    Color32::LIGHT_RED,
                );
            }
        } else {
            batch.flush(painter, canvas, &rs.device);
            camera.mark(painter, item, rect);
        }
    }
    batch.flush(painter, canvas, &rs.device);
}

#[test]
fn zoom_keeps_cursor_fixed_even_at_limits() {
    let mut v = View {
        center: [-100., 232.],
        zoom: 1.25,
    };
    let (p, s) = ([101., 79.], [1000., 600.]);
    let anchor = v.world(p, s);
    for factor in [0.2, 1e9, 1e-9, 100.] {
        zoom_at(&mut v, p, s, factor);
        assert!(refdesk_core::dist(anchor, v.world(p, s)) < 1e-7);
    }
}
