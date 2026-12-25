//! Comments, which the person and AIs pin to the board: a mark where each one is,
//! and what was said, to answer or to mark as done. The person asks an AI to do
//! them in its own app; one that works hears of a new one with its next step.

use super::{BoardApp, assistants, lock};
use crate::company::{Doing, Seen, who};
use crate::theme;
use egui::{Align2, Key, Modifiers, Order, Pos2, Sense, Ui, vec2};
use refdesk_core::{Extra, Item, Pt, document::Comment};
use refdesk_engine::board::By;
use refdesk_ui::Tool;
use std::collections::HashMap;

/// Drawn at once.
const PINS: usize = 200;
const RADIUS: f32 = 13.;
const WIDTH: f32 = 290.;

#[derive(Default)]
pub(super) struct Comments {
    /// The one that is open.
    open: Option<u64>,
    /// One that the person begins, which is not on the board yet.
    new: Option<Comment>,
    /// The field for it has to be ready to type in.
    fresh: bool,
    /// What is typed in the one or the other.
    answer: String,
}

impl Comments {
    fn on(id: u64) -> Self {
        Self {
            open: Some(id),
            ..Self::default()
        }
    }
}

pub(super) fn field() -> egui::Id {
    egui::Id::unique("comment_answer")
}

enum Press {
    Open(u64),
    Close,
    Pin,
    Answer(u64),
    Done(u64),
}

impl BoardApp {
    /// Who wrote part `n` of a comment, as the rest of the window calls it, and in
    /// which color while it is open.
    pub(super) fn by(&self, comment: &Comment, n: usize) -> (String, Option<usize>) {
        let name = &comment.thread[n].by;
        match self.company.author(comment.id, n) {
            _ if name.is_empty() => ("You".into(), None),
            Some((called, id)) => (who(&called).into(), self.company.color(&id)),
            None => (who(name).into(), None),
        }
    }

    /// The first words, for a list and for screen readers.
    pub(super) fn brief(&self, comment: &Comment) -> String {
        let Some(first) = comment.thread.first() else {
            return "Comment".into();
        };
        let mut text: String = first.text.chars().take(60).collect();
        if text.len() < first.text.len() {
            text.push('…');
        }
        format!("{}: {}", self.by(comment, 0).0, text.replace('\n', " "))
    }

    /// Whether something else has the board.
    fn quiet(&self) -> bool {
        self.widget.busy()
            || self.widget.editing()
            || self.leaving()
            || self.widget.tools.tool() == Tool::Crop
    }

