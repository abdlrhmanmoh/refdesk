//! The AIs, as the person sees them: who is there and what they did, a message
//! for one, and the dialog to connect one, keep them out or take back what they
//! may read. What was said is in `chat.rs`.

use super::chat::Pane;
use super::comments::Comments;
use super::icons::{Icon, cross, dot, lamp};
use super::toolbar::Help;
use super::{BoardApp, lock, width_for};
use crate::company::{Company, Doing, IN, News, Seen, plainly, who, whom};
use crate::host::{MESSAGES, Waiting};
use crate::others::Wish;
use crate::{settings, theme};
use egui::containers::menu::{MenuButton, MenuConfig};
use egui::text::{LayoutJob, TextFormat};
use egui::{CollapsingHeader, Color32, FontId, PopupCloseBehavior, Pos2, RichText, Ui, vec2};
use refdesk_core::Pt;
use refdesk_engine::platform;

/// The message being written to an AI, in the box at a spot on the board or in the
/// pane with the conversation.
#[derive(Default)]
pub(super) struct Ask {
    /// Kept while the box is closed.
    pub(super) text: String,
    open: Option<Open>,
    /// The spot that is meant by "here" in the pane.
    pub(super) here: Option<Pt>,
    /// The field gets the keys in the next frame.
    pub(super) fresh: bool,
    /// The field had them in the last one.
    pub(super) typing: bool,
    pub(super) pane: Pane,
}

impl Ask {
    /// The box over the board is open, which has all the keys.
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

#[derive(Clone, Copy)]
struct Open {
    /// The corner of the box, in the window.
    at: Pos2,
    here: Option<Pt>,
    /// Opened in this frame.
    fresh: bool,
}

pub(super) enum Done {
    /// To this AI, or whichever comes first.
    Send(Option<String>),
    /// Write to this one from now on.
    Pick(String),
    /// To the dialog about the AIs.
    More,
    /// The pane.
    Close,
}

/// What has an AI wait for the person.
const LIVE: &str = "work with me live on the board";

/// What an empty message means.
const LOOK: &str = "Look at what I did";

/// So many AIs that the person has not talked to are listed with the others, and
/// more once asked for.
const FEW: usize = 3;
/// How high a menu of them gets before it scrolls.
const MENU: f32 = 240.;

pub(super) fn field() -> egui::Id {
    egui::Id::unique("ask_ai")
}

fn state_of(doing: Doing) -> &'static str {
    match doing {
        Doing::Listening => "waiting for your message",
        Doing::Working => "working",
        Doing::Here | Doing::Nothing => "connected",
    }
}

/// The light of an AI has its own color, and one that is not known to be open
/// that of what it does.
fn ink_of(doing: Doing, color: Option<usize>, colors: &theme::Colors) -> Color32 {
    match (color, doing) {
        (Some(color), _) => colors.ai(color),
        (None, Doing::Listening) => colors.good,
        (None, Doing::Working) => colors.accent,
        _ => colors.weak,
    }
}

/// What the window calls an AI, in its color, with the folder in another so that
/// nobody takes that for the name of the app.
pub(super) fn name_of_ai(ui: &Ui, called: &str, color: Option<usize>, size: f32) -> LayoutJob {
    let colors = theme::colors(ui.ctx());
    let ink = color.map_or(colors.strong, |color| colors.ai(color));
    let (app, folder) = called.split_at(called.find(IN).unwrap_or(called.len()));
    let mut job = LayoutJob::default();
    for (text, ink) in [(app, ink), (folder, colors.text)] {
        job.append(
            text,
            0.,
            TextFormat::simple(FontId::proportional(size), ink),
        );
    }
    job
}

/// The same with what it does, for a list.
fn row_of(ui: &Ui, ai: &Seen) -> LayoutJob {
    let mut text = name_of_ai(ui, who(&ai.called), ai.color, 13.);
    let weak = ui.visuals().weak_text_color();
    let weak = TextFormat::simple(FontId::proportional(12.), weak);
    text.append(state_of(ai.doing), 8., weak);
    text
}

/// The AIs that are there: first those that the person has talked to, and how many
/// of them are listed at once. `now` is the one that a message would go to.
struct Listed {
    ais: Vec<Seen>,
    first: usize,
}

impl Listed {
    fn new(company: &Company, now: Option<&str>, which: impl Fn(&Seen) -> bool) -> Self {
        let mut ais = company.ais();
        ais.retain(which);
        let first = |ai: &Seen| ai.first || now == Some(&*ai.id);
        // Not by who called last, or they would change places under the pointer.
        ais.sort_by_cached_key(|ai| {
            let is_now = now == Some(&*ai.id);
            (!is_now, !first(ai), ai.called.clone(), ai.id.clone())
        });
        let count = ais.iter().filter(|ai| first(ai)).count();
        let first = match ais.len() - count {
            0..=FEW => ais.len(),
            _ => count,
        };
        Self { ais, first }
    }

    fn show(&self, ui: &mut Ui, mut row: impl FnMut(&mut Ui, &Seen)) {
        let (first, others) = self.ais.split_at(self.first);
        first.iter().for_each(|ai| row(ui, ai));
        if !others.is_empty() {
            let title = RichText::new(format!("{} others", others.len()));
            CollapsingHeader::new(title)
                .id_salt("others")
                .show(ui, |ui| others.iter().for_each(|ai| row(ui, ai)));
        }
    }

    /// The same to choose one.
    fn pick(&self, ui: &mut Ui, now: Option<&str>) -> Option<String> {
        let mut picked = None;
        self.show(ui, |ui, ai| {
            let row = ui.selectable_label(now == Some(&*ai.id), row_of(ui, ai));
            let name = format!("{}, {}", who(&ai.called), state_of(ai.doing));
            if row.accessible_name(name).clicked() {
                picked = Some(ai.id.clone());
                ui.close_kind(egui::UiKind::Menu);
            }
        });
        picked
    }
}

impl BoardApp {
    /// Say what the AIs did since the last frame.
    pub(super) fn poll_assistants(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.desk.took() {
            let name = self.company.name(&id).unwrap_or_default();
            self.toast.show(format!("{} has your message", who(&name)));
        }
        let mut done: Vec<(String, String)> = Vec::new();
        let mut moved = None;
        for news in self.company.take_news() {
            match news {
                News::Changed { by, what } => done.push((by, what)),
                News::Moved {
                    from,
                    selection,
                    to,
                    by,
                } => {
                    self.widget.moved(from, selection, to);
                    moved = Some(by);
                }
            }
        }
        let back = platform::keys("Alt Left goes back");
        match (done.pop(), moved) {
            (Some((by, what)), None) if done.is_empty() => {
                self.toast.show(format!("{} {what}", who(&by)));
            }
            (Some((by, _)), None) => self.toast.show(format!("{} changed the board", who(&by))),
            (Some((by, what)), Some(_)) => {
                let text = format!("{} {what} and moved your view · {back}", who(&by));
                self.toast.show(text);
            }
            (None, Some(by)) => self
                .toast
                .show(format!("{} moved your view · {back}", who(&by))),
            (None, None) => {}
        }
        if let Some(time) = self.company.settles() {
            ctx.request_repaint_after(time);
        }
    }

