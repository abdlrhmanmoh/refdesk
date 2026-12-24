//! Comments, which AIs pin to the board: a mark where each one is, and what was
//! said, to answer or to mark as done. An answer calls an AI like a message.

use super::{BoardApp, assistants, lock};
use crate::company::who;
use crate::theme;
use egui::{Align2, Key, Modifiers, Order, Pos2, RichText, Sense, Ui, vec2};
use refdesk_core::{Item, document::Comment};
use refdesk_engine::board::By;
use refdesk_ui::Tool;
use std::collections::HashMap;

/// Drawn at once, and listed in the dialog about the AIs.
const PINS: usize = 200;
const LISTED: usize = 8;
const RADIUS: f32 = 13.;
const WIDTH: f32 = 290.;

#[derive(Default)]
pub(super) struct Comments {
    /// The one that is open.
    open: Option<u64>,
    /// What is typed under it.
    answer: String,
}

impl Comments {
    fn on(id: u64) -> Self {
        Self {
            open: Some(id),
            answer: String::new(),
        }
    }
}

pub(super) fn field() -> egui::Id {
    egui::Id::unique("comment_answer")
}

fn by(name: &str) -> &str {
    match name {
        "" => "You",
        name => who(name),
    }
}

/// The first words, for a list and for screen readers.
fn brief(comment: &Comment) -> String {
    let Some(first) = comment.thread.first() else {
        return "Comment".into();
    };
    let mut text: String = first.text.chars().take(60).collect();
    if text.len() < first.text.len() {
        text.push('…');
    }
    format!("{}: {}", by(&first.by), text.replace('\n', " "))
}

enum Press {
    Open(u64),
    Close,
    Answer(u64),
    Done(u64),
}

impl BoardApp {
    /// Whether something else has the board.
    fn quiet(&self) -> bool {
        self.widget.busy()
            || self.widget.editing()
            || self.leaving()
            || self.widget.tools.tool() == Tool::Crop
    }

