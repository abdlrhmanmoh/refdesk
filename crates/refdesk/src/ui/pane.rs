//! The comments on the board, and what the AIs changed, each to take back: in a pane
//! beside the board, where the person wants it. Nothing is written here: a comment is
//! answered at its mark on the board, and an AI is told what to do in its own app.

use super::assistants::name_of_ai;
use super::icons::{bead, cross};
use super::toolbar::Help;
use super::{BoardApp, lock};
use crate::company::Done;
use crate::theme::{self, Pane, Side};
use egui::{
    CentralPanel, CollapsingHeader, Frame, Label, Margin, Panel, Rect, RichText, ScrollArea, Sense,
    Ui, vec2,
};
use refdesk_core::{Item, View, bounds, document::Comment};

/// So many changes are shown, and those before them once asked for.
const SHOWN: usize = 5;
/// The most comments listed, open and done. All of them are on the board.
const LISTED: usize = 100;
/// How much of what was said is shown, in letters.
const WORDS: usize = 200;
/// What is left of the board beside the pane. Where there is less the pane lies over
/// the board.
const BOARD: egui::Vec2 = vec2(320., 180.);
/// From this width on the changes are beside the comments.
const WIDE: f32 = 640.;
/// The most items that are marked one by one.
const MARKED: usize = 200;

/// What was asked for in the pane.
enum Press {
    Undo(u64),
    /// The items of a change.
    Show(u64),
    /// A comment.
    Go(u64),
    Reopen(u64),
    Assistants,
    Close,
}

impl BoardApp {
    pub(super) fn has_pane(&self) -> bool {
        self.look.pane.open && !self.hidden && self.ai()
    }

    pub(super) fn toggle_pane(&mut self) {
        self.look.pane.open = !self.has_pane();
        if self.look.pane.open {
            // There is none in the clean view.
            self.hidden = false;
        }
    }

    /// The pane, in what the bars have left of the window.
    pub(super) fn pane(&mut self, ui: &mut Ui) {
        let mut room = None;
        if self.has_pane() {
            let ctx = ui.ctx().clone();
            let pane = self.look.pane;
            let free = ui.available_rect_before_wrap();
            let (left, least) = match pane.side {
                Side::Bottom => (free.height() - BOARD.y, *Pane::HEIGHT.start()),
                _ => (free.width() - BOARD.x, *Pane::WIDTH.start()),
            };
            let press = match left >= least as f32 {
                true => {
                    let (press, size) = self.beside(ui, pane, left);
                    room = Some((pane.side, size));
                    press
                }
                false => self.over(&ctx, pane, free),
            };
            if let Some(press) = press {
                self.pane_pressed(press);
                // Part of the window has been drawn as it was.
                ctx.request_repaint();
            }
        }
        if self.pane_room != room {
            self.pane_room = room;
            self.widget.hold_still();
        }
    }

    /// The pane as a part of the window, and the room it takes.
    fn beside(&mut self, ui: &mut Ui, pane: Pane, left: f32) -> (Option<Press>, f32) {
        let (panel, size, sizes) = match pane.side {
            Side::Left => (Panel::left("pane_left"), pane.width, Pane::WIDTH),
            Side::Right => (Panel::right("pane_right"), pane.width, Pane::WIDTH),
            Side::Bottom => (Panel::bottom("pane_bottom"), pane.height, Pane::HEIGHT),
        };
        let most = left.min(*sizes.end() as f32);
        let shown = panel
            .resizable(true)
            .default_size((size as f32).min(most))
            .size_range(*sizes.start() as f32..=most)
            .frame(Frame::new().fill(ui.visuals().panel_fill))
            .show(ui, |ui| self.contents(ui));
        let is = shown.response.rect;
        let size = match pane.side {
            Side::Bottom => is.height(),
            _ => is.width(),
        };
        // Kept once the pointer lets go of the edge, and not because the window is small.
        let points = size.round() as u32;
        if !ui.input(|i| i.pointer.any_down()) && size < most && sizes.contains(&points) {
            match pane.side {
                Side::Bottom => self.look.pane.height = points,
                _ => self.look.pane.width = points,
            }
        }
        (shown.inner, size)
    }

