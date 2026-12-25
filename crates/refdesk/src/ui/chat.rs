//! What the person and the AIs said to each other, with what the AIs changed in
//! between, each to take back: in a pane beside the board, where the person wants it.
//! The message itself is written below, with the same words as in the box for a spot
//! on the board.

use super::assistants::{Done, mark_spot, name_of_ai};
use super::icons::bead;
use super::toolbar::Help;
use super::{BoardApp, lock};
use crate::company::{Kind, Said, sentence, who};
use crate::host::Fates;
use crate::theme::{self, Chat, Side};
use egui::{
    Align, CentralPanel, CollapsingHeader, Frame, Label, Layout, Margin, Panel, Rect, RichText,
    ScrollArea, Ui, vec2,
};
use refdesk_core::{Item, View, bounds};

/// So many changes in a row are shown, and those before them once asked for.
const SHOWN: usize = 3;
/// What is left of the board beside the pane. Where there is less the pane lies over
/// the board.
const BOARD: egui::Vec2 = vec2(320., 180.);
/// At the bottom the field is beside the words from this width on.
const WIDE: f32 = 640.;
/// The most items that are marked one by one.
const MARKED: usize = 200;

/// The pane, as it was drawn last.
#[derive(Default)]
pub(super) struct Pane {
    /// The side it is at and the room it takes from the board.
    room: Option<(Side, f32)>,
    /// How many messages of AIs there were when the person saw the latest.
    seen: usize,
    /// Go to the latest.
    end: bool,
}

enum Press {
    Undo(u64),
    Show(u64),
}

impl BoardApp {
    /// Whether the pane with the conversation is there.
    pub(super) fn has_pane(&self) -> bool {
        self.look.chat.open && !self.hidden && self.ai() && self.has_door()
    }

    pub(super) fn open_pane(&mut self) {
        self.look.chat.open = true;
        self.ask.fresh = true;
        self.ask.pane.end = true;
    }

    /// Open the pane, or close it. Without an AI on to connecting one.
    pub(super) fn toggle_pane(&mut self) {
        if self.has_pane() {
            self.look.chat.open = false;
        } else if self.can_ask() {
            self.connect.copied = None;
            self.open_pane();
        } else {
            self.help = Some(Help::Assistants);
        }
    }

    /// The pane, in what the bars have left of the window.
    pub(super) fn pane(&mut self, ui: &mut Ui) {
        self.ask.typing = false;
        let mut room = None;
        if self.has_pane() {
            let ctx = ui.ctx().clone();
            if let Some(here) = self.ask.here {
                // The view can move under it.
                let spot = self.widget.area().at(lock(&self.board).doc.view, here);
                mark_spot(&ctx, self.widget.rect(), spot);
            }
            let chat = self.look.chat;
            let free = ui.available_rect_before_wrap();
            let (left, least) = match chat.side {
                Side::Bottom => (free.height() - BOARD.y, *Chat::HEIGHT.start()),
                _ => (free.width() - BOARD.x, *Chat::WIDTH.start()),
            };
            let done = match left >= least as f32 {
                true => {
                    let (done, size) = self.beside(ui, chat, left);
                    room = Some((chat.side, size));
                    done
                }
                false => self.over(&ctx, chat, free),
            };
            if std::mem::take(&mut self.ask.fresh) {
                self.type_here(&ctx);
            }
            self.ask.typing = ctx.memory(|m| m.has_focus(super::assistants::field()));
            self.pane_done(&ctx, done);
        } else if !self.look.chat.open {
            self.ask.here = None;
        }
        if self.ask.pane.room != room {
            self.ask.pane.room = room;
            self.widget.hold_still();
        }
    }

