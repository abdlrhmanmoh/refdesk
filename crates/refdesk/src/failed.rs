//! The window that says why the board cannot be opened. We draw it ourselves,
//! so that nobody needs `zenity` to read it. Opening another board there turns
//! it into that board's window, as the event loop cannot be made twice.

use crate::theme::Look;
use std::path::{Path, PathBuf};

/// A board window and its title, or what to say about why there is none.
pub type Opened = Result<(Box<dyn eframe::App>, String), String>;

pub struct Failed {
    message: String,
    look: Look,
    board: Option<Box<dyn eframe::App>>,
    /// Asks the person for a file; `None` when they choose none.
    pick: Box<dyn FnMut() -> Option<PathBuf>>,
    open: Box<dyn FnMut(&Path) -> Opened>,
}

impl Failed {
    pub fn new(
        message: String,
        look: Look,
        pick: impl FnMut() -> Option<PathBuf> + 'static,
        open: impl FnMut(&Path) -> Opened + 'static,
    ) -> Self {
        Self {
            message,
            look,
            board: None,
            pick: Box::new(pick),
            open: Box::new(open),
        }
    }

    fn choose(&mut self, ctx: &egui::Context) {
        let Some(path) = (self.pick)() else { return };
        match (self.open)(&path) {
            Ok((board, title)) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
                ctx.request_repaint();
                self.board = Some(board);
            }
            Err(message) => self.message = message,
        }
    }
}

/// Once there is a board, everything eframe asks of an app goes to it.
impl eframe::App for Failed {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if let Some(board) = &mut self.board {
            return board.ui(ui, frame);
        }
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.set_max_width(640.);
                ui.add_space(16.);
                ui.heading("Refdesk could not open the board");
                ui.add_space(8.);
                // Selectable, to copy into a bug report.
                ui.add(egui::Label::new(&self.message).wrap().selectable(true));
                ui.add_space(16.);
                ui.horizontal(|ui| {
                    if ui.button("Open another board…").clicked() {
                        self.choose(ui.ctx());
                    }
                    if ui.button("Quit").clicked() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
        });
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        match &mut self.board {
            Some(board) => board.logic(ctx, frame),
            None => self.look.apply(ctx),
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if let Some(board) = &mut self.board {
            board.save(storage);
        }
    }

    fn on_exit(&mut self) {
        if let Some(board) = &mut self.board {
            board.on_exit();
        }
    }

    fn auto_save_interval(&self) -> std::time::Duration {
        match &self.board {
            Some(board) => board.auto_save_interval(),
            None => std::time::Duration::from_secs(30),
        }
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        match &self.board {
            Some(board) => board.clear_color(visuals),
            None => visuals.panel_fill.to_normalized_gamma_f32(),
        }
    }

    fn persist_egui_memory(&self) -> bool {
        self.board.as_ref().is_none_or(|b| b.persist_egui_memory())
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(board) = &mut self.board {
            board.raw_input_hook(ctx, raw_input);
        }
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        if let Some(board) = &mut self.board {
            board.output_hook(ctx, output);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    struct FakeBoard;

    impl eframe::App for FakeBoard {
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            ui.label("the board");
        }
    }

    /// The person picks `picks` in turn; only `good` opens.
    fn window(picks: &'static [Option<&'static str>]) -> Harness<'static, Failed> {
        let mut picks = picks.iter().copied();
        let mut h = Harness::builder().build_eframe(move |_| {
            Failed::new(
                "bad.refdesk is damaged.".into(),
                Look::default(),
                move || picks.next().expect("asked too often").map(PathBuf::from),
                |path| match path.to_str() {
                    Some("good") => Ok((Box::new(FakeBoard), "Refdesk — good".into())),
                    _ => Err(format!("{} is damaged too.", path.display())),
                },
            )
        });
        h.run();
        h
    }

    fn commands(h: &Harness<Failed>) -> Vec<egui::ViewportCommand> {
        h.output().viewport_output[&egui::ViewportId::ROOT]
            .commands
            .clone()
    }

    fn press(h: &mut Harness<Failed>, button: &str) {
        h.get_by_label(button).click();
        // One frame for the press and one for what it does, keeping commands.
        h.step();
    }

    #[test]
    fn another_board_can_be_opened_from_the_message() {
        let mut h = window(&[None, Some("worse"), Some("good")]);
        assert!(h.query_by_label("bad.refdesk is damaged.").is_some());

        // Choosing nothing changes nothing.
        press(&mut h, "Open another board…");
        h.run();
        assert!(h.query_by_label("bad.refdesk is damaged.").is_some());

        press(&mut h, "Open another board…");
        h.run();
        assert!(h.query_by_label("worse is damaged too.").is_some());
        assert!(h.query_by_label("bad.refdesk is damaged.").is_none());

        press(&mut h, "Open another board…");
        let title = egui::ViewportCommand::Title("Refdesk — good".into());
        assert!(commands(&h).contains(&title), "{:?}", commands(&h));
        h.run();
        assert!(h.query_by_label("the board").is_some());
        assert!(h.query_by_label("Quit").is_none());
    }

    #[test]
    fn quit_closes_the_window() {
        let mut h = window(&[]);
        assert!(!commands(&h).contains(&egui::ViewportCommand::Close));
        press(&mut h, "Quit");
        assert!(commands(&h).contains(&egui::ViewportCommand::Close));
    }
}