    /// Who is there. A click goes on to a message, or first to connecting one.
    pub(super) fn who_is_there(&mut self, ui: &mut Ui, compact: bool) {
        let summary = self.company.summary();
        let color = summary.color.filter(|_| !summary.several);
        let ink = ink_of(summary.doing, color, theme::colors(ui.ctx()));
        let text = match self.has_door() {
            true => &*summary.text,
            false => "AI is at your other window",
        };
        let hint = match self.can_ask() {
            true => platform::keys("Chat with the AI   J"),
            false => "AI assistants".into(),
        };
        let lamp = dot(ui, ink, summary.doing, text, compact).on_hover_text(hint);
        if lamp.clicked() {
            self.toggle_pane();
        }
    }

    /// Whether AI assistants are switched on. Without them nothing in the window
    /// speaks of any.
    pub(super) fn ai(&self) -> bool {
        self.ai
    }

    /// Open or close the only door for AIs.
    pub(super) fn switch_ai(&mut self, on: bool) {
        if on == self.ai {
            return;
        }
        self.ai = on;
        if on {
            self.company.switch(true);
            self.open_door();
        } else {
            self.close_door();
            self.comments = Comments::default();
        }
    }

    /// The one switch for all of it, which is remembered.
    pub(super) fn ai_switch(&mut self, ui: &mut Ui) {
        let mut on = self.ai();
        let text = "Allow AI assistants";
        if ui.checkbox(&mut on, text).changed() {
            self.switch_ai(on);
            // The dialog about them goes with them.
            self.help = Some(Help::Settings);
            if let Some(home) = &self.files.home
                && let Err(e) = settings::set_ai(home, on)
            {
                self.error = Some(format!("{e:#}"));
            }
            if let Some(others) = &self.others {
                others.tell_later(Wish::Settings);
            }
            ui.ctx().request_repaint();
        }
    }

    /// Whether there is an AI to write to.
    pub(super) fn can_ask(&self) -> bool {
        self.has_door() && !self.company.ais().is_empty()
    }

    /// Open the box for a message with its corner `at` a point of the window, or go
    /// on in the pane if that is there. `here` is the spot on the board that is meant.
    pub(super) fn ask_at(&mut self, at: Pos2, here: Option<Pt>) {
        self.connect.copied = None;
        if self.has_pane() {
            self.ask.here = here;
            self.ask.fresh = true;
        } else if self.can_ask() {
            let fresh = true;
            self.ask.open = Some(Open { at, here, fresh });
        } else {
            self.help = Some(Help::Assistants);
        }
    }