    /// The pane as a part of the window, and the room it takes.
    fn beside(&mut self, ui: &mut Ui, chat: Chat, left: f32) -> (Option<Done>, f32) {
        let (panel, size, sizes) = match chat.side {
            Side::Left => (Panel::left("chat_left"), chat.width, Chat::WIDTH),
            Side::Right => (Panel::right("chat_right"), chat.width, Chat::WIDTH),
            Side::Bottom => (Panel::bottom("chat_bottom"), chat.height, Chat::HEIGHT),
        };
        let most = left.min(*sizes.end() as f32);
        let shown = panel
            .resizable(true)
            .default_size((size as f32).min(most))
            .size_range(*sizes.start() as f32..=most)
            .frame(Frame::new().fill(ui.visuals().panel_fill))
            .show(ui, |ui| self.conversation(ui));
        let is = shown.response.rect;
        let size = match chat.side {
            Side::Bottom => is.height(),
            _ => is.width(),
        };
        // Kept once the pointer lets go of the edge, and not because the window is small.
        let points = size.round() as u32;
        if !ui.input(|i| i.pointer.any_down()) && size < most && sizes.contains(&points) {
            match chat.side {
                Side::Bottom => self.look.chat.height = points,
                _ => self.look.chat.width = points,
            }
        }
        (shown.inner, size)
    }

    /// The pane over the board, where there is no room beside it.
    fn over(&mut self, ctx: &egui::Context, chat: Chat, free: Rect) -> Option<Done> {
        // Also over the bars where the board is too low for it, as with large controls.
        let room = match free.height() < 240. {
            true => ctx.content_rect(),
            false => free,
        };
        let mut at = room;
        match chat.side {
            Side::Left => at.max.x = at.max.x.min(at.min.x + chat.width as f32),
            Side::Right => at.min.x = at.min.x.max(at.max.x - chat.width as f32),
            Side::Bottom => at.min.y = at.min.y.max(at.max.y - chat.height.max(240) as f32),
        }
        egui::Area::new(egui::Id::unique("chat_over"))
            .order(egui::Order::Foreground)
            .fixed_pos(at.min)
            .role(egui::accesskit::Role::Dialog)
            .accessible_name("Chat with the AI")
            .show(ctx, |ui| {
                ui.set_min_size(at.size());
                ui.set_max_size(at.size());
                ui.painter().rect(
                    at,
                    0.,
                    ui.visuals().panel_fill,
                    ui.visuals().window_stroke,
                    egui::StrokeKind::Inside,
                );
                self.conversation(ui)
            })
            .inner
    }

    /// What was asked for in the pane.
    fn pane_done(&mut self, ctx: &egui::Context, done: Option<Done>) {
        match done {
            Some(Done::Pick(id)) => {
                self.company.focus(&id);
                // On with the message.
                self.ask.fresh = true;
            }
            Some(Done::Send(to)) => {
                let here = self.ask.here.take();
                self.send(ctx, here, to);
                // The conversation goes on.
                self.ask.fresh = true;
                self.ask.pane.end = true;
            }
            Some(Done::More) => self.help = Some(Help::Assistants),
            Some(Done::Close) => self.look.chat.open = false,
            None => return,
        }
        ctx.request_repaint();
    }

    /// Who is there, what was said, and the field for the next message.
    fn conversation(&mut self, ui: &mut Ui) -> Option<Done> {
        let part = |below: i8| {
            Frame::new().inner_margin(Margin {
                left: 10,
                right: 10,
                top: 8,
                bottom: below,
            })
        };
        let mut done = None;
        if ui.available_width() >= WIDE {
            let wide = (ui.available_width() * 0.4).min(380.);
            Panel::right("chat_field")
                .resizable(false)
                .exact_size(wide)
                .frame(part(8))
                .show(ui, |ui| {
                    ScrollArea::vertical().show(ui, |ui| {
                        done = self.ask_head(ui, true);
                        self.list_comments(ui);
                        ui.add_space(4.);
                        let here = self.ask.here.is_some();
                        done = self.ask_field(ui, here).or(done.take());
                    });
                });
        } else {
            Panel::top("chat_head").frame(part(6)).show(ui, |ui| {
                done = self.ask_head(ui, true);
                self.list_comments(ui);
            });
            Panel::bottom("chat_field").frame(part(8)).show(ui, |ui| {
                let here = self.ask.here.is_some();
                done = self.ask_field(ui, here).or(done.take());
            });
        }
        CentralPanel::default()
            .frame(part(0))
            .show(ui, |ui| self.log(ui));
        done
    }

