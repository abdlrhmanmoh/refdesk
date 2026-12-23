//! Standalone read-only prototype. No GTK, autosaves, workspace or IPC server.
mod gpu;
mod images;
mod scene;
mod trace;

use anyhow::{Context as _, Result, ensure};
use eframe::egui::{self, Color32, Key, ViewportCommand as Cmd};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use refdesk_core::{Item, PackedBoard, Shape, View, bounds};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};

struct Project {
    name: String,
    items: Vec<Item>,
    images: images::Images,
    saved: View,
}
impl Project {
    fn open(path: &Path, ctx: &egui::Context) -> Result<Self> {
        let mut board = PackedBoard::open(path)?;
        Ok(Self {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            items: std::mem::take(&mut board.items),
            saved: board.view,
            images: images::Images::new(Some(Arc::new(board)), ctx.clone()),
        })
    }
    fn sample(ctx: &egui::Context) -> Self {
        let item = Item {
            id: 1,
            bounds: [0., 0., 1080., 920.],
            color: refdesk_core::CORAL.into(),
            size: 1.,
            shape: Shape::Image {
                asset: "camera.png".into(),
                name: "Camera".into(),
                source: None,
                pixels: None,
                turns: 0,
                mirror: false,
                crop: None,
            },
        };
        Self {
            name: "Camera study".into(),
            items: vec![item],
            saved: View::new(),
            images: images::Images::new(None, ctx.clone()),
        }
    }
}

struct Viewer {
    project: Project,
    canvas: gpu::Canvas,
    view: View,
    fit: bool,
    error: Option<String>,
    wayland: bool,
    pinned: bool,
    borderless: bool,
    hidden: bool,
    trace: trace::Trace,
    capture: Option<mpsc::Sender<Arc<egui::ColorImage>>>,
}

impl Viewer {
    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.add_space(8.);
            ui.strong("Refdesk");
            ui.weak("READ ONLY");
            ui.separator();
            if ui.button("Fit").on_hover_text("Frame all (F)").clicked() {
                self.fit = true;
            }
            if ui.button("100%").on_hover_text("Actual zoom (1)").clicked() {
                self.view.zoom = 1.;
                self.fit = false;
            }
            if ui.button("Saved view").clicked() {
                self.view = self.project.saved;
                self.view.zoom = self.view.zoom.clamp(0.001, 32.);
                self.fit = false;
            }
            ui.separator();
            if self.wayland {
                ui.weak("Pin via desktop")
                    .on_hover_text("Wayland controls window stacking. On Umbriel, use Mod+P.");
            } else if ui.selectable_label(self.pinned, "On top").clicked() {
                self.pinned = !self.pinned;
                let level = if self.pinned {
                    egui::WindowLevel::AlwaysOnTop
                } else {
                    egui::WindowLevel::Normal
                };
                ui.ctx().send_viewport_cmd(Cmd::WindowLevel(level));
            }
            if ui
                .selectable_label(self.borderless, "Borderless")
                .on_hover_text("Esc restores the title bar")
                .clicked()
            {
                self.borderless = !self.borderless;
                ui.ctx()
                    .send_viewport_cmd(Cmd::Decorations(!self.borderless));
            }
            if ui
                .selectable_label(self.trace.enabled, "Trace")
                .on_hover_text("Show the desktop behind the artwork")
                .clicked()
            {
                self.trace.enabled = !self.trace.enabled;
            }
            let drag = ui.add(
                egui::Label::new(&self.project.name)
                    .truncate()
                    .sense(egui::Sense::drag()),
            );
            if drag.drag_started() {
                ui.ctx().send_viewport_cmd(Cmd::StartDrag);
            }
        });
    }

    fn navigate(&mut self, response: &egui::Response) {
        let rect = response.rect;
        let size = [rect.width() as f64, rect.height() as f64];
        let ctx = &response.ctx;
        if self.fit || ctx.input(|i| i.key_pressed(Key::F)) {
            self.view = bounds(self.project.items.iter().map(|item| item.bounds))
                .map(|area| View::fit(area, size, 38.))
                .unwrap_or_else(View::new);
            self.fit = false;
        }
        if ctx.input(|i| i.key_pressed(Key::Num1)) {
            self.view.zoom = 1.;
        }
        let delta = response.drag_delta();
        self.view.center[0] -= delta.x as f64 / self.view.zoom;
        self.view.center[1] -= delta.y as f64 / self.view.zoom;
        if let Some(pointer) = response.hover_pos() {
            let local = pointer - rect.min;
            let at = [local.x as f64, local.y as f64];
            let factor = ctx.input(|i| i.zoom_delta() * (i.smooth_scroll_delta().y * 0.004).exp());
            if factor != 1. {
                scene::zoom_at(&mut self.view, at, size, factor as f64);
            }
            if response.double_clicked() {
                let p = self.view.world(at, size);
                if let Some(image) = self
                    .project
                    .items
                    .iter()
                    .rev()
                    .find(|item| matches!(item.shape, Shape::Image { .. }) && item.hit(p, 0.))
                {
                    self.view = View::fit(image.bounds, size, 24.);
                } else {
                    self.fit = true;
                }
            }
        }
    }
}