    /// The box for a message to the AI, where the person asked for it.
    pub(super) fn ask_box(&mut self, ctx: &egui::Context) {
        let Some(Open { at, here, fresh }) = self.ask.open else {
            return;
        };
        let board = self.widget.rect();
        if let Some(here) = here {
            // The view can move under the box.
            let spot = self.widget.area().at(lock(&self.board).doc.view, here);
            mark_spot(ctx, board, spot);
        }
        // Over the bars where the board is too low for it, as with large controls.
        let room = match board.height() < 240. {
            true => ctx.content_rect(),
            false => board,
        };
        let mut done = None;
        // The list of AIs is closed by itself first.
        let picking = egui::Popup::is_any_open(ctx);
        let above = here.is_none();
        let shown = egui::Area::new(egui::Id::unique("ask_box"))
            .order(egui::Order::Foreground)
            .pivot(match above {
                true => egui::Align2::LEFT_BOTTOM,
                false => egui::Align2::LEFT_TOP,
            })
            .fixed_pos(at + if above { vec2(0., -8.) } else { vec2(12., 12.) })
            .constrain_to(room.shrink(8.))
            .role(egui::accesskit::Role::Dialog)
            .accessible_name("Message to the AI")
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(10.)
                    .show(ui, |ui| {
                        ui.set_width(300_f32.min(board.width() - 40.));
                        done = self.ask_head(ui, false);
                        done = self.ask_field(ui, here.is_some()).or(done.take());
                    });
            });
        if fresh {
            self.type_here(ctx);
            if let Some(open) = &mut self.ask.open {
                open.fresh = false;
            }
        } else {
            let outside = ctx.input(|i| {
                let at = i.pointer.any_pressed().then(|| i.pointer.interact_pos());
                at.flatten()
                    .is_some_and(|p| !shown.response.rect.contains(p))
            });
            // What was typed is still there the next time.
            if !picking && (outside || ctx.input(|i| i.key_pressed(egui::Key::Escape))) {
                self.ask.open = None;
                ctx.request_repaint();
            }
        }
        match done {
            Some(Done::Pick(id)) => {
                self.company.focus(&id);
                // On with the message.
                let fresh = true;
                self.ask.open = Some(Open { at, here, fresh });
                ctx.request_repaint();
            }
            Some(Done::Send(to)) => {
                self.send(ctx, here, to);
                self.ask.open = None;
            }
            Some(Done::More) => {
                self.ask.open = None;
                self.help = Some(Help::Assistants);
                ctx.request_repaint();
            }
            Some(Done::Close) | None => {}
        }
    }

    /// Give the keys to the field for the message.
    pub(super) fn type_here(&self, ctx: &egui::Context) {
        ctx.memory_mut(|m| m.request_focus(field()));
        // The field takes letters from the frame after its next one, and a
        // window at rest would draw that only for the first letter.
        ctx.request_repaint();
    }

    /// Send what was typed to this AI, or to whichever comes first.
    pub(super) fn send(&mut self, ctx: &egui::Context, here: Option<Pt>, to: Option<String>) {
        if let Some(id) = &to {
            self.company.focus(id);
        }
        let text = std::mem::take(&mut self.ask.text);
        let number = self.desk.ask(&lock(&self.board), &text, here, to.clone());
        self.wrote_to(to);
        let text = match text.trim() {
            "" => LOOK,
            text => text,
        };
        self.company.hear(text, Some(number));
        // What the AI said before that has been read.
        self.company.put_away();
        ctx.request_repaint();
    }

    /// Something of the person is for this AI now.
    pub(super) fn wrote_to(&self, id: Option<String>) {
        if let Some(id) = id {
            self.company.write_to(&id);
            // It may have been closed just now.
            self.host.closed(&id);
        }
    }

    /// Whom the message is for and what that AI does. `pane` is for the one that can
    /// be closed.
    pub(super) fn ask_head(&mut self, ui: &mut Ui, pane: bool) -> Option<Done> {
        let mut done = None;
        let summary = self.company.summary();
        let doing = summary.doing;
        let ink = ink_of(doing, summary.color, theme::colors(ui.ctx()));
        let to = match &summary.name {
            Some(name) => format!("To {}", whom(name)),
            None => "To the next AI that looks".into(),
        };
        let now = summary.to.as_deref();
        let open = Listed::new(&self.company, now, |ai| ai.open);
        let mut picked = None;
        ui.horizontal(|ui| {
            lamp(ui, ink, doing);
            ui.scope(|ui| {
                // A long name leaves the buttons at the end where they are.
                let end = if pane { 62. } else { 32. };
                ui.set_max_width((ui.available_width() - end).max(0.));
                match &open.ais[..] {
                    [_, _, ..] => picked = pick_ai(ui, &to, &open, now),
                    _ => drop(ui.add(egui::Label::new(RichText::new(&to).strong()).wrap())),
                }
            });
            let end = egui::Layout::right_to_left(egui::Align::Center);
            ui.with_layout(end, |ui| {
                if pane && cross(ui, "Close the chat").clicked() {
                    done = Some(Done::Close);
                }
                let more = ui.small_button("…").accessible_name("AI assistants");
                if more.on_hover_text("AI assistants").clicked() {
                    done = Some(Done::More);
                }
            });
        });
        if let Some(id) = picked {
            done = Some(Done::Pick(id));
        }
        match doing {
            Doing::Working => drop(ui.weak("Working. It reads this after its next step.")),
            Doing::Here => self.say_live(ui, "Not listening. Tell it in its app:"),
            Doing::Listening if pane => drop(ui.weak("Listening.")),
            Doing::Nothing if summary.name.is_none() => {
                self.say_live(ui, "No AI at the board. If yours is connected, tell it:");
            }
            Doing::Listening | Doing::Nothing => {}
        }
        done
    }

    /// The field for the message and what it means, and the button that sends it.
    pub(super) fn ask_field(&mut self, ui: &mut Ui, here: bool) -> Option<Done> {
        let mut done = None;
        // Enter sends, so a new line takes Shift.
        let shift_enter = egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter);
        // It grows with the words, up to so many lines.
        let lines = 6. * ui.text_style_height(&egui::TextStyle::Body) + 8.;
        let text = egui::ScrollArea::vertical()
            .id_salt("message")
            .max_height(lines)
            .show(ui, |ui| {
                let text = egui::TextEdit::multiline(&mut self.ask.text)
                    .id(field())
                    .hint_text("What should it do?")
                    .return_key(shift_enter)
                    .char_limit(1000)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY);
                ui.add(text).accessible_name("Message to the AI")
            });
        let text = text.inner;
        let entered =
            text.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
        let chosen = lock(&self.board).selection.len();
        let this = match chosen {
            0 => "",
            1 => "“This” is what you selected.",
            _ => "“These” are what you selected.",
        };
        let spot = if here { "“Here” is the dot." } else { "" };
        let means = [this, spot].join(" ");
        if !means.trim().is_empty() {
            ui.horizontal(|ui| {
                ui.scope(|ui| {
                    ui.set_max_width((ui.available_width() - 28.).max(0.));
                    ui.add(egui::Label::new(RichText::new(means.trim()).weak()).wrap());
                });
                // The box at the spot goes with it.
                if here && self.ask.here.is_some() && cross(ui, "Forget the dot").clicked() {
                    self.ask.here = None;
                }
            });
        }
        let to = self.company.summary().to;
        ui.horizontal_wrapped(|ui| {
            // An empty message is a question of its own.
            let send = match self.ask.text.trim() {
                "" => LOOK,
                _ => "Send",
            };
            let full = self.desk.is_full();
            let send = ui.add_enabled(!full, egui::Button::new(send));
            if send.clicked() || entered && !full {
                // The one that this box has named.
                done = Some(Done::Send(to));
            }
            ui.weak(match full {
                true => format!("{MESSAGES} messages wait already."),
                false => "Enter sends".into(),
            });
        });
        done
    }

    /// The person's messages that no AI has shown to have, and the latest from one.
    pub(super) fn messages(&mut self, ui: &mut Ui) {
        let mut mail = self.desk.mail();
        if self.has_pane() {
            // The conversation says so itself, but for what the person has to decide.
            mail.waiting.retain(|w| w.closed.is_some());
            mail.sent.clear();
        }
        if !(mail.waiting.is_empty() && mail.sent.is_empty()) {
            let named = |id: Option<&String>| {
                let name = id.and_then(|id| self.company.name(id));
                whom(name.as_deref().unwrap_or_default()).to_owned()
            };
            let mut given = None;
            ui.horizontal_wrapped(|ui| {
                for waiting in &mail.waiting {
                    let text = match (&waiting.closed, waiting.count) {
                        (Some(name), count) => {
                            ui.label(format!("{} has closed.", who(name)));
                            match count {
                                1 => "Who gets your message?".into(),
                                n => format!("Who gets your {n} messages?"),
                            }
                        }
                        (None, 1) => {
                            format!("Your message waits for {}.", named(waiting.to.as_ref()))
                        }
                        (None, n) => {
                            format!("{n} messages wait for {}.", named(waiting.to.as_ref()))
                        }
                    };
                    if let Some(to) = self.hand_over(ui, waiting, text) {
                        given = Some((waiting.to.clone(), to));
                    }
                }
                for to in &mail.sent {
                    ui.weak(format!("Sent to {}.", named(Some(to))))
                        .on_hover_text("It has not answered yet.");
                }
            });
            if let Some((from, to)) = given {
                if let Some(id) = &to {
                    self.company.focus(id);
                }
                self.desk.give(from.as_deref(), to.as_deref());
                self.wrote_to(to);
                ui.ctx().request_repaint();
            }
        }
        let Some((said, before)) = self.company.unread().filter(|_| !self.has_pane()) else {
            return;
        };
        let mut chat = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .small_button("Dismiss")
                .accessible_name("Dismiss the AI's message")
                .clicked()
            {
                self.company.put_away();
            }
            if said.id.as_ref().is_some_and(|id| self.company.is_here(id)) {
                if ui.small_button("Reply").clicked() {
                    chat = Some(said.id.clone());
                }
            }
            if before > 0 {
                if ui.small_button(format!("{before} earlier")).clicked() {
                    chat = Some(None);
                }
            }
            let by = who(said.by.as_deref().unwrap_or_default());
            ui.add(egui::Label::new(format!("{by}: {}", said.text)).wrap());
        });
        if let Some(to) = chat {
            self.open_pane();
            if let Some(id) = to {
                self.company.focus(&id);
            }
        }
    }

    /// What waits, as `text` to click if there is something to choose: another AI,
    /// or none.
    fn hand_over(&self, ui: &mut Ui, waiting: &Waiting, text: String) -> Option<Option<String>> {
        const HOW: &str = "Ask your AI app to look at the board.";
        let from = waiting.to.as_deref();
        let others = Listed::new(&self.company, None, |ai| ai.open && from != Some(&*ai.id));
        if waiting.closed.is_none() && (others.ais.is_empty() || waiting.free == 0) {
            ui.weak(text).on_hover_text(HOW);
            return None;
        }
        let (button, chosen) = choice(ui, egui::Button::new(text).small(), |ui| {
            let to = others.pick(ui, None);
            let drop = match waiting.free {
                1 => "Drop it",
                _ => "Drop them",
            };
            let dropped = ui.button(drop).clicked();
            if dropped {
                ui.close_kind(egui::UiKind::Menu);
            }
            to.map(Some).or(dropped.then_some(None))
        });
        if waiting.closed.is_none() {
            button.on_hover_text(HOW);
        }
        chosen.flatten()
    }

    /// `J` opens and closes the pane with the conversation, and `/` the box for a
    /// message where the pointer is.
    pub(super) fn ask_key(&mut self, ctx: &egui::Context) {
        let pressed = |key, letter| {
            let none = egui::Modifiers::NONE;
            let pressed = ctx.input_mut(|i| i.consume_key(none, key));
            if pressed {
                // The letter itself would be typed into the field.
                ctx.input_mut(|i| {
                    i.events
                        .retain(|e| !matches!(e, egui::Event::Text(t) if t == letter));
                });
            }
            pressed
        };
        if pressed(egui::Key::J, "j") {
            self.toggle_pane();
            ctx.request_repaint();
        }
        if !pressed(egui::Key::Slash, "/") {
            return;
        }
        let board = self.widget.rect();
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        match pointer.filter(|p| board.contains(*p)) {
            Some(at) => {
                let here = self.board_point(at);
                self.ask_at(at, Some(here));
            }
            None => self.ask_at(board.center_bottom() - vec2(150., 0.), None),
        }
        ctx.request_repaint();
    }

    /// The point of the board at a point of the window.
    pub(super) fn board_point(&self, at: Pos2) -> Pt {
        self.widget.area().world(lock(&self.board).doc.view, at)
    }

    /// What the dialog about the AIs shows.
    pub(super) fn assistants(&mut self, ui: &mut Ui) {
        ui.set_width(width_for(ui.ctx(), 460.));
        if !self.has_door() {
            ui.label("AI is connected to your other window.");
            if ui.button("Use AI in this window").clicked() {
                self.take_door();
            }
            ui.add_space(4.);
        }
        let now = self.company.summary().to;
        let there = |ai: &Seen| ai.doing != Doing::Nothing;
        let list = Listed::new(&self.company, now.as_deref(), there);
        let ais = &list.ais;
        if ais.is_empty() && self.has_door() {
            ui.label("No AI at the board.");
            self.say_live(ui, "If yours is connected, tell it:");
        }
        list.show(ui, |ui, ai| {
            let ink = ink_of(ai.doing, ai.color, theme::colors(ui.ctx()));
            ui.horizontal_wrapped(|ui| {
                lamp(ui, ink, ai.doing);
                ui.label(row_of(ui, ai));
            });
        });
        if !ais.is_empty() {
            self.say_live(ui, "To work live, tell your AI:");
        }
        self.ai_switch(ui);

        // What there is to do first comes first.
        if ais.is_empty() {
            self.connecting(ui);
            self.allowed(ui);
        } else {
            self.allowed(ui);
            self.connecting(ui);
        }
    }

    /// The words that have an AI wait for the person, and a way to copy them.
    fn say_live(&mut self, ui: &mut Ui, before: &str) {
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!("{before} “{LIVE}”."));
            if ui.small_button("Copy").clicked() {
                ui.ctx().copy_text(LIVE.into());
                self.connect.copied = Some(LIVE);
            }
            if self.connect.copied == Some(LIVE) {
                ui.colored_label(theme::colors(ui.ctx()).good, "Copied");
            }
        });
    }

    fn allowed(&mut self, ui: &mut Ui) {
        title(ui, "Files AIs may add");
        let mut asks = self.gate.asks();
        let text = "Ask me about files outside the board's folder";
        if ui.checkbox(&mut asks, text).changed() {
            self.gate.set_asks(asks);
            if let Some(home) = &self.files.home
                && let Err(e) = settings::set_asks_files(home, asks)
            {
                self.error = Some(format!("{e:#}"));
            }
            if let Some(others) = &self.others {
                others.tell_later(Wish::Settings);
            }
            ui.ctx().request_repaint();
        }
        if !asks {
            ui.weak("They can add any picture, PDF or 3D model on this computer.");
        }
        let (folders, files) = self.gate.list();
        for path in folders.iter().chain(&files) {
            let name = plainly(&platform::shown(path));
            ui.horizontal_wrapped(|ui| {
                let stop = ui.small_button("Stop allowing");
                if stop
                    .accessible_name(format!("Stop allowing {name}"))
                    .clicked()
                {
                    self.gate.revoke(path);
                    self.desk.revoked(path);
                }
                ui.label(RichText::new(&name).monospace());
            });
        }
    }
}