    /// Escape, before the board takes it.
    pub(super) fn close_comment(&mut self, ctx: &egui::Context) {
        if self.comments.open.is_some()
            && !self.quiet()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.comments = Comments::default();
        }
    }

    /// Marks for the comments that are not done, and the open one beside its
    /// mark.
    pub(super) fn comments(&mut self, ctx: &egui::Context) {
        let quiet = self.quiet();
        let board = lock(&self.board);
        let all = board.doc.comments.clone();
        let mut open: Vec<&Comment> = all.iter().filter(|c| !c.done).collect();
        if open.is_empty() || self.hidden {
            drop(board);
            self.comments.open = None;
            return;
        }
        let area = self.widget.rect();
        let mut pinned: HashMap<u64, Option<&Item>> =
            open.iter().filter_map(|c| Some((c.on?, None))).collect();
        for item in board.doc.items.iter() {
            if let Some(found) = pinned.get_mut(&item.id) {
                *found = Some(item);
            }
        }
        let view = board.doc.view;
        let spots: HashMap<u64, Pos2> = open
            .iter()
            .map(|c| {
                let item = c.on.and_then(|id| pinned.get(&id).copied().flatten());
                let spot = c.spot(item.map_or(&[], std::slice::from_ref));
                (c.id, self.widget.area().at(view, spot))
            })
            .collect();
        drop(board);
        let chosen = |c: &Comment| Some(c.id) == self.comments.open;
        open.retain(|c| chosen(c) || area.contains(spots[&c.id]));
        // The open one is always among them, and drawn over the others.
        open.sort_by_key(|c| !chosen(c));
        open.truncate(PINS);
        open.reverse();

        let mut press = None;
        for comment in &open {
            let chosen = self.comments.open == Some(comment.id);
            if pin(ctx, comment, spots[&comment.id], chosen, !quiet) {
                press = Some(match chosen {
                    true => Press::Close,
                    false => Press::Open(comment.id),
                });
            }
        }
        match open.iter().find(|c| self.comments.open == Some(c.id)) {
            Some(comment) if !quiet => {
                let at = spots[&comment.id];
                press = self.thread(ctx, comment, at, area).or(press);
            }
            Some(_) => {}
            // Done or deleted, by an AI or by an undo elsewhere.
            None => self.comments.open = None,
        }
        self.pressed(ctx, press);
    }

    fn pressed(&mut self, ctx: &egui::Context, press: Option<Press>) {
        let Some(press) = press else {
            return;
        };
        let done = match press {
            Press::Open(id) => {
                self.comments = Comments::on(id);
                Ok(())
            }
            Press::Close => {
                self.comments = Comments::default();
                Ok(())
            }
            Press::Answer(id) => {
                let text = self.comments.answer.trim().to_owned();
                let mut board = lock(&self.board);
                match text.is_empty() {
                    true => Ok(()),
                    false => board.reply(id, &text, By::PERSON).map(|()| {
                        self.comments.answer.clear();
                    }),
                }
            }
            Press::Done(id) => {
                self.comments = Comments::default();
                lock(&self.board).set_done(id, true)
            }
        };
        if let Err(e) = done {
            self.error = Some(format!("{e:#}"));
        }
        ctx.request_repaint();
    }

    fn thread(
        &mut self,
        ctx: &egui::Context,
        comment: &Comment,
        at: Pos2,
        area: egui::Rect,
    ) -> Option<Press> {
        let mut press = None;
        // On the side of the mark where there is more room.
        let left = at.x > area.center().x;
        let (pivot, side) = match left {
            true => (Align2::RIGHT_TOP, -RADIUS - 6.),
            false => (Align2::LEFT_TOP, RADIUS + 6.),
        };
        egui::Area::new(egui::Id::unique("comment").with(comment.id))
            .order(Order::Middle)
            .sense(Sense::CLICK)
            .pivot(pivot)
            .constrain_to(area)
            .fixed_pos(at + vec2(side, -RADIUS))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(10.)
                    .show(ui, |ui| {
                        ui.set_width(WIDTH.min(area.width() - 60.));
                        let height = (area.height() - 140.).clamp(60., 260.);
                        egui::ScrollArea::vertical()
                            .id_salt("said")
                            .max_height(height)
                            .min_scrolled_height(height)
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                for said in &comment.thread {
                                    ui.label(RichText::new(by(&said.by)).strong().size(12.));
                                    ui.add(egui::Label::new(&said.text).wrap());
                                    ui.add_space(4.);
                                }
                            });
                        press = self.answer(ui, comment.id);
                    });
            });
        press
    }

    fn answer(&mut self, ui: &mut Ui, id: u64) -> Option<Press> {
        let mut press = None;
        let line = egui::TextEdit::singleline(&mut self.comments.answer)
            .id(field())
            .hint_text("Answer")
            .char_limit(2000)
            .desired_width(f32::INFINITY);
        let line = ui.add(line).accessible_name("Answer");
        if line.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            press = Some(Press::Answer(id));
        }
        ui.horizontal(|ui| {
            if ui.button("Send").clicked() {
                press = Some(Press::Answer(id));
            }
            if ui.button("Mark as done").clicked() {
                press = Some(Press::Done(id));
            }
            if ui
                .button("Close")
                .accessible_name("Close comment")
                .clicked()
            {
                press = Some(Press::Close);
            }
        });
        press
    }

    /// The open comments in the dialog about the AIs, each to go to.
    pub(super) fn list_comments(&mut self, ui: &mut Ui) {
        let all = lock(&self.board).doc.comments.clone();
        let open: Vec<&Comment> = all.iter().filter(|c| !c.done).collect();
        if open.is_empty() {
            return;
        }
        assistants::title(ui, "Comments");
        let mut show = None;
        for comment in open.iter().rev().take(LISTED) {
            let text = brief(comment);
            ui.horizontal_wrapped(|ui| {
                let button = ui.small_button("Show");
                if button.accessible_name(format!("Show {text}")).clicked() {
                    show = Some(comment.id);
                }
                ui.label(&text);
            });
        }
        if open.len() > LISTED {
            ui.weak(format!("and {} more on the board", open.len() - LISTED));
        }
        if let Some(id) = show {
            self.show_comment(id);
        }
    }

    fn show_comment(&mut self, id: u64) {
        let mut board = lock(&self.board);
        let Some(comment) = board.doc.comments.iter().find(|c| c.id == id) else {
            return;
        };
        let from = board.doc.view;
        board.doc.view.center = comment.spot(&board.doc.items);
        let to = board.doc.view;
        self.widget.moved(from, board.selection.clone(), to);
        drop(board);
        self.comments = Comments::on(id);
        self.help = None;
        self.hidden = false;
    }
}