    /// All that was said, the latest at the bottom.
    fn log(&mut self, ui: &mut Ui) {
        // What an AI says is read here, and not in the bar as well.
        self.company.put_away();
        let said = self.company.said();
        let total = self.company.messages();
        if said.is_empty() {
            self.ask.pane.seen = total;
            ui.weak("Nothing said yet.");
            return;
        }
        let fates = self.desk.fates();
        let latest = said.iter().rev().find_map(|s| s.number);
        let go = std::mem::take(&mut self.ask.pane.end);
        let (mut press, mut point) = (None, None);
        let out = ScrollArea::vertical()
            .id_salt("chat_log")
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                // The bar to scroll with has a place of its own.
                ui.set_max_width((ui.available_width() - 8.).max(0.));
                // Whose name stands above what comes next.
                let mut speaker: Option<&str> = None;
                let runs = said.chunk_by(|a, b| a.is_change() == b.is_change());
                for (n, run) in runs.enumerate() {
                    if run[0].is_change() {
                        ui.push_id(n, |ui| {
                            self.changes(ui, run, speaker, &mut press, &mut point);
                        });
                        continue;
                    }
                    for said in run {
                        let by = said.id.as_deref();
                        match by {
                            Some(_) => self.words(ui, said, speaker == by),
                            None => self.own(ui, said, &fates, latest == said.number),
                        }
                        speaker = by;
                    }
                }
                if go {
                    let end = ui.allocate_response(vec2(1., 1.), egui::Sense::empty());
                    let still = egui::style::ScrollAnimation::none();
                    ui.scroll_to_rect_animation(end.rect, Some(Align::BOTTOM), still);
                }
            });
        let below = out.content_size.y - out.state.clamped_offset().y - out.inner_rect.height();
        if go || below < 8. {
            self.ask.pane.seen = total;
        } else if total > self.ask.pane.seen {
            // The person is reading further up, and stays there.
            let size = vec2(130_f32.min(out.inner_rect.width()), 28.);
            let at = out.inner_rect.center_bottom() - vec2(size.x / 2., size.y + 8.);
            let button = ui.put(
                Rect::from_min_size(at, size),
                egui::Button::new("New messages"),
            );
            if button.clicked() {
                self.ask.pane.end = true;
                ui.ctx().request_repaint();
            }
        }
        if let Some(step) = point {
            self.mark_change(ui.ctx(), step);
        }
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
    fn changes(
        &self,
        ui: &mut Ui,
        run: &[Said],
        speaker: Option<&str>,
        press: &mut Option<Press>,
        point: &mut Option<u64>,
    ) {
        // To hide a single one would save nothing.
        let earlier = match run.len().saturating_sub(SHOWN) {
            1 => 0,
            n => n,
        };
        let (earlier, latest) = run.split_at(earlier);
        let mut each = |ui: &mut Ui, run: &[Said]| {
            for done in run {
                let named = speaker.is_some() && speaker == done.id.as_deref();
                self.change(ui, done, named, press, point);
            }
        };
        if !earlier.is_empty() {
            let title = format!("{} earlier changes", earlier.len());
            let title = RichText::new(title).size(12.).weak();
            CollapsingHeader::new(title).show(ui, |ui| each(ui, earlier));
        }
        each(ui, latest);
        ui.add_space(6.);
    }

    /// One change, with a way to take it back while there is one. Whoever did it is
    /// left out where they were `named` just above.
    fn change(
        &self,
        ui: &mut Ui,
        done: &Said,
        named: bool,
        press: &mut Option<Press>,
        point: &mut Option<u64>,
    ) {
        let what = sentence(done);
        let shown = match named {
            true => capital(&done.text),
            false => what.clone(),
        };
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
                let shown = ui.label(quiet(&format!("{shown}{end}")));
                read_as(&shown, format!("{what}{end}"));
                return;
            };
            let link = ui.link(quiet(&shown)).accessible_name(&*what);
            if link.hovered() {
                *point = Some(step);
            }
            if link.on_hover_text("Show").clicked() {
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

    /// What an AI said, over the whole width, below its name unless that is there.
    fn words(&self, ui: &mut Ui, said: &Said, named: bool) {
        if !named {
            let by = who(said.by.as_deref().unwrap_or_default());
            ui.add_space(4.);
            ui.label(name_of_ai(ui, by, self.color_of(said), 12.));
        }
        ui.add(Label::new(&said.text).wrap().selectable(true));
        ui.add_space(6.);
    }

    /// What the person said, in a box of its own at the right, and what became of it.
    fn own(&self, ui: &mut Ui, said: &Said, fates: &Fates, latest: bool) {
        let colors = theme::colors(ui.ctx());
        let wide = ui.available_width();
        ui.add_space(4.);
        ui.with_layout(Layout::top_down(Align::Max), |ui| {
            ui.set_max_width(wide);
            Frame::new()
                .fill(colors.button)
                .corner_radius(8.)
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_max_width((wide * 0.85 - 20.).max(40.));
                    let text = RichText::new(&said.text).color(colors.button_text);
                    let text = Label::new(text).wrap().selectable(true).halign(Align::Min);
                    read_as(&ui.add(text), format!("You: {}", said.text));
                });
            let is = |of: &[u64]| said.number.is_some_and(|n| of.contains(&n));
            let fate = if is(&fates.waiting) {
                "Waiting"
            } else if is(&fates.sent) {
                "Sent"
            } else if latest && is(&fates.read) {
                "Read"
            } else {
                return;
            };
            ui.label(RichText::new(fate).size(11.).weak());
        });
        ui.add_space(6.);
    }

    /// Mark on the board what a change was about.
    fn mark_change(&self, ctx: &egui::Context, step: u64) {
        let board = lock(&self.board);
        let view = board.doc.view;
        let mut all: Vec<_> = board
            .items_of_step(step)
            .into_iter()
            .map(Item::outline)
            .collect();
        drop(board);
        if all.len() > MARKED {
            all = bounds(all.into_iter()).into_iter().collect();
        }
        let (area, colors) = (self.widget.area(), theme::colors(ctx));
        let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("change"));
        let painter = ctx.layer_painter(layer).with_clip_rect(area.rect);
        for [x, y, width, height] in all {
            let at = Rect::from_two_pos(
                area.at(view, [x, y]),
                area.at(view, [x + width, y + height]),
            );
            painter.rect_stroke(
                at.expand(3.),
                3.,
                (2., colors.mark),
                egui::StrokeKind::Outside,
            );
        }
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