/// `to` as a menu of the AIs whose apps are `open`. The one that is clicked.
fn pick_ai(ui: &mut Ui, to: &str, open: &Listed, now: Option<&str>) -> Option<String> {
    // The spaces are the room for the mark.
    let button = egui::Button::new(RichText::new(format!("{to}     ")).strong()).wrap();
    let (button, picked) = choice(ui, button, |ui| open.pick(ui, now));
    let ink = ui.style().interact(&button).fg_stroke.color;
    let at = button.rect.right_center() - vec2(12., 0.);
    Icon::Open.paint(ui.painter(), at, 14., ink);
    button.accessible_name(to);
    picked.flatten()
}

/// A button with a list that stays until something in it is chosen.
fn choice<T>(
    ui: &mut Ui,
    button: egui::Button,
    list: impl FnOnce(&mut Ui) -> T,
) -> (egui::Response, Option<T>) {
    let stays = PopupCloseBehavior::CloseOnClickOutside;
    let button = MenuButton::from_button(button).config(MenuConfig::new().close_behavior(stays));
    let (button, shown) = button.ui(ui, |ui| {
        ui.set_width(width_for(ui.ctx(), 290.));
        egui::ScrollArea::vertical()
            .max_height(MENU)
            // At once, or what a click adds to the list would not be seen.
            .min_scrolled_height(MENU)
            .show(ui, list)
            .inner
    });
    (button, shown.map(|shown| shown.inner))
}

/// The dot that shows which spot on the board is meant.
pub(super) fn mark_spot(ctx: &egui::Context, board: egui::Rect, spot: Pos2) {
    let colors = theme::colors(ctx);
    let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("here"));
    let painter = ctx.layer_painter(layer).with_clip_rect(board);
    painter.circle(spot, 5., colors.mark, (2., colors.pale));
}