    /// The pane over the board, where there is no room beside it.
    fn over(&mut self, ctx: &egui::Context, pane: Pane, free: Rect) -> Option<Press> {
        // Also over the bars where the board is too low for it, as with large controls.
        let room = match free.height() < 240. {
            true => ctx.content_rect(),
            false => free,
        };
        let mut at = room;
        match pane.side {
            Side::Left => at.max.x = at.max.x.min(at.min.x + pane.width as f32),
            Side::Right => at.min.x = at.min.x.max(at.max.x - pane.width as f32),
            Side::Bottom => at.min.y = at.min.y.max(at.max.y - pane.height.max(240) as f32),
        }
        egui::Area::new(egui::Id::unique("pane_over"))
            .order(egui::Order::Foreground)
            .fixed_pos(at.min)
            .role(egui::accesskit::Role::Dialog)
            .accessible_name("Comments")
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
                self.contents(ui)
            })
            .inner
    }

    fn pane_pressed(&mut self, press: Press) {
        let done = match press {
            Press::Undo(step) => {
                self.widget.end_crop();
                lock(&self.board).undo_step(step).map(drop)
            }
            Press::Show(step) => {
                self.show_change(step);
                Ok(())
            }
            Press::Go(id) => {
                self.show_comment(id);
                Ok(())
            }
            Press::Reopen(id) => {
                let done = lock(&self.board).set_done(id, false);
                self.show_comment(id);
                done
            }
            Press::Assistants => {
                self.help = Some(Help::Assistants);
                Ok(())
            }
            Press::Close => {
                self.look.pane.open = false;
                Ok(())
            }
        };
        if let Err(e) = done {
            self.error = Some(format!("{e:#}"));
        }
    }

    fn contents(&mut self, ui: &mut Ui) -> Option<Press> {
        let part = |above: i8, below: i8| {
            Frame::new().inner_margin(Margin {
                left: 10,
                right: 10,
                top: above,
                bottom: below,
            })
        };
        let mut press = None;
        let head = Panel::top("pane_head").show_separator_line(false);
        head.frame(part(8, 6)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Comments").strong());
                let end = egui::Layout::right_to_left(egui::Align::Center);
                ui.with_layout(end, |ui| {
                    if cross(ui, "Close the comments").clicked() {
                        press = Some(Press::Close);
                    }
                    let more = ui.small_button("…").accessible_name("AI assistants");
                    if more.on_hover_text("AI assistants").clicked() {
                        press = Some(Press::Assistants);
                    }
                });
            });
        });
        CentralPanel::default().frame(part(0, 0)).show(ui, |ui| {
            let scroll = |name| ScrollArea::vertical().id_salt(name).auto_shrink(false);
            // The bar to scroll with has a place of its own.
            let beside_bar = |ui: &mut Ui| ui.set_max_width((ui.available_width() - 8.).max(0.));
            if ui.available_width() >= WIDE {
                ui.columns(2, |columns| {
                    scroll("comments").show(&mut columns[0], |ui| {
                        beside_bar(ui);
                        self.all_comments(ui, &mut press);
                    });
                    scroll("changes").show(&mut columns[1], |ui| {
                        beside_bar(ui);
                        self.changes(ui, &mut press);
                    });
                });
            } else {
                scroll("pane").show(ui, |ui| {
                    beside_bar(ui);
                    self.all_comments(ui, &mut press);
                    ui.add_space(6.);
                    self.changes(ui, &mut press);
                });
            }
        });
        press
    }

    /// The open comments, the latest first, then those that are done.
    fn all_comments(&mut self, ui: &mut Ui, press: &mut Option<Press>) {
        let all = lock(&self.board).doc.comments.clone();
        let (done, open): (Vec<&Comment>, Vec<&Comment>) = all.iter().rev().partition(|c| c.done);
        if open.is_empty() {
            ui.weak("Point at something on the board and press / to pin a comment.");
            ui.add_space(6.);
        }
        if open.iter().any(|c| is_for_ai(c)) {
            ui.weak("Tell your AI in its own app:");
            self.words(ui);
            if self.company.ais().is_empty() && ui.button("Connect an AI…").clicked() {
                *press = Some(Press::Assistants);
            }
            ui.add_space(6.);
        }
        for comment in open.iter().take(LISTED) {
            if self.card(ui, comment) {
                *press = Some(Press::Go(comment.id));
            }
            ui.add_space(6.);
        }
        if open.len() > LISTED {
            ui.weak(format!("and {} more on the board", open.len() - LISTED));
        }
        if done.is_empty() {
            return;
        }
        let title = quiet(&format!("{} done", done.len()));
        // The number changes, and it stays as it is.
        let list = CollapsingHeader::new(title).id_salt("done_comments");
        list.show(ui, |ui| {
            for comment in done.iter().take(LISTED) {
                let text = self.brief(comment);
                ui.horizontal_wrapped(|ui| {
                    let button = ui.small_button("Open again");
                    let button = button.accessible_name(format!("Open again {text}"));
                    if button.clicked() {
                        *press = Some(Press::Reopen(comment.id));
                    }
                    ui.label(&text);
                });
            }
        });
    }

    /// A comment with how it began and what was said last. True when it is clicked.
    fn card(&self, ui: &mut Ui, comment: &Comment) -> bool {
        let colors = theme::colors(ui.ctx());
        let shown = Frame::new()
            .fill(colors.field)
            .corner_radius(8.)
            .inner_margin(Margin {
                left: 14,
                right: 10,
                top: 7,
                bottom: 7,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.;
                let count = comment.thread.len();
                for (n, said) in comment.thread.iter().enumerate() {
                    if n > 0 && n + 1 < count {
                        if n == 1 {
                            ui.label(quiet(&format!("{} more", count - 2)));
                        }
                        continue;
                    }
                    let (by, color) = self.by(comment, n);
                    ui.add(Label::new(name_of_ai(ui, &by, color, 12.)).selectable(false));
                    let mut text: String = said.text.chars().take(WORDS).collect();
                    if text.len() < said.text.len() {
                        text.push('…');
                    }
                    let text = RichText::new(text).color(colors.button_text);
                    ui.add(Label::new(text).wrap().selectable(false));
                }
            });
        let at = shown.response.rect;
        let id = ui.scope_id().with(("comment", comment.id));
        let card = ui.interact(at, id, Sense::click());
        let name = format!("Show {}", self.brief(comment));
        card.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        // As its mark on the board: bright while it waits for the person.
        let ink = match is_for_ai(comment) {
            true => colors.answered,
            false => colors.mark,
        };
        let edge = Rect::from_min_size(at.min + vec2(5., 8.), vec2(3., at.height() - 16.));
        ui.painter().rect_filled(edge, 1.5, ink);
        if card.hovered() || card.has_focus() {
            let inside = egui::StrokeKind::Inside;
            ui.painter().rect_stroke(at, 8., (1., colors.weak), inside);
        }
        card.clicked()
    }

    /// What the AIs changed, the latest first.
    fn changes(&self, ui: &mut Ui, press: &mut Option<Press>) {
        let mut done = self.company.done();
        if done.is_empty() {
            return;
        }
        done.reverse();
        ui.label(RichText::new("Changes by AIs").strong());
        // To hide a single one would save nothing.
        let shown = match done.len() - 1 <= SHOWN {
            true => done.len(),
            false => SHOWN,
        };
        let (latest, earlier) = done.split_at(shown);
        let mut point = None;
        for done in latest {
            self.change(ui, done, press, &mut point);
        }
        if !earlier.is_empty() {
            let title = quiet(&format!("{} earlier changes", earlier.len()));
            let list = CollapsingHeader::new(title).id_salt("earlier_changes");
            list.show(ui, |ui| {
                for done in earlier {
                    self.change(ui, done, press, &mut point);
                }
            });
        }
        ui.add_space(6.);
        if let Some(step) = point {
            self.mark_change(ui.ctx(), step);
        }
    }

    /// One change, with a way to take it back while there is one.
    fn change(&self, ui: &mut Ui, done: &Done, press: &mut Option<Press>, point: &mut Option<u64>) {
        let what = done.sentence();
        let board = lock(&self.board);
        let step = done.step.filter(|&step| board.can_undo_step(step));
        let back = done.step.is_some_and(|step| board.is_taken_back(step));
        drop(board);
        ui.horizontal_wrapped(|ui| {
            if let Some(color) = self.company.color(&done.id) {
                bead(ui, theme::colors(ui.ctx()).ai(color));
            }
            let Some(step) = step else {
                let end = if back { " · taken back" } else { "" };
                ui.label(quiet(&format!("{what}{end}")));
                return;
            };
            let link = ui.link(quiet(&what));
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

/// Whether the person had the last word, so that it is for an AI to do.
fn is_for_ai(comment: &Comment) -> bool {
    comment.thread.last().is_some_and(|m| m.by.is_empty())
}

fn quiet(text: &str) -> RichText {
    RichText::new(text).size(12.).weak()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, board};
    use super::*;
    use egui::{Key, Modifiers, vec2};
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_engine::board::By;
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
        fn open(&mut self) {
            let lamp = self.h.state().company.summary().text;
            self.click(&lamp);
        }
        /// A comment of the person on the board.
        fn comment(&mut self, text: &str) -> u64 {
            let mut board = lock(&self.h.state().board);
            let id = board.add_comment(None, [0., 0.], text, By::PERSON).unwrap();
            drop(board);
            self.h.run();
            id
        }
    }

    const ONE: &str = "Undo: Pi added 1 item";
    const BACK: &str = "Pi added 1 item · taken back";

    #[test]
    fn what_ais_changed_is_listed_and_each_can_be_taken_back() {
        let mut w = Window::new();
        w.note("Pi", 0);
        let two = json!([{"op": "transform", "id": 1, "x": 0}, {"op": "delete", "id": 2}]);
        w.call("Pi", "board_edit", json!({"ops": two}));
        w.open();
        let y = |w: &Window, name: &str| w.h.get_by_label(name).rect().top();
        let later = "Undo: Pi changed 1 item and deleted 1";
        assert!(y(&w, later) < y(&w, ONE), "the latest first");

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
        assert_eq!(w.h.state().company.done().len(), 1);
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
        assert_eq!(w.shown("Show Pi: Deeper?"), 1);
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
    fn only_the_latest_changes_are_shown_until_the_others_are_asked_for() {
        let mut w = Window::new();
        for n in 0..6 {
            w.note("Pi", n * 300);
        }
        w.open();
        assert_eq!(w.shown(ONE), 6, "one alone is not hidden");
        for n in 6..9 {
            w.note("Codex", n * 300);
        }
        assert_eq!(w.shown(ONE), 2);
        assert_eq!(w.shown("Undo: Codex added 1 item"), 3);
        w.click("4 earlier changes");
        assert_eq!(w.shown(ONE), 6);
        w.h.get_all_by_label(ONE).last().unwrap().click();
        w.h.run();
        assert_eq!((w.count(), w.shown(BACK)), (11, 1));
        assert!(!lock(&w.h.state().board).doc.items.iter().any(|i| i.id == 4));
    }

    const WORDS: &str = "“do my comments on the board”";

    #[test]
    fn the_comments_are_listed_with_what_to_tell_the_ai() {
        let mut w = Window::new();
        w.h.key_press(Key::J);
        w.h.run();
        assert_eq!(w.shown(WORDS), 0, "there is nothing to do");
        assert_eq!(
            w.shown("Point at something on the board and press / to pin a comment."),
            1
        );
        let first = w.comment("Warmer");
        w.comment("Rounder");
        assert_eq!((w.shown(WORDS), w.shown("Connect an AI…")), (1, 1));
        let y = |w: &Window, name: &str| w.h.get_by_label(name).rect().top();
        assert!(y(&w, "Show You: Rounder") < y(&w, "Show You: Warmer"));

        w.h.get_by_label("Copy").click();
        // The step that has the click also has what was copied.
        let mut copied = false;
        for _ in 0..4 {
            w.h.step();
            let out = &w.h.output().platform_output.commands;
            copied |= out.iter().any(
                |c| matches!(c, egui::OutputCommand::CopyText(t) if t == "do my comments on the board"),
            );
        }
        assert!(copied && w.shown("Copied") == 1);

        // What was said last is shown, and what is between only on the board.
        for text in ["Like this?", "And now?"] {
            let reply = json!({"ops": [{"op": "reply", "comment": first, "text": text}]});
            w.call("Pi", "board_edit", reply);
        }
        assert_eq!(w.shown("Connect an AI…"), 0);
        assert_eq!((w.shown("And now?"), w.shown("Like this?")), (1, 0));
        assert_eq!((w.shown("1 more"), w.shown(WORDS)), (1, 1));
        w.click("Show You: Warmer");
        assert_eq!(w.shown("Like this?"), 1, "at its mark");
        w.click("Mark as done");
        assert_eq!((w.shown("Show You: Warmer"), w.shown("1 done")), (0, 1));
        // Once the AI had the last word on all, it is for the person to look.
        let second = lock(&w.h.state().board).doc.comments[1].id;
        let reply = json!({"ops": [{"op": "reply", "comment": second, "text": "Done"}]});
        w.call("Pi", "board_edit", reply);
        assert_eq!(w.shown(WORDS), 0);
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
        w.h.state().pane_room
    }
    fn field(w: &Window) -> Rect {
        w.h.get_by_label("Close the comments").rect()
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
            w.h.state_mut().look.pane.side = side;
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
            w.click("Close the comments");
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
            let choice = egui::accesskit::Role::ComboBox;
            w.h.get_by_role_and_label(choice, "Comments").click();
            w.h.run();
            w.click(name);
            assert_eq!(pane(&w).unwrap().0.name(), name);
        }
        w.h.state_mut().switch_ai(false);
        w.h.run();
        assert_eq!((pane(&w), w.shown("Comments")), (None, 0));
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
        let width = w.h.state().look.pane.width;
        assert!((395..=405).contains(&width), "{width}");
        assert!(near(item(&w), at));
        assert!(w.h.state().widget.rect().width() < board.width() - 50.);
    }

    #[test]
    fn in_a_narrow_window_the_pane_lies_over_the_board() {
        for side in Side::ALL {
            let mut w = Window::new();
            w.note("Pi", 0);
            w.comment("Warmer");
            w.h.state_mut().look.pane.side = side;
            w.h.set_size(vec2(500., 330.));
            w.h.run();
            let whole = w.h.state().widget.rect();
            w.open();
            assert_eq!((pane(&w), w.h.state().widget.rect()), (None, whole));
            let screen = w.h.ctx.content_rect();
            for name in ["Close the comments", "Copy", "Show You: Warmer"] {
                let at = w.h.get_by_label(name).rect();
                assert!(screen.contains_rect(at), "{side:?}: {name} at {at}");
            }
            w.click("Close the comments");
            assert_eq!(w.shown("Show You: Warmer"), 0);
        }
    }

    #[test]
    fn a_key_opens_and_closes_the_pane() {
        let mut w = Window::new();
        w.h.key_press(Key::J);
        w.h.run();
        assert!(w.h.state().has_pane());
        w.h.key_press(Key::J);
        w.h.run();
        assert!(!w.h.state().has_pane());
        // From the clean view it brings the controls with it.
        w.h.state_mut().hidden = true;
        w.h.key_press(Key::J);
        w.h.run();
        assert!(w.h.state().has_pane());
        w.h.state_mut().switch_ai(false);
        w.h.key_press(Key::J);
        w.h.run();
        assert!(!w.h.state().has_pane());
    }

    #[test]
    fn an_open_pane_at_rest_draws_nothing() {
        let mut w = Window::new();
        w.note("Pi", 0);
        w.comment("Warmer");
        w.open();
        for ai in w.h.state().company.ais() {
            assert_eq!(ai.called, "Pi");
        }
        std::thread::sleep(crate::company::WORKING);
        w.h.run();
        let wait = w.h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        assert!(wait > std::time::Duration::from_millis(500), "{wait:?}");
    }
}