impl eframe::App for Viewer {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.; 4]
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(path) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()))
        {
            match Project::open(&path, &ctx) {
                Ok(project) => {
                    self.project = project;
                    self.fit = true;
                    self.error = None;
                }
                Err(e) => self.error = Some(format!("Could not open board: {e:#}")),
            }
            self.hidden = false;
        }
        if ctx.input(|i| i.key_pressed(Key::Tab)) {
            self.hidden = !self.hidden;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.trace.enabled = false;
            self.hidden = false;
            self.error = None;
            if self.borderless {
                self.borderless = false;
                ctx.send_viewport_cmd(Cmd::Decorations(true));
            }
        }
        self.trace.recover(&ctx);
        if !self.hidden {
            egui::Panel::top("controls")
                .exact_size(38.)
                .show(ui, |ui| self.toolbar(ui));
            egui::Panel::bottom("status").exact_size(28.).show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.add_space(8.);
                    ui.label(format!("{:.1}%", self.view.zoom * 100.));
                    ui.separator();
                    if let Some(error) = &self.error {
                        ui.colored_label(Color32::LIGHT_RED, error);
                    } else if self.trace.enabled {
                        self.trace.controls(ui);
                    } else {
                        if self.project.images.loading() { ui.spinner(); }
                        ui.weak("Drop a .refdesk board   ·   Drag to pan   ·   Scroll to zoom   ·   Tab hides controls");
                    }
                });
            });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(self.trace.background()))
            .show(ui, |ui| {
                let (response, mut painter) =
                    ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
                painter.set_opacity(self.trace.opacity());
                self.navigate(&response);
                let cursor = if response.dragged() {
                    egui::CursorIcon::Grabbing
                } else {
                    egui::CursorIcon::Grab
                };
                response.on_hover_and_drag_cursor(cursor);
                scene::paint(
                    &self.project.items,
                    self.view,
                    &mut self.project.images,
                    &painter,
                    &self.canvas,
                    frame.wgpu_render_state().unwrap(),
                );
                if self.project.items.is_empty() {
                    painter.text(
                        painter.clip_rect().center(),
                        egui::Align2::CENTER_CENTER,
                        "Empty board",
                        egui::FontId::proportional(18.),
                        Color32::GRAY,
                    );
                }
            });
        if !self.project.images.loading()
            && let Some(tx) = self.capture.take()
        {
            let close = ctx.clone();
            ctx.request_screenshot(move |shot| {
                let _ = tx.send(shot);
                close.send_viewport_cmd(Cmd::Close);
            });
        }
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mut path = None;
    let mut capture = None;
    while let Some(arg) = args.next() {
        if arg == "--capture" {
            capture = Some(PathBuf::from(
                args.next().context("--capture requires a new PNG path")?,
            ));
        } else if arg == "--help" || arg == "-h" {
            println!(
                "refdesk-native [BOARD.refdesk] [--capture NEW.png]\nRead-only viewer. Without a board, opens the bundled camera sample."
            );
            return Ok(());
        } else {
            ensure!(path.is_none(), "expected one .refdesk file");
            path = Some(PathBuf::from(arg));
        }
    }
    let (tx, rx) = mpsc::channel();
    let sender = capture.as_ref().map(|_| tx);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1152., 780.])
            .with_min_inner_size([650., 420.])
            .with_transparent(true)
            .with_app_id("io.refdesk.Native"),
        ..Default::default()
    };
    eframe::run_native(
        "Refdesk Native",
        options,
        Box::new(move |cc| {
            let rs = cc
                .wgpu_render_state
                .as_ref()
                .context("missing wgpu renderer")?;
            let mut visuals = egui::Visuals::dark();
            visuals.weak_text_color = Some(Color32::from_rgb(170, 177, 188));
            visuals.panel_fill = Color32::from_rgb(35, 38, 45);
            visuals.selection.bg_fill = Color32::from_rgb(127, 63, 40);
            cc.egui_ctx.set_visuals(visuals);
            let info = rs.adapter.get_info();
            eprintln!("Refdesk Native: {} ({:?})", info.name, info.backend);
            let project = match path {
                Some(path) => Project::open(&path, &cc.egui_ctx)?,
                None => Project::sample(&cc.egui_ctx),
            };
            let wayland = cc
                .window_handle()
                .is_ok_and(|h| matches!(h.as_raw(), RawWindowHandle::Wayland(_)));
            Ok(Box::new(Viewer {
                project,
                canvas: gpu::Canvas::new(rs),
                view: View::new(),
                fit: true,
                wayland,
                error: None,
                pinned: false,
                hidden: false,
                trace: trace::Trace::default(),
                borderless: false,
                capture: sender,
            }))
        }),
    )
    .map_err(|err| anyhow::anyhow!("{err}"))?;
    if let Some(path) = capture {
        let shot = rx
            .try_recv()
            .context("window closed without capturing a frame")?;
        let mut output = std::io::BufWriter::new(std::fs::File::create_new(path)?);
        image::write_buffer_with_format(
            &mut output,
            shot.as_raw(),
            shot.width() as u32,
            shot.height() as u32,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )?;
        std::io::Write::flush(&mut output)?;
    }
    Ok(())
}
