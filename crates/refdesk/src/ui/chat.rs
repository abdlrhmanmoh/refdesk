//! What the person and the AIs said to each other, above the lamp that tells who
//! is there, and between it what the AIs changed, each to take back. The message itself is written in the same box as for a spot on the
//! board, below.

use super::assistants::{name_of_ai, title};
use super::icons::bead;
use super::{BoardApp, lock};
use crate::company::{Kind, Said, sentence, who};
use crate::theme;
use egui::{CollapsingHeader, Label, RichText, ScrollArea, Ui};
use refdesk_core::{Item, View, bounds};

/// The height of the conversation, where the window has room for it.
const LOG: f32 = 320.;
/// So many changes in a row are shown, and those before them once asked for.
const SHOWN: usize = 3;

enum Press {
    Undo(u64),
    Show(u64),
}

impl BoardApp {
    /// Open the conversation above the lamp, or close it.
    pub(super) fn toggle_chat(&mut self, lamp: egui::Rect) {
        match self.ask.is_chat() {
            true => self.ask.close(),
            false => self.ask_at(lamp.left_top(), None, true),
        }
    }

    /// Comments that are open and all that was said, the latest at the bottom.
    pub(super) fn chat(&mut self, ui: &mut Ui) {
        // What an AI says is read here, and not in the bar as well.
        self.company.put_away();
        let said = self.company.said();
        let open = lock(&self.board).doc.comments.iter().any(|c| !c.done);
        if said.is_empty() && !open {
            return;
        }
        let mut press = None;
        let room = (self.widget.rect().height() - 220.).clamp(60., LOG);
        ScrollArea::vertical()
            .max_height(room)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.list_comments(ui);
                if open && !said.is_empty() {
                    title(ui, "Messages");
                }
                let runs = said.chunk_by(|a, b| a.is_change() == b.is_change());
                for (n, run) in runs.enumerate() {
                    if run[0].is_change() {
                        ui.push_id(n, |ui| self.changes(ui, run, &mut press));
                    } else {
                        run.iter().for_each(|said| self.line(ui, said));
                    }
                }
            });
        ui.separator();
        match press {
            Some(Press::Undo(step)) => {
                self.widget.end_crop();
                if let Err(e) = lock(&self.board).undo_step(step) {
                    self.error = Some(format!("{e:#}"));
                }
            }
            Some(Press::Show(step)) => self.show_change(step),
            None => return,
        }
        // Part of the window has been drawn as it was.
        ui.ctx().request_repaint();
    }

    /// Changes with nothing said in between.
    fn changes(&self, ui: &mut Ui, run: &[Said], press: &mut Option<Press>) {
        // To hide a single one would save nothing.
        let earlier = match run.len().saturating_sub(SHOWN) {
            1 => 0,
            n => n,
        };
        let (earlier, latest) = run.split_at(earlier);
        if !earlier.is_empty() {
            let title = format!("{} earlier changes", earlier.len());
            let title = RichText::new(title).size(12.).weak();
            CollapsingHeader::new(title).show(ui, |ui| {
                earlier.iter().for_each(|c| self.change(ui, c, press));
            });
        }
        latest.iter().for_each(|c| self.change(ui, c, press));
        ui.add_space(6.);
    }

    /// One change, with a way to take it back while there is one.
    fn change(&self, ui: &mut Ui, done: &Said, press: &mut Option<Press>) {
        let what = sentence(done);
        let quiet = |text: &str| RichText::new(text).size(12.).weak();
        let board = lock(&self.board);
        let (step, back) = match done.kind {
            Kind::Change(Some(step)) => (
                Some(step).filter(|&s| board.can_undo_step(s)),
                board.is_taken_back(step),
            ),
            _ => (None, false),
        };
        drop(board);
        ui.horizontal_wrapped(|ui| {
            if let Some(color) = self.color_of(done) {
                bead(ui, theme::colors(ui.ctx()).ai(color));
            }
            let Some(step) = step else {
                let end = if back { " · taken back" } else { "" };
                ui.label(quiet(&format!("{what}{end}")));
                return;
            };
            if ui.link(quiet(&what)).on_hover_text("Show").clicked() {
                *press = Some(Press::Show(step));
            }
            let undo = ui.small_button("Undo");
            if undo.accessible_name(format!("Undo: {what}")).clicked() {
                *press = Some(Press::Undo(step));
            }
        });
    }

    /// The color of whoever said or did this, while it is open.
    fn color_of(&self, said: &Said) -> Option<usize> {
        self.company.color(said.id.as_ref()?)
    }

    fn line(&self, ui: &mut Ui, said: &Said) {
        match &said.by {
            Some(ai) => ui.label(name_of_ai(ui, who(ai), self.color_of(said), 12.)),
            None => ui.label(RichText::new("You").strong().size(12.)),
        };
        ui.add(Label::new(&said.text).wrap().selectable(true));
        ui.add_space(6.);
    }

    /// Frame what a change was about. Alt+Left goes back.
    fn show_change(&mut self, step: u64) {
        let mut board = lock(&self.board);
        let items = board.items_of_step(step);
        let Some(region) = bounds(items.into_iter().map(Item::outline)) else {
            self.toast.show("No longer on the board");
            return;
        };
        let from = board.doc.view;
        board.doc.view = View::fit(region, board.screen, 48.);
        let to = board.doc.view;
        self.widget.moved(from, board.selection.clone(), to);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, board};
    use super::*;
    use egui::{Key, Modifiers, vec2};
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_mcp::{Agent, Host, Stop};
    use serde_json::{Value, json};

    /// The folder comes first, so that it goes last: the server waits for its
    /// socket when the window closes.
    struct Window {
        h: Harness<'static, BoardApp>,
        dir: tempfile::TempDir,
    }

    impl Window {
        fn new() -> Self {
            let (board, dir) = board();
            let mut h = app(board, &dir.path().join("live.sock"));
            h.set_size(vec2(1280., 760.));
            h.run();
            Self { h, dir }
        }
        fn call(&mut self, ai: &str, tool: &str, args: Value) {
            let host = self.h.state().host.clone();
            let agent = Agent {
                id: ai.into(),
                name: ai.into(),
                folder: None,
            };
            host.call(&agent, tool, args, &Stop::default()).unwrap();
            self.h.run();
            // It says the same as the line.
            self.h.state_mut().toast = Default::default();
            self.h.run();
        }
        fn note(&mut self, ai: &str, x: i32) {
            let op = json!({"op": "note", "x": x, "y": 400, "text": "hi"});
            self.call(ai, "board_edit", json!({"ops": [op]}));
        }
        fn count(&self) -> usize {
            lock(&self.h.state().board).doc.items.len()
        }
        fn shown(&self, name: &str) -> usize {
            self.h.query_all_by_label(name).count()
        }
        fn click(&mut self, name: &str) {
            self.h.get_by_label(name).click();
            self.h.run();
        }
        fn ctrl_z(&mut self) {
            self.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
            self.h.run();
        }
        /// Open the conversation, and leave the field for the message.
        fn open(&mut self) {
            let lamp = self.h.state().company.summary().text;
            self.click(&lamp);
            self.h.ctx.memory_mut(|m| m.stop_text_input());
            self.h.run();
        }
    }

    const ONE: &str = "Undo: Pi added 1 item";
    const BACK: &str = "Pi added 1 item · taken back";

    #[test]
    fn a_change_is_told_between_the_words_and_can_be_taken_back() {
        let mut w = Window::new();
        w.call("Pi", "board_say", json!({"text": "I begin."}));
        w.note("Pi", 0);
        w.call("Pi", "board_say", json!({"text": "And now the rest."}));
        let two = json!([{"op": "transform", "id": 1, "x": 0}, {"op": "delete", "id": 2}]);
        w.call("Pi", "board_edit", json!({"ops": two}));
        assert!(w.h.state().company.unread().unwrap().1 == 1, "two messages");
        w.open();
        let y = |w: &Window, name: &str| w.h.get_by_label(name).rect().top();
        let later = "Undo: Pi changed 1 item and deleted 1";
        assert!(y(&w, "I begin.") < y(&w, ONE) && y(&w, ONE) < y(&w, "And now the rest."));
        assert!(y(&w, "And now the rest.") < y(&w, later));

        w.click(ONE);
        assert_eq!((w.count(), w.shown(ONE), w.shown(BACK)), (2, 0, 1));
        assert_eq!(w.shown(later), 1, "only that one");
        assert_eq!(w.h.state().error, None);
        w.ctrl_z();
        assert_eq!((w.count(), w.shown(ONE), w.shown(BACK)), (3, 1, 0));
        // By the button in the toolbar it is the same.
        w.click("Undo AI");
        assert_eq!((w.shown(later), w.shown(ONE)), (0, 1));
        w.ctrl_z();
        assert_eq!(w.shown(later), 1);

        // The last board's changes are not this one's.
        let other = w.dir.path().join("other");
        let fresh = refdesk_engine::board::Board::open(other).unwrap();
        let ctx = w.h.ctx.clone();
        w.h.state_mut().show(&ctx, Box::new(fresh), None);
        w.h.run();
        assert_eq!((w.shown(later), w.shown(ONE)), (0, 0));
        assert!(w.h.state().ask.is_chat());
        w.note("Pi", 0);
        assert_eq!(w.shown(ONE), 1);
    }

    #[test]
    fn what_an_ai_takes_back_itself_loses_its_undo_and_adds_no_line() {
        let mut w = Window::new();
        w.note("Pi", 0);
        w.open();
        w.call("Pi", "board_history", json!({"direction": "undo"}));
        assert_eq!((w.shown(ONE), w.shown(BACK)), (0, 1));
        assert_eq!(w.h.state().company.said().len(), 1);
        w.call("Pi", "board_history", json!({"direction": "redo"}));
        assert_eq!((w.shown(ONE), w.shown(BACK)), (1, 0));
        // Also once it has done something else instead.
        w.call("Pi", "board_history", json!({"direction": "undo"}));
        w.call(
            "Pi",
            "board_edit",
            json!({"ops": [{"op": "delete", "id": 1}]}),
        );
        assert_eq!((w.shown(ONE), w.shown(BACK)), (0, 1));
        // A comment is not part of undo.
        let pin = json!({"ops": [{"op": "comment", "id": 2, "text": "Deeper?"}]});
        w.call("Pi", "board_edit", pin);
        assert_eq!(w.shown("Pi left a comment"), 1);
        assert_eq!(w.shown("Undo: Pi left a comment"), 0);
    }

    #[test]
    fn what_stays_is_said() {
        let mut w = Window::new();
        w.note("Pi", 0);
        let id = lock(&w.h.state().board).doc.items[3].id;
        let shift = json!({"ops": [{"op": "transform", "id": id, "x": 50}]});
        w.call("Codex", "board_edit", shift);
        w.open();
        w.click(ONE);
        assert_eq!((w.count(), w.shown(ONE)), (4, 1));
        let left = format!("Left as it is: item {id} (changed since)");
        let error = w.h.state().error.clone().unwrap();
        assert_eq!(error, format!("Nothing could be taken back. {left}"));
        w.click("Undo: Codex changed 1 item");
        w.click(ONE);
        assert_eq!(w.count(), 3);
    }

    #[test]
    fn many_changes_in_a_row_leave_room_for_the_words() {
        let mut w = Window::new();
        w.call("Pi", "board_say", json!({"text": "I begin."}));
        for n in 0..4 {
            w.note("Pi", n * 300);
        }
        w.open();
        assert_eq!(w.shown(ONE), 4, "one alone is not hidden");
        for n in 4..12 {
            w.note(if n % 2 == 0 { "Codex" } else { "Pi" }, n * 300);
        }
        assert_eq!(w.shown(ONE), 2);
        assert_eq!(w.shown("Undo: Codex added 1 item"), 1);
        assert_eq!(w.shown("I begin."), 1);
        w.click("9 earlier changes");
        assert_eq!(w.shown(ONE), 8);
        let first = w.h.get_all_by_label(ONE).next().unwrap();
        first.click();
        w.h.run();
        assert_eq!((w.count(), w.shown(BACK)), (14, 1));
        assert!(!lock(&w.h.state().board).doc.items.iter().any(|i| i.id == 4));
    }

    #[test]
    fn a_click_on_the_words_shows_what_it_was_and_alt_left_goes_back() {
        let mut w = Window::new();
        w.note("Pi", 9000);
        w.open();
        let view = |w: &Window| {
            let view = lock(&w.h.state().board).doc.view;
            (view.center, view.zoom)
        };
        let before = view(&w);
        w.click("Pi added 1 item");
        assert!(view(&w).0[0] > 8900.);
        w.h.key_press_modifiers(Modifiers::ALT, Key::ArrowLeft);
        w.h.run();
        assert_eq!(view(&w), before);
        lock(&w.h.state().board)
            .change(|items| {
                items.truncate(3);
                Ok(())
            })
            .unwrap();
        w.h.run();
        w.click("Pi added 1 item");
        assert_eq!(w.shown("No longer on the board"), 1);
        assert_eq!(view(&w), before);
    }
}