/// Have a screen reader say this for a text that is only clear where it stands.
fn read_as(shown: &egui::Response, words: String) {
    let ctx = &shown.ctx;
    // The name of a text is its value.
    ctx.accesskit_node_builder(shown.id, |node| node.set_value(words));
}

/// With a capital letter first.
fn capital(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next();
    first
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(letters)
        .collect()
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
        fn here(&mut self, ai: &str) {
            let agent = Agent {
                id: ai.into(),
                name: ai.into(),
                folder: None,
            };
            self.h.state().host.here(&agent, true);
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
        assert!(w.h.state().has_pane());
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

    fn pane(w: &Window) -> Option<(Side, f32)> {
        w.h.state().ask.pane.room
    }
    fn field(w: &Window) -> Rect {
        w.h.get_by_label("Message to the AI").rect()
    }
    /// Where the first item is in the window.
    fn item(w: &Window) -> egui::Pos2 {
        let board = lock(&w.h.state().board);
        let [x, y, ..] = board.doc.items[0].bounds;
        w.h.state().widget.area().at(board.doc.view, [x, y])
    }
    fn near(a: egui::Pos2, b: egui::Pos2) -> bool {
        a.distance(b) < 1.
    }

    #[test]
    fn the_pane_is_where_the_person_wants_it_and_the_board_holds_still() {
        let mut w = Window::new();
        w.note("Pi", 0);
        let (at, whole) = (item(&w), w.h.state().widget.rect());
        let lamp = w.h.state().company.summary().text;
        for side in Side::ALL {
            w.h.state_mut().look.chat.side = side;
            w.click(&lamp);
            let (board, field) = (w.h.state().widget.rect(), field(&w));
            assert_eq!(pane(&w).unwrap().0, side);
            assert!(!board.intersects(field), "{side:?}: beside it");
            let free = match side {
                Side::Left => board.right() == whole.right() && field.right() < board.left(),
                Side::Right => board.left() == whole.left() && field.left() > board.right(),
                Side::Bottom => board.top() == whole.top() && field.top() > board.bottom(),
            };
            assert!(free, "{side:?}: {board} of {whole}, {field}");
            assert!(near(item(&w), at), "{side:?} moved it to {}", item(&w));
            w.click("Close the chat");
            assert_eq!((pane(&w), w.h.state().widget.rect()), (None, whole));
            assert!(near(item(&w), at), "{side:?} moved it to {}", item(&w));
        }
    }

    #[test]
    fn the_side_is_chosen_in_the_settings() {
        let mut w = Window::new();
        w.note("Pi", 0);
        w.open();
        w.h.state_mut().help = Some(Help::Settings);
        w.h.run();
        for name in ["Left", "Bottom", "Right"] {
            w.click("AI chat");
            w.click(name);
            assert_eq!(pane(&w).unwrap().0.name(), name);
        }
        w.h.state_mut().switch_ai(false);
        w.h.run();
        assert_eq!((pane(&w), w.shown("AI chat")), (None, 0));
    }

    #[test]
    fn the_edge_can_be_dragged_and_the_size_is_kept() {
        let mut w = Window::new();
        w.note("Pi", 0);
        w.open();
        let at = item(&w);
        let board = w.h.state().widget.rect();
        let edge = board.right_center() + vec2(1., 0.);
        w.h.hover_at(edge);
        w.h.run();
        w.h.drag_at(edge);
        w.h.run();
        w.h.hover_at(edge - vec2(60., 0.));
        w.h.run();
        w.h.drop_at(edge - vec2(60., 0.));
        w.h.run();
        let width = w.h.state().look.chat.width;
        assert!((395..=405).contains(&width), "{width}");
        assert!(near(item(&w), at));
        assert!(w.h.state().widget.rect().width() < board.width() - 50.);
    }

    #[test]
    fn in_a_narrow_window_the_pane_lies_over_the_board() {
        for side in Side::ALL {
            let mut w = Window::new();
            w.call("Pi", "board_say", json!({"text": "Which one?"}));
            w.h.state_mut().look.chat.side = side;
            w.h.set_size(vec2(500., 330.));
            w.h.run();
            let whole = w.h.state().widget.rect();
            w.open();
            // It is as wide as before, and may be higher without the message in the bar.
            assert_eq!(pane(&w), None);
            assert_eq!(w.h.state().widget.rect().width(), whole.width());
            let screen = w.h.ctx.content_rect();
            for name in ["Close the chat", "Look at what I did", "Message to the AI"] {
                let at = w.h.get_by_label(name).rect();
                assert!(screen.contains_rect(at), "{side:?}: {name} at {at}");
            }
            w.click("Close the chat");
            assert_eq!(w.shown("Look at what I did"), 0);
        }
    }

    #[test]
    fn each_message_of_the_person_tells_what_became_of_it() {
        let mut w = Window::new();
        w.note("Pi", 0);
        w.h.key_press(Key::J);
        w.h.run();
        w.h.event(egui::Event::Text("warmer".into()));
        w.h.run();
        w.h.key_press(Key::Enter);
        w.h.run();
        assert_eq!((w.shown("You: warmer"), w.shown("Waiting")), (1, 1));
        w.call("Pi", "board_read", json!({"limit": 0}));
        assert_eq!((w.shown("Waiting"), w.shown("Sent")), (0, 1));
        w.call("Pi", "board_view", json!({}));
        assert_eq!((w.shown("Sent"), w.shown("Read")), (0, 1));
        // One that is dropped was never read.
        w.h.event(egui::Event::Text("colder".into()));
        w.h.run();
        w.h.key_press(Key::Enter);
        w.h.run();
        let state = w.h.state();
        state.desk.give(None, None);
        w.h.run();
        assert_eq!((w.shown("Waiting"), w.shown("Read")), (0, 0));
    }

    #[test]
    fn the_keys_open_and_leave_the_pane_and_a_spot_goes_into_it() {
        let mut w = Window::new();
        w.note("Pi", 0);
        w.h.event(egui::Event::Text("j".into()));
        w.h.key_press(Key::J);
        w.h.run();
        assert!(w.h.state().has_pane());
        w.h.event(egui::Event::Text("jj".into()));
        w.h.run();
        assert_eq!(w.h.state().ask.text, "jj", "only what was typed in it");
        lock(&w.h.state().board).selection = vec![1];
        w.h.key_press(Key::Escape);
        w.h.run();
        assert!(w.h.state().has_pane());
        assert_eq!(lock(&w.h.state().board).selection, [1], "not the board's");
        // Beside the pane there is no second field.
        let middle = w.h.state().widget.rect().center();
        w.h.hover_at(middle);
        w.h.key_press(Key::Slash);
        w.h.run();
        assert!(!w.h.state().ask.is_open() && w.h.state().ask.here.is_some());
        assert_eq!(w.shown("Message to the AI"), 1);
        w.click("Forget the dot");
        assert!(w.h.state().ask.here.is_none());
        w.h.key_press(Key::Escape);
        w.h.run();
        w.h.key_press(Key::J);
        w.h.run();
        assert!(!w.h.state().has_pane());
    }

    #[test]
    fn whoever_reads_further_up_stays_there_until_they_ask_for_the_latest() {
        let mut w = Window::new();
        for n in 0..40 {
            w.call("Pi", "board_say", json!({"text": format!("Line {n}.")}));
        }
        w.open();
        assert_eq!(w.shown("New messages"), 0);
        let inside = |w: &Window, name: &str| {
            let at = w.h.get_by_label(name).rect();
            at.bottom() < field(w).top() && at.top() > w.h.state().widget.rect().top()
        };
        assert!(inside(&w, "Line 39."));
        let over = w.h.get_by_label("Line 39.").rect().center();
        w.h.hover_at(over);
        w.h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: vec2(0., 400.),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        });
        w.h.run();
        assert!(!inside(&w, "Line 39.") && w.shown("New messages") == 0);
        w.call("Pi", "board_say", json!({"text": "The latest."}));
        assert!(!inside(&w, "The latest."));
        w.click("New messages");
        w.h.run();
        assert!(inside(&w, "The latest.") && w.shown("New messages") == 0);
    }

    #[test]
    fn an_open_pane_at_rest_draws_nothing() {
        let mut w = Window::new();
        w.call("Pi", "board_say", json!({"text": "Done."}));
        w.here("Pi");
        w.open();
        w.h.run();
        let wait = w.h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        assert!(wait > std::time::Duration::from_millis(500), "{wait:?}");
    }
}