pub(super) fn title(ui: &mut Ui, text: &str) {
    ui.add_space(10.);
    ui.label(RichText::new(text).strong().size(14.));
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, board};
    use super::*;
    use egui::{Key, Modifiers, vec2};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use refdesk_mcp::{Agent, Host, Reply, Stop};
    use serde_json::{Value, json};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    /// The folder comes first, so that it goes last: the server waits for its
    /// socket when the window closes.
    struct Window {
        h: Harness<'static, BoardApp>,
        dir: tempfile::TempDir,
    }

    /// What follows a # only tells it from another of that name.
    fn agent(ai: &str) -> Agent {
        Agent {
            id: ai.into(),
            name: ai.split('#').next().unwrap_or_default().into(),
            folder: None,
        }
    }

    impl Window {
        fn new() -> Self {
            let (board, dir) = board();
            let mut h = app(board, &dir.path().join("live.sock"));
            h.set_size(vec2(1280., 760.));
            h.run();
            Self { h, dir }
        }
        fn send(
            &self,
            ai: &str,
            tool: &'static str,
            args: Value,
        ) -> JoinHandle<Result<Reply, String>> {
            let host = self.h.state().host.clone();
            let agent = agent(ai);
            thread::spawn(move || {
                let stop = Stop::default();
                host.ask(&agent, tool, &args, &stop)?;
                host.call(&agent, tool, args, &stop)
            })
        }
        fn call(&mut self, ai: &str, tool: &'static str, args: Value) -> Result<Value, String> {
            let done = self.send(ai, tool, args).join().unwrap();
            // An area is first measured, then drawn.
            self.h.step();
            self.h.step();
            done.map(|r| serde_json::from_str(&r.text[0]).unwrap())
        }
        /// The app of this AI is opened or closed.
        fn here(&mut self, ai: &str, there: bool) {
            if there {
                drop(self.h.state().company.enter(&agent(ai), false));
            }
            self.h.state().host.here(&agent(ai), there);
            self.h.run();
        }
        /// Write to the AI from a key over the board.
        fn slash(&mut self) {
            let middle = self.h.state().widget.rect().center();
            self.h.hover_at(middle + vec2(100., -50.));
            self.h.key_press(Key::Slash);
            self.h.run();
        }
        fn send_words(&mut self, words: &str) {
            self.h.event(egui::Event::Text(words.into()));
            self.h.run();
            self.h.key_press(Key::Enter);
            self.h.run();
        }
        fn right_click(&mut self, at: Pos2) {
            self.h.hover_at(at);
            for pressed in [true, false] {
                self.h.event(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
            self.h.run();
        }
        /// The name in the box is a menu.
        fn has_menu(&self) -> bool {
            let mut buttons = self.h.query_all_by_role(egui::accesskit::Role::Button);
            buttons.any(|b| {
                b.accesskit_node()
                    .label()
                    .is_some_and(|l| l.starts_with("To "))
            })
        }
        /// What this AI is told the next time it looks.
        fn heard(&mut self, ai: &str) -> Value {
            self.call(ai, "board_read", json!({"limit": 0})).unwrap()
        }
        fn shows(&self, part: &str) -> bool {
            self.h.query_all_by_label_contains(part).next().is_some()
        }
        fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
            let limit = Instant::now() + Duration::from_secs(20);
            while !done(self) {
                assert!(Instant::now() < limit, "never happened: {what}");
                thread::sleep(Duration::from_millis(1));
                self.h.step();
            }
        }
        fn click(&mut self, name: &str) {
            self.h.get_by_label(name).click();
            self.h.run();
        }
    }

    fn note(x: i32) -> Value {
        json!({"ops": [{"op": "note", "x": x, "y": 400, "text": "hi"}]})
    }

    #[test]
    fn a_message_goes_to_the_ai_the_window_names() {
        let mut w = Window::new();
        assert!(w.shows("No AI at the board"));
        let watch = w.send("Codex", "board_watch", json!({"seconds": 20}));
        w.until("listening", |w| w.shows("Codex is listening"));
        // The key opens the box where the pointer is, and is not typed into it.
        let middle = w.h.state().widget.rect().center();
        w.h.hover_at(middle + vec2(100., -50.));
        w.h.event(egui::Event::Text("/".into()));
        w.h.key_press(Key::Slash);
        w.h.run();
        assert_eq!(w.h.state().ask.text, "");
        assert!(w.shows("To Codex") && w.shows("“Here” is the dot."));
        w.h.event(egui::Event::Text("warmer".into()));
        w.h.run();
        w.h.key_press(Key::Enter);
        w.until("sent", |w| w.shows("Sent to Codex."));
        let reply = watch.join().unwrap().unwrap();
        assert!(!w.shows("Codex has your message"), "nobody knows yet");
        assert!(reply.text[0].contains("warmer"), "{reply:?}");
        // Twice as far on the board, which is at half its size.
        assert!(
            reply.text[0].contains("\"here\":[200.0,-100.0]"),
            "{reply:?}"
        );
        assert!(!w.shows("To Codex"), "sent, so it is gone");
        assert!(!w.shows("Your message waits"));
        w.until("working", |w| w.shows("Codex is working"));
        // The first answer after a wait says it once more, and the next call
        // shows that it arrived.
        let again = w.call("Codex", "board_view", json!({})).unwrap();
        assert_eq!(again["message"], "warmer");
        assert!(w.shows("Sent to Codex.") && !w.shows("Codex has your message"));
        w.call("Codex", "board_view", json!({})).unwrap();
        assert!(w.shows("Codex has your message") && !w.shows("Sent to"));
    }

    #[test]
    fn when_many_messages_wait_the_box_keeps_the_next_one() {
        let mut w = Window::new();
        w.call("Pi", "board_read", json!({})).unwrap();
        let write = |w: &mut Window, text: &str| {
            w.h.key_press(Key::Slash);
            w.h.run();
            w.h.event(egui::Event::Text(text.into()));
            w.h.run();
            w.h.key_press(Key::Enter);
            w.h.run();
        };
        for _ in 0..3 {
            write(&mut w, "more");
        }
        assert!(w.shows("3 messages wait for an AI."));
        for _ in 3..MESSAGES {
            write(&mut w, "more");
        }
        write(&mut w, "one too many");
        assert!(w.shows("10 messages wait already."));
        w.h.get_by_label("Send").click();
        w.h.run();
        assert!(w.h.state().ask.is_open());
        assert_eq!(w.h.state().ask.text, "one too many");
        let read = w.call("Pi", "board_read", json!({})).unwrap();
        assert_eq!(read["message_ids"].as_array().unwrap().len(), MESSAGES);
        w.click("Send");
        assert!(!w.h.state().ask.is_open());
        assert!(w.shows("Your message waits for an AI."));
    }

    #[test]
    fn a_right_click_offers_to_write_once_there_is_an_ai() {
        let mut w = Window::new();
        let right = |w: &mut Window, at: egui::Pos2| {
            w.h.hover_at(at);
            for pressed in [true, false] {
                w.h.event(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
            w.h.run();
        };
        // The first note, and a place with nothing.
        let middle = w.h.state().widget.rect().center();
        let (note, nothing) = (middle + vec2(-125., -25.), middle + vec2(200., 150.));
        right(&mut w, nothing);
        assert!(w.shows("Select all") && !w.shows("Ask AI"));
        w.h.key_press(Key::Escape);
        w.h.run();
        w.call("Codex", "board_read", json!({})).unwrap();
        right(&mut w, nothing);
        w.h.get_by_label_contains("Ask AI here").click();
        w.h.run();
        assert!(w.shows("“Here” is the dot.") && !w.shows("“This”"));
        // What is typed is still there after a click elsewhere.
        w.h.event(egui::Event::Text("darker".into()));
        w.h.run();
        w.h.key_press(Key::Escape);
        w.h.run();
        assert!(!w.h.state().ask.is_open());
        right(&mut w, note);
        w.h.get_by_label_contains("Ask AI about this").click();
        w.h.run();
        assert!(w.shows("“This” is what you selected. “Here” is the dot."));
        assert_eq!(w.h.state().ask.text, "darker");
        w.click("Send");
        let heard = w.call("Codex", "board_read", json!({})).unwrap();
        assert_eq!(heard["message"], "darker");
        assert_eq!(heard["selected"], 1);
        assert_eq!(heard["here"], json!([-250.0, -50.0]));
    }

    #[test]
    fn without_an_ai_the_key_leads_to_connecting_one() {
        let mut w = Window::new();
        w.h.key_press(Key::Slash);
        w.h.run();
        assert!(!w.h.state().ask.is_open() && w.shows("Copy message"));
    }

    #[test]
    fn what_an_ai_says_and_does_is_told_with_its_name() {
        let mut w = Window::new();
        w.call("Codex", "board_edit", note(0)).unwrap();
        assert!(w.shows("Codex added 1 item"));
        w.call("Codex", "board_say", json!({"text": "Which one?"}))
            .unwrap();
        w.call("Pi", "board_say", json!({"text": "This one. ✅"}))
            .unwrap();
        assert!(w.shows("Pi: This one.") && !w.shows("Which one?"));
        w.click("1 earlier");
        assert!(w.shows("Which one?") && w.shows("This one."));
        assert!(!w.shows("Pi: This one."), "in one place only");
        // Escape only leaves the field.
        w.h.key_press(Key::Escape);
        w.h.run();
        assert!(w.shows("This one.") && !w.h.state().ask.typing);
        w.h.key_press(Key::J);
        w.h.run();
        assert!(!w.shows("This one."), "read");
        // What an AI adds or shows is not selected, and the person can go back.
        lock(&w.h.state().board).selection = vec![3];
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>"#;
        w.call("Pi", "board_add_image", json!({"svg": svg, "x": 0, "y": 0}))
            .unwrap();
        let before = lock(&w.h.state().board).doc.view;
        w.call("Pi", "board_focus", json!({"id": 1})).unwrap();
        w.call("Pi", "board_focus", json!({"id": 2})).unwrap();
        assert!(w.shows("Pi moved your view"));
        assert_eq!(lock(&w.h.state().board).selection, [3]);
        w.h.key_press_modifiers(Modifiers::ALT, Key::ArrowLeft);
        w.h.run();
        let after = lock(&w.h.state().board).doc.view;
        assert_eq!((after.center, after.zoom), (before.center, before.zoom));
    }

    #[test]
    fn the_chat_keeps_both_sides_and_stays_open_beside_the_work() {
        let mut w = Window::new();
        w.call("Pi", "board_say", json!({"text": "What shall I draw?"}))
            .unwrap();
        w.click("Pi is working");
        assert!(w.shows("What shall I draw?") && w.shows("To Pi"));
        w.h.event(egui::Event::Text("a tree".into()));
        w.h.run();
        w.h.key_press(Key::Enter);
        w.h.run();
        assert!(w.shows("You") && w.shows("a tree"));
        assert_eq!(w.h.state().ask.text, "");
        let heard = w.call("Pi", "board_read", json!({})).unwrap();
        assert_eq!(heard["message"], "a tree");
        w.call("Pi", "board_say", json!({"text": "Here it is."}))
            .unwrap();
        assert!(w.shows("Here it is.") && !w.shows("Pi: Here it is."));

        // A click on the board leaves it, and the keys are the board's again.
        let middle = w.h.state().widget.rect().center();
        w.h.hover_at(middle + vec2(200., -150.));
        for pressed in [true, false] {
            w.h.event(egui::Event::PointerButton {
                pos: middle + vec2(200., -150.),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        w.h.run();
        w.h.key_press(Key::P);
        w.h.run();
        assert_eq!(
            w.h.state().widget.tools.tool(),
            refdesk_ui::Tool::Pen,
            "not typed"
        );
        w.h.key_press(Key::Escape);
        w.h.run();
        assert!(w.shows("Here it is."), "still open");
        w.click("Pi is working");
        assert!(!w.shows("Here it is.") && !w.h.state().ask.is_open());
    }

    const SWITCH: &str = "Allow AI assistants";

    #[test]
    fn one_switch_ends_everything_about_ais() {
        let mut w = Window::new();
        let home = tempfile::tempdir().unwrap();
        w.h.state_mut().files.home = Some(home.path().to_owned());
        let socket = w.dir.path().join("live.sock");
        let pin = json!({"ops": [{"op": "comment", "id": 1, "text": "Deeper?"}]});
        w.call("Codex", "board_edit", pin).unwrap();
        w.call("Codex", "board_say", json!({"text": "Look here."}))
            .unwrap();
        lock(&w.h.state().board).selection.clear();
        w.h.state()
            .desk
            .ask(&lock(&w.h.state().board), "", None, None);
        let watch = w.send("Pi", "board_watch", json!({"seconds": 20}));
        watch.join().unwrap().unwrap();
        let watch = w.send("Pi", "board_watch", json!({"seconds": 20}));
        w.until("listening", |w| w.shows("Pi is listening"));
        assert!(w.shows("Comment, Codex") && w.shows("Codex: Look here."));

        w.click("Board menu");
        w.h.get_by_label_contains("Settings…").click();
        w.h.run();
        w.click(SWITCH);
        assert!(watch.join().unwrap().unwrap().text[0].contains("stopped"));
        assert_eq!(settings::ai(home.path()), Some(false));
        let revision = lock(&w.h.state().board).doc.revision;
        for (tool, args) in [
            ("board_edit", note(0)),
            ("board_read", json!({})),
            ("board_watch", json!({})),
            ("board_add_image", json!({"path": "/etc/hosts"})),
        ] {
            let why = w.call("Codex", tool, args).unwrap_err();
            assert!(why.contains("switched off"), "{tool}: {why}");
        }
        assert_eq!(lock(&w.h.state().board).doc.revision, revision);
        // Nobody even gets in.
        assert!(refdesk_mcp::call(&socket, "board_read", json!({})).is_err());
        assert!(!socket.exists());
        w.click("Close");
        for word in ["Codex", "Pi", "Comment", "AI"] {
            assert!(!w.shows(word), "{word}");
        }
        w.h.key_press(Key::Slash);
        w.h.run();
        assert!(!w.h.state().ask.is_open() && w.h.state().help.is_none());
        w.click("Board menu");
        assert!(!w.shows("AI assistants"));
        w.h.get_by_label_contains("Settings…").click();
        w.h.run();

        w.click(SWITCH);
        assert_eq!(settings::ai(home.path()), Some(true));
        w.click("Connect an AI…");
        assert!(w.shows("No AI at the board.") && w.shows("Copy message"));
        assert!(w.shows("If yours is connected, tell it: “work with me live on the board”."));
        w.click("Close");
        refdesk_mcp::call(&socket, "board_read", json!({})).unwrap();
        w.h.run();
        assert!(w.shows("Comment, Codex"), "it was kept");
    }

    /// AI is something to choose, so a new window has nothing of it.
    #[test]
    fn a_window_begins_without_any_ai() {
        let (board, dir) = board();
        let socket = dir.path().join("live.sock");
        let at = socket.clone();
        let mut h = Harness::builder()
            .with_size(vec2(1280., 760.))
            .build_eframe(|_| BoardApp::build(board, at, false));
        h.run();
        assert!(!socket.exists());
        assert!(h.query_all_by_label_contains("AI").next().is_none());
        h.key_press_modifiers(Modifiers::SHIFT, Key::Questionmark);
        h.run();
        assert!(h.query_all_by_label_contains("AI").next().is_none());
        h.key_press(Key::Escape);
        h.run();
        for menu in ["Board menu", "Edit"] {
            h.get_by_label(menu).click();
            h.run();
            assert!(
                h.query_all_by_label_contains("AI").next().is_none(),
                "{menu}"
            );
            h.key_press(Key::Escape);
            h.run();
        }
    }

    #[test]
    fn what_an_ai_did_can_be_undone_after_switching_them_off() {
        let mut w = Window::new();
        w.call("Codex", "board_edit", note(0)).unwrap();
        w.h.state_mut().switch_ai(false);
        w.h.run();
        w.click("Undo AI");
        assert_eq!(lock(&w.h.state().board).doc.items.len(), 3);
        assert!(!w.shows("AI"));
    }

    #[test]
    fn an_ai_adds_files_without_waiting_unless_the_person_wants_to_be_asked() {
        let mut w = Window::new();
        let home = tempfile::tempdir().unwrap();
        w.h.state_mut().files.home = Some(home.path().to_owned());
        let pics = tempfile::tempdir().unwrap();
        let picture = pics.path().join("a.png");
        image::RgbaImage::new(8, 6).save(&picture).unwrap();
        w.call("Codex", "board_add_image", json!({"path": picture}))
            .unwrap();
        assert_eq!(lock(&w.h.state().board).doc.items.len(), 4);

        w.h.state_mut().help = Some(Help::Assistants);
        w.h.run();
        w.click("Ask me about files outside the board's folder");
        assert!(settings::asks_files(home.path()));
        w.click("Close");
        let add = w.send("Codex", "board_add_image", json!({"path": picture}));
        w.until("the question", |w| w.h.state().asking.ready);
        w.h.step();
        w.click("Allow this folder");
        w.until("the answer", |_| add.is_finished());
        add.join().unwrap().unwrap();
    }

    #[test]
    fn what_was_allowed_is_listed_and_can_be_taken_back() {
        let mut w = Window::new();
        w.h.state().gate.set_asks(true);
        let pics = tempfile::tempdir().unwrap();
        let picture = pics.path().join("a.png");
        image::RgbaImage::new(8, 6).save(&picture).unwrap();
        let add = w.send("Codex", "board_add_image", json!({"path": picture}));
        w.until("the question", |w| w.h.state().asking.ready);
        w.h.step();
        w.click("Allow this folder");
        w.until("the answer", |_| add.is_finished());
        add.join().unwrap().unwrap();
        w.h.state_mut().help = Some(Help::Assistants);
        w.h.run();
        let folder = platform::shown(&platform::resolve(pics.path()));
        w.click(&format!("Stop allowing {folder}"));
        assert!(!w.shows("Stop allowing"));
        let storage = lock(&w.h.state().board).storage.clone();
        let allowed = w.h.state().gate.allowed(&storage);
        assert!(allowed.open(&picture).is_err());
    }

    #[test]
    fn with_one_ai_there_is_nothing_to_choose() {
        let mut w = Window::new();
        w.here("Pi", true);
        // It called, but nobody knows of an app.
        w.call("Codex", "board_read", json!({})).unwrap();
        w.slash();
        assert!(w.shows("To Codex") && !w.has_menu());
        w.h.key_press(Key::Escape);
        w.h.run();
        w.here("Codex", true);
        w.slash();
        assert!(w.has_menu());
        w.click("To Codex");
        w.here("Codex", false);
        assert!(w.shows("To Pi") && !w.has_menu());
        w.h.key_press(Key::Escape);
        w.h.run();
        assert!(!w.h.state().ask.is_open(), "the menu went with it");
    }

    #[test]
    fn who_is_picked_gets_every_message_until_its_app_is_closed() {
        let mut w = Window::new();
        w.here("Pi", true);
        w.here("Codex", true);
        w.slash();
        w.h.event(egui::Event::Text("warmer".into()));
        w.h.run();
        w.click("To Codex");
        assert!(w.shows("Codex, working") && w.shows("Pi, working"));
        // Only the menu goes, by a key or a click elsewhere.
        w.h.key_press(Key::Escape);
        w.h.run();
        assert!(!w.shows("Pi, working") && w.shows("To Codex"));
        w.click("To Codex");
        w.click("Pi, working");
        assert!(w.shows("To Pi") && !w.shows("Codex, working"));
        assert!(w.shows("Pi is working"), "the bar says the same");
        // Typing goes on where it was.
        w.send_words(", please");
        assert!(w.shows("Your message waits for Pi."));
        assert_eq!(w.heard("Codex")["message"], Value::Null);
        assert_eq!(w.heard("Pi")["message"], "warmer, please");
        assert!(w.shows("Sent to Pi."));
        w.heard("Pi");
        assert!(w.shows("Pi has your message"));

        // One that waits would be the choice otherwise.
        let watch = w.send("Codex", "board_watch", json!({"seconds": 20}));
        w.until("waiting", |w| {
            let ais = w.h.state().company.ais();
            ais.iter().any(|ai| ai.doing == Doing::Listening)
        });
        assert!(w.shows("Pi is working") && !w.shows("Codex is listening"));
        let nothing = w.h.state().widget.rect().center() + vec2(200., 150.);
        w.right_click(nothing);
        w.h.get_by_label_contains("Ask AI here").click();
        w.h.run();
        assert!(w.shows("To Pi"));
        w.h.key_press(Key::Escape);
        w.h.run();
        w.click("Pi is working");
        assert!(w.shows("To Pi"));
        w.send_words("rounder");
        assert!(!watch.is_finished());
        assert_eq!(w.heard("Pi")["message"], "rounder");
        w.click("To Pi");
        assert!(w.shows("Codex, waiting for your message"));
        w.h.key_press(Key::Escape);
        w.h.run();
        // Or what it was told last would be for the next one.
        w.heard("Pi");

        w.here("Pi", false);
        assert!(w.shows("To Codex") && w.shows("Codex is listening"));
        w.here("Pi", true);
        assert!(w.shows("To Codex"), "it was closed since");
        let field = egui::accesskit::Role::MultilineTextInput;
        w.h.get_by_role(field).focus();
        w.h.run();
        w.send_words("thinner");
        assert!(watch.join().unwrap().unwrap().text[0].contains("thinner"));
    }

    #[test]
    fn what_waits_for_one_ai_can_be_given_to_another_or_dropped() {
        let mut w = Window::new();
        w.here("Pi", true);
        w.slash();
        w.send_words("bluer");
        let waits = "Your message waits for Pi.";
        w.click(waits);
        assert!(!w.shows("Drop it"), "there is nobody else");
        w.here("Codex", true);
        w.click(waits);
        assert!(!w.shows("Pi, working"));
        w.click("Codex, working");
        assert!(w.shows("Your message waits for Codex.") && w.shows("Codex is working"));
        assert!(!w.shows("Drop it"));
        assert_eq!(w.heard("Pi")["message"], Value::Null);
        w.click("Your message waits for Codex.");
        w.click("Drop it");
        assert!(!w.shows("waits for"));
        assert_eq!(w.heard("Codex")["message"], Value::Null);
        // The next one is for the AI that the person talks to since.
        w.slash();
        w.send_words("warmer");
        w.slash();
        w.send_words("rounder");
        w.here("Codex", false);
        assert!(w.shows("Codex has closed.") && w.shows("Pi is"));
        // Also beside the conversation, and with nobody there to get it.
        let bar = w.h.state().company.summary().text;
        w.click(&bar);
        assert!(w.shows("Codex has closed."));
        w.here("Pi", false);
        w.click("Who gets your 2 messages?");
        assert!(w.shows("Drop them") && !w.shows("Pi, "));
        w.h.key_press(Key::Escape);
        w.h.run();
        w.h.state_mut().switch_ai(false);
        w.h.run();
        assert!(!w.shows("has closed") && !w.shows("Who gets"));
    }

    #[test]
    fn two_with_one_name_are_told_apart_everywhere() {
        let mut w = Window::new();
        w.here("Claude Code#a", true);
        w.here("Claude Code#b", true);
        w.call("Claude Code#b", "board_edit", note(0)).unwrap();
        assert!(w.shows("Claude Code 2 added 1 item"));
        // They call in turns, and stay who they are.
        w.call("Claude Code#a", "board_say", json!({"text": "Done."}))
            .unwrap();
        assert!(w.shows("Claude Code: Done."));
        let pin = json!({"ops": [{"op": "comment", "id": 1, "text": "Deeper?"}],
            "say": "Look."});
        w.call("Claude Code#b", "board_edit", pin).unwrap();
        assert!(w.shows("Claude Code 2: Look."));
        let comments = lock(&w.h.state().board).doc.comments.clone();
        assert_eq!(
            comments[0].thread[0].by, "Claude Code",
            "as it names itself"
        );
        w.slash();
        w.click("To Claude Code 2");
        w.click("Claude Code, working");
        assert!(w.shows("To Claude Code") && !w.shows("To Claude Code 2"));
        w.send_words("a");
        assert_eq!(w.heard("Claude Code#b")["message"], Value::Null);
        assert_eq!(w.heard("Claude Code#a")["message"], "a");
        assert!(w.shows("Sent to Claude Code."));
        w.heard("Claude Code#a");
        assert!(w.shows("Claude Code has your message"));

        w.h.state().gate.set_asks(true);
        let args = json!({"path": w.dir.path().parent().unwrap().join("x.png")});
        let add = w.send("Claude Code#b", "board_add_image", args);
        w.until("the question", |w| {
            w.shows("Claude Code 2 wants to add a file") && w.h.state().asking.ready
        });
        w.h.step();
        w.click("Don\u{2019}t allow");
        w.until("the answer", |_| add.is_finished());
        w.h.state_mut().help = Some(Help::Assistants);
        w.h.run();
        assert!(w.shows("Claude Code 2"));
        w.click("Close");
        w.here("Claude Code#a", false);
        w.slash();
        assert!(w.shows("To Claude Code 2"), "still that one");
    }

    #[test]
    fn a_question_is_answered_on_the_spot() {
        let mut w = Window::new();
        w.here("Pi", true);
        w.here("Codex", true);
        w.slash();
        w.click("To Codex");
        w.click("Codex, working");
        w.h.key_press(Key::Escape);
        w.h.run();
        w.call("Pi", "board_say", json!({"text": "Which one?"}))
            .unwrap();
        w.click("Reply");
        assert!(w.h.state().has_pane() && w.shows("Which one?"));
        assert!(w.shows("To Pi") && w.shows("Pi is working"));
        w.send_words("the left one");
        assert_eq!(w.heard("Codex")["message"], Value::Null);
        assert_eq!(w.heard("Pi")["message"], "the left one");
        // The person talks to that one now.
        w.click("Pi is working");
        assert!(!w.h.state().ask.is_open() && w.shows("Pi is working"));
        w.slash();
        assert!(w.shows("To Pi"));
        w.h.key_press(Key::Escape);
        w.h.run();

        w.call("Pi", "board_say", json!({"text": "And now?"}))
            .unwrap();
        assert!(w.shows("Reply"));
        w.here("Pi", false);
        assert!(w.shows("Pi: And now?") && !w.shows("Reply"));
    }

    #[test]
    fn the_words_that_have_an_ai_listen_can_be_copied() {
        let mut w = Window::new();
        w.here("Pi", true);
        // Nothing is heard of it for a while: closed, and opened by itself.
        w.h.state().host.here(&agent("Pi"), false);
        w.h.state().host.here(&agent("Pi"), true);
        w.h.run();
        let copy = |w: &mut Window| {
            assert!(!w.shows("Copied"));
            w.h.get_by_label("Copy").click();
            // The step that has the click also has what was copied.
            let mut copied = false;
            for _ in 0..4 {
                w.h.step();
                let out = &w.h.output().platform_output.commands;
                copied |= out.iter().any(
                    |c| matches!(c, egui::OutputCommand::CopyText(t) if t == "work with me live on the board"),
                );
            }
            assert!(copied && w.shows("Copied"));
        };
        w.slash();
        assert!(w.shows("Not listening."));
        copy(&mut w);
        w.click("AI assistants");
        assert!(w.shows("To work live"));
        w.click("Close");
        w.h.state_mut().help = Some(Help::Assistants);
        w.h.run();
        copy(&mut w);
    }

    #[test]
    fn a_small_window_with_the_largest_controls_has_room_for_an_answer() {
        let mut w = Window::new();
        super::super::looks::sized(&mut w.h, 200, vec2(360., 560.));
        w.here("Claude Code#a", true);
        w.here("Claude Code#b", true);
        let text = "Which of the two handles do you mean, the left or the right one?";
        w.call("Claude Code#b", "board_say", json!({"text": text}))
            .unwrap();
        let fits = |w: &Window, name: &str| {
            let (at, screen) = (w.h.get_by_label(name).rect(), w.h.ctx.content_rect());
            assert!(screen.contains_rect(at), "{name} is at {at} in {screen}");
        };
        fits(&w, "Dismiss the AI's message");
        fits(&w, "Reply");
        w.click("Reply");
        fits(&w, "To Claude Code 2");
        fits(&w, "Look at what I did");
        w.click("To Claude Code 2");
        fits(&w, "Claude Code, working");
    }
}
