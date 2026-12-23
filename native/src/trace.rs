//! Session only. Click-through must expire even after focus goes to another app.
use eframe::egui::{self, Color32, ViewportCommand::MousePassthrough};
use std::time::{Duration, Instant};

pub struct Trace {
    pub enabled: bool,
    percent: f32,
    until: Option<Instant>,
}

impl Default for Trace {
    fn default() -> Self {
        Self {
            enabled: false,
            percent: 55.,
            until: None,
        }
    }
}
impl Trace {
    pub fn background(&self) -> Color32 {
        if self.enabled {
            Color32::TRANSPARENT
        } else {
            Color32::from_rgb(24, 26, 31)
        }
    }
    pub fn opacity(&self) -> f32 {
        if self.enabled {
            self.percent / 100.
        } else {
            1.
        }
    }
    pub fn recover(&mut self, ctx: &egui::Context) {
        if let Some(deadline) = self.until {
            if !self.enabled || Instant::now() >= deadline {
                self.until = None;
                ctx.send_viewport_cmd(MousePassthrough(false));
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }
    pub fn controls(&mut self, ui: &mut egui::Ui) {
        if let Some(deadline) = self.until {
            let seconds = deadline
                .saturating_duration_since(Instant::now())
                .as_secs_f32()
                .ceil();
            ui.label(format!(
                "Click-through active · Controls return in {seconds:.0} s"
            ));
        } else {
            ui.label("Opacity");
            ui.add(
                egui::Slider::new(&mut self.percent, 10.0..=100.0)
                    .suffix("%")
                    .integer(),
            );
            if ui.button("Click through for 10 s").clicked() {
                self.until = Some(Instant::now() + Duration::from_secs(10));
                ui.ctx().send_viewport_cmd(MousePassthrough(true));
                ui.ctx().request_repaint();
            }
            ui.weak("Esc exits trace mode");
        }
    }
}

#[test]
fn timeout_and_exit_restore_input_without_focus() {
    for (enabled, deadline) in [
        (true, Instant::now()),
        (false, Instant::now() + Duration::from_secs(10)),
    ] {
        let mut trace = Trace {
            enabled,
            until: Some(deadline),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| trace.recover(ui.ctx()));
        output.textures_delta.clear();
        assert!(trace.until.is_none());
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, MousePassthrough(false)))
        );
    }
}