/// A mark on the board. True when it is clicked.
fn pin(ctx: &egui::Context, comment: &Comment, at: Pos2, chosen: bool, on: bool) -> bool {
    let shown = egui::Area::new(egui::Id::unique("pin").with(comment.id))
        .order(Order::Middle)
        .interactable(on)
        .constrain(false)
        .pivot(Align2::CENTER_CENTER)
        .fixed_pos(at)
        .show(ctx, |ui| {
            let sense = if on { Sense::CLICK } else { Sense::empty() };
            let (rect, response) = ui.allocate_exact_size(vec2(2., 2.) * RADIUS, sense);
            let words = brief(comment);
            let name = format!("Comment, {words}");
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, name.as_str()));
            // Marked while it waits for the person, calmer once they have answered.
            let colors = theme::colors(ctx);
            let theirs = comment.thread.last().is_some_and(|m| m.by.is_empty());
            let fill = if theirs { colors.answered } else { colors.mark };
            let ring = match chosen || response.hovered() {
                true => colors.pale,
                false => colors.board,
            };
            let painter = ui.painter();
            painter.circle(rect.center(), RADIUS - 1.5, fill, (2., ring));
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                comment.thread.len(),
                egui::FontId::proportional(13.),
                colors.mark_text,
            );
            response.on_hover_text(words).clicked()
        });
    shown.inner
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, board};
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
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
        fn call(&mut self, tool: &str, args: Value) -> Value {
            let socket = self.dir.path().join("live.sock");
            let reply = refdesk_mcp::call(&socket, tool, args).unwrap();
            self.h.run();
            serde_json::from_str(&reply.text[0]).unwrap()
        }
        fn comment(&mut self, op: Value) -> u64 {
            self.call("board_edit", json!({"ops": [op]}))["ids"][0]
                .as_u64()
                .unwrap()
        }
        fn shows(&self, part: &str) -> bool {
            self.h.query_all_by_label_contains(part).next().is_some()
        }
        fn click(&mut self, name: &str) {
            self.h.get_by_label(name).click();
            self.h.run();
        }
        fn pin(&self) -> Pos2 {
            let pin = self.h.get_by_label_contains("Comment, ");
            pin.rect().center()
        }
    }

    const PIN: &str = "Comment, A command in a terminal: Deeper grip?";

    #[test]
    fn a_comment_can_be_read_answered_and_marked_as_done() {
        let mut w = Window::new();
        let id = w.comment(json!({"op": "comment", "id": 1, "text": "Deeper grip?"}));
        assert!(w.shows("left a comment"));
        w.click(PIN);
        assert!(w.shows("Mark as done"));
        lock(&w.h.state().board).selection = vec![1];
        w.h.get_by_label("Answer").focus();
        w.h.run();
        w.h.get_by_label("Answer").type_text("yes, vp");
        w.h.run();
        // None of that was a key for the board.
        w.h.key_press(Key::Delete);
        w.h.run();
        assert_eq!(lock(&w.h.state().board).doc.items.len(), 3);
        w.h.key_press(Key::Enter);
        w.h.run();
        assert!(w.shows("yes, vp") && w.shows("Your message waits"));
        // It is for an AI like a message, and once.
        let heard = w.call("board_read", json!({"limit": 0}));
        assert_eq!(heard["new_comments"][0]["comment"], id);
        assert_eq!(heard["new_comments"][0]["text"], "yes, vp");
        assert!(w.shows("has your message") && !w.shows("Your message waits"));
        w.click("Mark as done");
        assert!(!w.shows("Comment, "));
        assert!(lock(&w.h.state().board).doc.comments[0].done);
    }

    #[test]
    fn a_mark_stays_on_its_item_and_leaves_the_board_to_other_clicks() {
        let mut w = Window::new();
        w.comment(json!({"op": "comment", "id": 1, "text": "Deeper grip?"}));
        let before = w.pin();
        let mut board = lock(&w.h.state().board);
        board
            .change(|items| {
                items[0].move_by(100., 40.);
                Ok(())
            })
            .unwrap();
        drop(board);
        w.h.run();
        // Half the board's units at its zoom of a half.
        assert_eq!(w.pin() - before, vec2(50., 20.));
        w.click(PIN);
        w.h.key_press(Key::Escape);
        w.h.run();
        assert!(!w.shows("Mark as done") && w.shows("Comment, "));
        // In the clean view there is only the board.
        w.h.key_press(Key::Tab);
        w.h.run();
        assert!(!w.shows("Comment, "));
    }

    #[test]
    fn a_comment_out_of_sight_is_found_in_the_dialog() {
        let mut w = Window::new();
        w.comment(json!({"op": "comment", "x": 90000, "y": 0, "text": "Over here"}));
        assert!(!w.shows("Comment, "));
        w.h.state_mut().help = Some(super::super::toolbar::Help::Assistants);
        w.h.run();
        w.click("Show A command in a terminal: Over here");
        assert!(w.shows("Mark as done") && w.h.state().help.is_none());
        assert_eq!(lock(&w.h.state().board).doc.view.center, [90000., 0.]);
    }

    #[test]
    fn escape_closes_one_thing_at_a_time() {
        let mut w = Window::new();
        w.comment(json!({"op": "comment", "id": 1, "text": "Deeper grip?"}));
        w.click(PIN);
        w.h.get_by_label("Answer").focus();
        w.h.run();
        w.h.get_by_label("Answer").type_text("half an answer");
        w.h.run();
        // The dialog over it goes first, and what is typed here stays.
        w.h.key_press_modifiers(egui::Modifiers::COMMAND, Key::F);
        w.h.run();
        assert!(w.h.state().navigator.is_some());
        w.h.key_press(Key::Escape);
        w.h.run();
        assert!(w.h.state().navigator.is_none());
        assert_eq!(w.h.state().comments.answer, "half an answer");

        lock(&w.h.state().board).selection = vec![1];
        w.h.key_press(Key::Escape);
        w.h.run();
        assert!(!w.shows("Mark as done"));
        assert_eq!(lock(&w.h.state().board).selection, [1]);
        w.h.key_press(Key::Escape);
        w.h.run();
        assert!(lock(&w.h.state().board).selection.is_empty());
    }
}