    /// Escape, before the board takes it.
    pub(super) fn close_comment(&mut self, ctx: &egui::Context) {
        let new = self.comments.new.is_some() && !self.hidden;
        if (self.comments.open.is_some() || new)
            && !self.quiet()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.comments = Comments::default();
        }
    }

    /// Begin a comment on item `on` at a point of the board, or else on the board.
    pub(super) fn new_comment(&mut self, on: Option<u64>, at: Pt) {
        let board = lock(&self.board);
        let item = on.and_then(|id| board.get(id));
        // Where on the item, as that can move before the words are there.
        let uv = item.map(|item| {
            let [x, y, w, h] = item.outline();
            let part = |v: f64, side: f64| match side > 0. {
                true => (v / side).clamp(0., 1.),
                false => 0.5,
            };
            [part(at[0] - x, w), part(at[1] - y, h)]
        });
        let new = Comment {
            id: 0,
            at,
            on: item.map(|item| item.id),
            uv,
            done: false,
            thread: Vec::new(),
            extra: Extra::default(),
        };
        drop(board);
        let before = std::mem::take(&mut self.comments);
        self.comments = Comments {
            // One that was begun can be put elsewhere.
            answer: before.new.map_or_else(String::new, |_| before.answer),
            new: Some(new),
            fresh: true,
            open: None,
        };
    }

    /// `/` begins a comment where the pointer is, and `J` shows or hides the pane.
    pub(super) fn comment_keys(&mut self, ctx: &egui::Context) {
        let pressed = |key, letter| {
            let pressed = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
            if pressed {
                // The letter itself would be typed into the field.
                ctx.input_mut(|i| {
                    i.events
                        .retain(|e| !matches!(e, egui::Event::Text(t) if t == letter));
                });
            }
            pressed
        };
        if pressed(Key::J, "j") {
            self.toggle_pane();
            ctx.request_repaint();
        }
        if pressed(Key::Slash, "/") {
            self.hidden = false;
            // Or a tool that is in use would have the next click.
            self.widget.tools.set_tool(Tool::Select);
            let board = self.widget.rect();
            let pointer = ctx.input(|i| i.pointer.latest_pos());
            match pointer.filter(|p| board.contains(*p)) {
                Some(at) => self.comment_at(self.board_point(at)),
                None => self.comment_here(None),
            }
            ctx.request_repaint();
        }
    }

    /// The point of the board at a point of the window.
    pub(super) fn board_point(&self, at: Pos2) -> Pt {
        self.widget.area().world(lock(&self.board).doc.view, at)
    }

    /// The one that the person begins, beside its spot.
    fn new_bubble(&mut self, ctx: &egui::Context) {
        let Some(new) = self.comments.new.clone() else {
            return;
        };
        if self.hidden || self.quiet() {
            return;
        }
        let board = lock(&self.board);
        let spot = new.spot(&board.doc.items);
        let at = self.widget.area().at(board.doc.view, spot);
        drop(board);
        let area = self.widget.rect();
        mark_spot(ctx, area, at);
        let press = self.thread(ctx, &new, at, area);
        if std::mem::take(&mut self.comments.fresh) {
            ctx.memory_mut(|m| m.request_focus(field()));
            // The field takes letters from the frame after its next one, and a window
            // at rest would draw that only for the first letter.
            ctx.request_repaint();
        }
        self.pressed(ctx, press);
    }

    /// Marks for the comments that are not done, and the open one beside its
    /// mark.
    pub(super) fn comments(&mut self, ctx: &egui::Context) {
        self.new_bubble(ctx);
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
            let words = self.brief(comment);
            let last = comment.thread.iter().rposition(|m| !m.by.is_empty());
            let color = last.and_then(|n| self.by(comment, n).1);
            let look = (chosen, !quiet, color);
            if pin(ctx, comment, words, spots[&comment.id], look) {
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
        // The AI that hears of what is written here while it works.
        let mut to = None;
        let mut pinned = false;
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
                        let comment = board.doc.comments.iter().find(|c| c.id == id);
                        to = comment.and_then(|c| self.company.answers(c));
                        self.desk.commented(&board, to.clone());
                        self.comments.answer.clear();
                    }),
                }
            }
            Press::Pin => {
                let text = self.comments.answer.trim().to_owned();
                let mut board = lock(&self.board);
                match &self.comments.new {
                    Some(new) if !text.is_empty() => {
                        let at = new.spot(&board.doc.items);
                        // The item may be gone by now.
                        let on = new.on.filter(|id| board.get(*id).is_some());
                        board.add_comment(on, at, &text, By::PERSON).map(|_| {
                            to = self.company.at_work();
                            self.desk.commented(&board, to.clone());
                            self.comments = Comments::default();
                            self.connect.copied = None;
                            pinned = true;
                        })
                    }
                    _ => {
                        self.comments.fresh = true;
                        Ok(())
                    }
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
        if pinned && !self.has_pane() {
            // The pane says it too.
            let works = |ai: &Seen| ai.doing == Doing::Working && to.as_ref() == Some(&ai.id);
            self.toast
                .show(match self.company.ais().into_iter().find(works) {
                    Some(ai) => format!("{} hears of it with its next step", who(&ai.called)),
                    None => format!("Now tell your AI: “{}”", assistants::WORDS),
                });
        }
        if let Some(id) = to {
            // It may have been closed just now.
            self.host.closed(&id);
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
        let new = comment.thread.is_empty();
        // Below the dot of a new one where there is no room beside it.
        let down = match new && area.width() < 2. * WIDTH {
            true => RADIUS + 6.,
            false => -RADIUS,
        };
        egui::Area::new(egui::Id::unique("comment").with(comment.id))
            .order(Order::Middle)
            .sense(Sense::CLICK)
            .pivot(pivot)
            .constrain_to(area)
            .fixed_pos(at + vec2(side, down))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(10.)
                    .show(ui, |ui| {
                        ui.set_width(WIDTH.min(area.width() - 60.));
                        let height = (area.height() - 140.).clamp(60., 260.);
                        if !new {
                            egui::ScrollArea::vertical()
                                .id_salt("said")
                                .max_height(height)
                                .min_scrolled_height(height)
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    for (n, said) in comment.thread.iter().enumerate() {
                                        let (by, color) = self.by(comment, n);
                                        ui.label(assistants::name_of_ai(ui, &by, color, 12.));
                                        ui.add(egui::Label::new(&said.text).wrap());
                                        ui.add_space(4.);
                                    }
                                });
                        }
                        press = self.answer(ui, (!new).then_some(comment.id));
                    });
            });
        press
    }

    /// The field under the comment `id`, or for a new one.
    fn answer(&mut self, ui: &mut Ui, id: Option<u64>) -> Option<Press> {
        let mut press = None;
        let name = if id.is_some() { "Answer" } else { "Comment" };
        let line = egui::TextEdit::singleline(&mut self.comments.answer)
            .id(field())
            .hint_text(name)
            .char_limit(2000)
            .desired_width(f32::INFINITY);
        let line = ui.add(line).accessible_name(name);
        let entered = line.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.horizontal(|ui| {
            if ui.button("Send").clicked() || entered {
                press = Some(id.map_or(Press::Pin, Press::Answer));
            }
            if let Some(id) = id
                && ui.button("Mark as done").clicked()
            {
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

    pub(super) fn show_comment(&mut self, id: u64) {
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

/// The dot that shows which spot on the board a new comment is about.
fn mark_spot(ctx: &egui::Context, board: egui::Rect, spot: Pos2) {
    let colors = theme::colors(ctx);
    let layer = egui::LayerId::new(Order::Middle, egui::Id::unique("here"));
    let painter = ctx.layer_painter(layer).with_clip_rect(board);
    painter.circle(spot, 5., colors.mark, (2., colors.pale));
}

/// A mark on the board. True when it is clicked. It is open or not, can be clicked
/// or not, and has the color of the AI that wrote there last.
fn pin(
    ctx: &egui::Context,
    comment: &Comment,
    words: String,
    at: Pos2,
    (chosen, on, color): (bool, bool, Option<usize>),
) -> bool {
    let shown = egui::Area::new(egui::Id::unique("pin").with(comment.id))
        .order(Order::Middle)
        .interactable(on)
        .constrain(false)
        .pivot(Align2::CENTER_CENTER)
        .fixed_pos(at)
        .show(ctx, |ui| {
            let sense = if on { Sense::CLICK } else { Sense::empty() };
            let (rect, response) = ui.allocate_exact_size(vec2(2., 2.) * RADIUS, sense);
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
            if let Some(color) = color {
                let at = rect.right_bottom() - vec2(4., 4.);
                painter.circle(at, 4.5, colors.ai(color), (1.5, colors.panel));
            }
            response.on_hover_text(words).clicked()
        });
    shown.inner
}

#[cfg(test)]
mod tests {
    use super::super::menu;
    use super::super::tests::{app, board};
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_engine::board::Board;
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

    fn agent(id: &str) -> Agent {
        Agent {
            id: id.into(),
            name: id.into(),
            folder: None,
        }
    }

    const PIN: &str = "Comment, A command in a terminal: Deeper grip?";

    #[test]
    fn a_comment_can_be_read_answered_and_marked_as_done() {
        let mut w = Window::new();
        let id = w.comment(json!({"op": "comment", "id": 1, "text": "Deeper grip?"}));
        assert!(w.shows("left a comment"));
        w.h.state().host.here(&agent("cli"), true);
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
        assert!(w.shows("yes, vp") && w.h.state().desk.waits());
        // The AI that wrote there hears of it, and once.
        let heard = w.call("board_read", json!({"limit": 0}));
        assert_eq!(heard["person_wrote"], format!("Comment {id}: yes, vp"));
        let again = w.call("board_read", json!({"limit": 0}));
        assert_eq!(again["person_wrote"], Value::Null);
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
    fn a_comment_out_of_sight_is_found_in_the_pane() {
        let mut w = Window::new();
        w.comment(json!({"op": "comment", "x": 90000, "y": 0, "text": "Over here"}));
        assert!(!w.shows("Comment, "));
        w.click("A command in a terminal is working");
        w.click("Show A command in a terminal: Over here");
        assert!(w.shows("Mark as done") && w.h.state().help.is_none());
        assert_eq!(lock(&w.h.state().board).doc.view.center, [90000., 0.]);
    }

    /// Or nobody would read what it answered.
    #[test]
    fn only_the_person_closes_a_comment_and_can_open_it_again() {
        let mut w = Window::new();
        w.comment(json!({"op": "comment", "id": 1, "text": "Deeper grip?"}));
        let id = lock(&w.h.state().board).doc.comments[0].id;
        lock(&w.h.state().board)
            .reply(id, "Yes", By::PERSON)
            .unwrap();
        let host = w.h.state().host.clone();
        let agent = Agent {
            id: "cli".into(),
            name: "Terminal".into(),
            folder: None,
        };
        let edit = |op: Value| {
            let ops = json!({"ops": [op]});
            host.call(&agent, "board_edit", ops, &Stop::default())
        };
        let why = edit(json!({"op": "done", "comment": id})).unwrap_err();
        assert!(why.contains("reply"), "{why}");
        edit(json!({"op": "reply", "comment": id, "text": "It is deeper now"})).unwrap();
        w.h.run();
        w.click(PIN);
        assert!(w.shows("It is deeper now"));
        w.click("Close comment");

        lock(&w.h.state().board).set_done(id, true).unwrap();
        w.h.run();
        assert!(!w.shows("Comment, "));
        w.click("A command in a terminal is working");
        w.click("1 done");
        w.click("Open again A command in a terminal: Deeper grip?");
        assert!(w.shows("It is deeper now") && w.shows("Mark as done"));
        assert!(!lock(&w.h.state().board).doc.comments[0].done);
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

    /// Right-click a point of the board, and begin a comment there.
    fn begin(w: &mut menu::tests::Window, at: [f64; 2]) {
        w.right_click(at);
        w.pick("Comment… /");
        assert!(w.h.ctx.memory(|m| m.has_focus(field())), "ready to type");
    }

    fn write(w: &mut menu::tests::Window, words: &str) {
        w.h.event(egui::Event::Text(words.into()));
        w.h.run();
    }

    #[test]
    fn the_person_pins_a_comment_on_an_item_or_on_the_board() {
        let mut w = menu::tests::Window::new();
        begin(&mut w, [-120., -20.]);
        write(&mut w, "Deeper grip");
        // It is moved meanwhile, and the comment is for the same place on it.
        w.board(|b| {
            b.change(|items| {
                items[1].move_by(50., 0.);
                Ok(())
            })
        })
        .unwrap();
        w.key(Modifiers::NONE, Key::Enter);
        let pinned = |w: &menu::tests::Window, n: usize| {
            w.board(|b| (b.doc.comments[n].clone(), b.doc.comments.len()))
        };
        let (comment, count) = pinned(&w, 0);
        assert_eq!((comment.on, count), (Some(2), 1));
        let [x, y] = w.board(|b| comment.spot(&b.doc.items));
        assert!((x + 70.).abs() < 1. && (y + 20.).abs() < 1., "{x} {y}");
        assert_eq!(comment.thread[0].by, "", "the person");
        assert_eq!(comment.thread[0].text, "Deeper grip");
        // An ordinary one, which can be marked as done.
        assert!(w.h.state().comments.new.is_none(), "closed");
        w.pick("Comment, You: Deeper grip");
        w.pick("Mark as done");
        assert!(pinned(&w, 0).0.done);

        begin(&mut w, [-400., -300.]);
        write(&mut w, "More of these");
        w.pick("Send");
        let (comment, count) = pinned(&w, 1);
        assert_eq!((comment.on, count), (None, 2));
        let [x, y] = comment.at;
        assert!((x + 400.).abs() < 1. && (y + 300.).abs() < 1., "{x} {y}");

        // From the button there is no spot, only the item.
        w.select(&[3]);
        w.pick("Edit");
        w.pick("Comment… /");
        write(&mut w, "Louder");
        // Someone deletes it before the words are there.
        w.board(|b| {
            b.change(|items| {
                items.retain(|i| i.id != 3);
                Ok(())
            })
        })
        .unwrap();
        w.key(Modifiers::NONE, Key::Enter);
        let (comment, count) = pinned(&w, 2);
        assert_eq!((comment.on, count), (None, 3));
        assert_eq!(comment.at, [110., -30.]);
        assert_eq!(w.h.state().error, None);
    }

    #[test]
    fn a_comment_given_up_leaves_nothing_behind() {
        let mut w = menu::tests::Window::new();
        let before = w.board(|b| b.doc.revision);
        let open = |w: &menu::tests::Window| w.h.state().comments.new.is_some();
        for words in ["", "half a"] {
            begin(&mut w, [-120., -20.]);
            write(&mut w, words);
            w.key(Modifiers::NONE, Key::Escape);
            assert!(!open(&w), "{words:?}");
        }
        begin(&mut w, [-400., -300.]);
        w.pick("Close comment");
        assert!(!open(&w));
        // Enter without words sends nothing, and the field stays ready.
        begin(&mut w, [-400., -300.]);
        write(&mut w, "  ");
        for _ in 0..2 {
            w.key(Modifiers::NONE, Key::Enter);
            assert!(open(&w) && w.h.ctx.memory(|m| m.has_focus(field())));
        }
        w.pick("Send");
        assert!(open(&w));
        let after = w.board(|b| (b.doc.revision, b.doc.comments.len()));
        assert_eq!(after, (before, 0));
    }

    #[test]
    fn without_ais_there_is_no_comment_to_pin() {
        let mut w = menu::tests::Window::new();
        begin(&mut w, [-120., -20.]);
        write(&mut w, "Deeper");
        w.h.state_mut().switch_ai(false);
        w.h.run();
        assert!(w.h.query_by_label("Comment").is_none());
        for at in [[-120., -20.], [-400., -300.]] {
            w.right_click(at);
            let names = w.entries();
            assert!(!names.is_empty() && !names.iter().any(|n| n.starts_with("Comment")));
        }
        assert!(w.board(|b| b.doc.comments.is_empty()));
    }

    #[test]
    fn a_board_that_is_only_looked_at_says_why_it_takes_no_comment() {
        let (board, dir) = board();
        board.save().unwrap();
        let root = board.root.clone();
        drop(board);
        let board = Board::open_read_only(&root).unwrap();
        let mut h = app(board, &dir.path().join("live.sock"));
        h.run();
        h.state_mut().new_comment(Some(1), [-200., -50.]);
        h.run();
        h.event(egui::Event::Text("Deeper".into()));
        h.run();
        h.key_press(Key::Enter);
        h.run();
        let error = h.state().error.clone().unwrap_or_default();
        assert!(error.contains("read-only"), "{error}");
        assert!(lock(&h.state().board).doc.comments.is_empty());
        // What was typed can still be copied.
        assert_eq!(h.state().comments.answer, "Deeper");
    }

    /// Click a point of the board, half its units from the middle of the window.
    fn click_at(w: &mut Window, x: f32, y: f32) {
        let at = w.h.state().widget.rect().center() + vec2(x, y);
        for pressed in [true, false] {
            w.h.hover_at(at);
            w.h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        w.h.run();
    }

    fn type_and_send(w: &mut Window, text: &str) {
        assert!(w.h.ctx.memory(|m| m.has_focus(field())), "ready to type");
        w.h.event(egui::Event::Text(text.into()));
        w.h.run();
        w.h.key_press(Key::Enter);
        w.h.run();
    }

    #[test]
    fn the_button_and_the_key_pin_a_comment_where_the_person_points() {
        let mut w = Window::new();
        lock(&w.h.state().board).selection = vec![3];
        w.click("Comment");
        assert!(w.shows("Click what it is about"));
        // The first note, whatever is selected.
        click_at(&mut w, -125., -25.);
        assert_eq!(w.h.state().widget.tools.tool(), Tool::Select, "once");
        type_and_send(&mut w, "Warmer");
        assert!(w.shows("Now tell your AI: “do my comments on the board”"));
        let last = |w: &Window| {
            lock(&w.h.state().board)
                .doc
                .comments
                .last()
                .cloned()
                .unwrap()
        };
        assert_eq!(
            (last(&w).on, &*last(&w).thread[0].text),
            (Some(1), "Warmer")
        );
        assert_eq!(lock(&w.h.state().board).selection, [3]);

        // The key is not typed into the field.
        let at = w.h.state().widget.rect().center() + vec2(200., 150.);
        w.h.hover_at(at);
        w.h.event(egui::Event::Text("/".into()));
        w.h.key_press(Key::Slash);
        w.h.run();
        type_and_send(&mut w, "Empty here");
        assert_eq!((last(&w).on, last(&w).at), (None, [400., 300.]));
        assert_eq!(last(&w).thread[0].text, "Empty here");

        // Escape puts the tool down, and with AIs off there is none.
        w.click("Comment");
        w.h.key_press(Key::Escape);
        w.h.run();
        assert_eq!(w.h.state().widget.tools.tool(), Tool::Select);
        w.click("Comment");
        w.h.state_mut().switch_ai(false);
        w.h.run();
        assert_eq!(w.h.state().widget.tools.tool(), Tool::Select);
        assert!(!w.shows("Comment"));
        w.h.key_press(Key::Slash);
        w.h.run();
        assert!(w.h.state().comments.new.is_none());
    }

    #[test]
    fn an_ai_hears_of_a_comment_only_where_it_is_clear_that_it_is_meant() {
        let mut w = Window::new();
        let told = |w: &Window, ai: &str| {
            let host = &w.h.state().host;
            let args = json!({"limit": 0});
            let reply = host.call(&agent(ai), "board_read", args, &Stop::default());
            reply.unwrap().text[0].contains("person_wrote")
        };
        let pin = |w: &mut Window, text: &str| {
            w.h.state_mut().new_comment(None, [0., 0.]);
            w.h.run();
            type_and_send(w, text);
        };
        told(&w, "One");
        w.h.state().host.here(&agent("One"), true);
        pin(&mut w, "Here");
        assert!(w.shows("One hears of it with its next step"));
        assert!(told(&w, "One") && !told(&w, "One"));
        told(&w, "Two");
        w.h.state().host.here(&agent("Two"), true);
        pin(&mut w, "There");
        assert!(!told(&w, "One") && !told(&w, "Two"), "both work");

        // An answer is for the one that wrote there last.
        let id = lock(&w.h.state().board).doc.comments[0].id;
        let answer = json!({"ops": [{"op": "reply", "comment": id, "text": "Like this?"}]});
        let host = w.h.state().host.clone();
        host.call(&agent("One"), "board_edit", answer, &Stop::default())
            .unwrap();
        w.h.state_mut().show_comment(id);
        w.h.run();
        assert!(w.shows("Like this?"));
        let answers = |w: &mut Window, text: &str| {
            w.h.get_by_label("Answer").focus();
            w.h.run();
            type_and_send(w, text);
        };
        answers(&mut w, "Yes");
        assert!(!told(&w, "Two") && told(&w, "One"));
        // That one closed, it is for the only one that is left.
        w.h.state().host.here(&agent("One"), false);
        w.h.run();
        answers(&mut w, "Hello?");
        assert!(told(&w, "Two"));
    }
}
