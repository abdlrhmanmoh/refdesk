//! The AIs, as the person sees them: who is there and what they did, a message
//! for one, and the dialog to connect one, keep them out or take back what they
//! may read. What was said is in `chat.rs`.

use super::comments::Comments;
use super::icons::{dot, lamp};
use super::toolbar::Help;
use super::{BoardApp, Notice, lock, width_for};
use crate::company::{Doing, News, plainly, who, whom};
use crate::others::Wish;
use crate::{settings, theme};
use egui::{Pos2, RichText, Ui, vec2};
use refdesk_core::Pt;
use refdesk_engine::platform;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The message being written to an AI.
#[derive(Default)]
pub(super) struct Ask {
    /// Kept while the box is closed.
    pub(super) text: String,
    open: Option<Open>,
    typing: bool,
}

impl Ask {
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }
    /// Open with all that was said, beside the work on the board.
    pub(super) fn is_chat(&self) -> bool {
        self.open.is_some_and(|open| open.chat)
    }
    pub(super) fn close(&mut self) {
        self.open = None;
    }
}

#[derive(Clone, Copy)]
struct Open {
    /// The corner of the box, in the window.
    at: Pos2,
    here: Option<Pt>,
    chat: bool,
    /// Opened in this frame.
    fresh: bool,
}

enum Done {
    Send,
    /// To the dialog about the AIs.
    More,
}

/// What an empty message means.
const LOOK: &str = "Look at what I did";

pub(super) fn field() -> egui::Id {
    egui::Id::unique("ask_ai")
}

/// What the person starts this Refdesk with, for an AI app to start too.
fn program() -> PathBuf {
    // Inside an AppImage the program itself is in a folder that goes away.
    let image = std::env::var_os("APPIMAGE").map(PathBuf::from);
    image
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| "refdesk".into())
}

/// The ways to connect an AI: the name of the button, and what it copies.
fn ways(program: &Path) -> [(&'static str, String); 4] {
    let path = platform::shown(program);
    let entry = json!({"mcpServers": {"refdesk": {"command": path, "args": ["mcp"]}}});
    [
        (
            "Copy message for your AI",
            format!(
                "Connect yourself to Refdesk, the reference board app on this computer, so you \
                 can see and edit my open board.\n\
                 Add it to your own MCP settings, for all my projects, as a local (stdio) server \
                 named \"refdesk\". The command is \"{path}\" and its only argument is \"mcp\".\n\
                 Keep my other servers and settings as they are, and change nothing else on my \
                 computer.\n\
                 Then tell me in simple words whether I need to restart or reload you, and what I \
                 can ask you first."
            ),
        ),
        (
            "Claude Code command",
            format!("claude mcp add --transport stdio --scope user refdesk -- \"{path}\" mcp"),
        ),
        (
            "Codex command",
            format!("codex mcp add refdesk -- \"{path}\" mcp"),
        ),
        ("JSON for other apps", format!("{entry:#}")),
    ]
}

fn ago(time: Duration) -> String {
    match time.as_secs() / 60 {
        0 => "less than a minute ago".into(),
        1 => "1 minute ago".into(),
        n @ 2..=59 => format!("{n} minutes ago"),
        60..=119 => "1 hour ago".into(),
        n => format!("{} hours ago", n / 60),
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
        if let Some((by, file)) = self.gate.take_missed() {
            self.notices.retain(|n| !matches!(n, Notice::Missed(_)));
            let file = file.file_name().unwrap_or_default().to_string_lossy();
            self.notices.push(Notice::Missed(format!(
                "{} wanted to add {}, but got no answer in time. Ask it to try again.",
                who(&by),
                plainly(&file),
            )));
        }
        if let Some(time) = self.company.settles() {
            ctx.request_repaint_after(time);
        }
    }

    /// Who is there. A click goes on to a message, or first to connecting one.
    pub(super) fn who_is_there(&mut self, ui: &mut Ui, compact: bool) {
        let summary = self.company.summary();
        let colors = theme::colors(ui.ctx());
        let (ink, text) = match (&summary.listener, summary.working) {
            _ if !self.has_door() => (colors.weak, "AI is at your other window"),
            (Some(_), _) => (colors.good, &*summary.text),
            (None, true) => (colors.accent, &*summary.text),
            _ => (colors.weak, &*summary.text),
        };
        let hint = match self.can_ask() {
            true => "Chat with the AI",
            false => "AI assistants",
        };
        let lamp = dot(ui, ink, text, compact).on_hover_text(hint);
        if lamp.clicked() {
            self.toggle_chat(lamp.rect);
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

    /// Open the box for a message with its corner `at` a point of the window.
    /// `here` is the spot on the board that is meant.
    pub(super) fn ask_at(&mut self, at: Pos2, here: Option<Pt>, chat: bool) {
        if !self.can_ask() {
            self.help = Some(Help::Assistants);
            return;
        }
        self.ask.open = Some(Open {
            at,
            here,
            chat,
            fresh: true,
        });
    }

    /// The box for a message to the AI, where the person asked for it.
    pub(super) fn ask_box(&mut self, ctx: &egui::Context) {
        let Some(open) = self.ask.open else {
            return;
        };
        let Open {
            at,
            here,
            chat,
            fresh,
        } = open;
        let board = self.widget.rect();
        if let Some(here) = here {
            // The view can move under the box.
            let spot = self.widget.area().at(lock(&self.board).doc.view, here);
            let colors = theme::colors(ctx);
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::unique("here"),
            ));
            painter
                .with_clip_rect(board)
                .circle(spot, 5., colors.mark, (2., colors.pale));
        }
        let mut done = None;
        // In the frame before: on Escape egui lets go of the focus at once.
        let typing = self.ask.typing;
        let above = here.is_none();
        let shown = egui::Area::new(egui::Id::unique("ask_box"))
            .order(egui::Order::Foreground)
            .pivot(match above {
                true => egui::Align2::LEFT_BOTTOM,
                false => egui::Align2::LEFT_TOP,
            })
            .fixed_pos(at + if above { vec2(0., -8.) } else { vec2(12., 12.) })
            .constrain_to(board.shrink(8.))
            .role(egui::accesskit::Role::Dialog)
            .accessible_name("Message to the AI")
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(10.)
                    .show(ui, |ui| {
                        let wide = if chat { 340_f32 } else { 300. };
                        ui.set_width(wide.min(board.width() - 40.));
                        if chat {
                            self.chat(ui);
                        }
                        done = self.ask_form(ui, here.is_some());
                    });
            });
        if fresh {
            ctx.memory_mut(|m| m.request_focus(field()));
            // The field takes letters from the frame after its next one, and a
            // window at rest would draw that only for the first letter.
            ctx.request_repaint();
            if let Some(open) = &mut self.ask.open {
                open.fresh = false;
            }
        } else {
            let outside = ctx.input(|i| {
                let at = i.pointer.any_pressed().then(|| i.pointer.interact_pos());
                at.flatten()
                    .is_some_and(|p| !shown.response.rect.contains(p))
            });
            // The conversation stays beside the work on the board, where Escape
            // means something else.
            // What was typed is still there the next time.
            if outside && !chat
                || (typing || !chat) && ctx.input(|i| i.key_pressed(egui::Key::Escape))
            {
                self.ask.open = None;
                ctx.request_repaint();
            }
        }
        self.ask.typing = ctx.memory(|m| m.has_focus(field()));
        match done {
            Some(Done::Send) => {
                let to = self.company.addressee();
                self.desk.ask(&lock(&self.board), &self.ask.text, here, to);
                self.company.hear(match self.ask.text.trim() {
                    "" => LOOK,
                    text => text,
                });
                self.ask.text.clear();
                // A conversation goes on.
                self.ask.open = chat.then_some(Open {
                    fresh: true,
                    ..open
                });
                // What the AI said before that has been read.
                self.company.put_away();
                ctx.request_repaint();
            }
            Some(Done::More) => {
                self.ask.open = None;
                self.help = Some(Help::Assistants);
                ctx.request_repaint();
            }
            None => {}
        }
    }

    fn ask_form(&mut self, ui: &mut Ui, here: bool) -> Option<Done> {
        let mut done = None;
        let summary = self.company.summary();
        let listener = summary.listener;
        let colors = theme::colors(ui.ctx());
        ui.horizontal(|ui| {
            match &listener {
                Some(name) => {
                    lamp(ui, colors.good);
                    ui.strong(format!("To {}", whom(name)));
                }
                None => {
                    let ink = if summary.working {
                        colors.accent
                    } else {
                        colors.weak
                    };
                    lamp(ui, ink);
                    ui.strong(match &summary.near {
                        Some(name) => format!("To {}", whom(name)),
                        None => "To the next AI that looks".into(),
                    });
                }
            }
            let end = egui::Layout::right_to_left(egui::Align::Center);
            ui.with_layout(end, |ui| {
                let more = ui.small_button("…").accessible_name("AI assistants");
                if more.on_hover_text("AI assistants").clicked() {
                    done = Some(Done::More);
                }
            });
        });
        if listener.is_none() && summary.near.is_some() {
            ui.weak(match summary.working {
                true => "Working. It reads this after its next step.",
                false => "Not listening. Tell it in its app: “work with me live on the board”.",
            });
        }
        // Enter sends, so a new line takes Shift.
        let shift_enter = egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter);
        let text = egui::TextEdit::multiline(&mut self.ask.text)
            .id(field())
            .hint_text("What should it do?")
            .return_key(shift_enter)
            .char_limit(1000)
            .desired_rows(2)
            .desired_width(f32::INFINITY);
        let text = ui.add(text).accessible_name("Message to the AI");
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
            ui.weak(means.trim());
        }
        ui.horizontal(|ui| {
            // An empty message is a question of its own.
            let send = match self.ask.text.trim() {
                "" => LOOK,
                _ => "Send",
            };
            if ui.button(send).clicked() || entered {
                done = Some(Done::Send);
            }
            ui.weak("Enter sends");
        });
        done
    }

    /// The person's message that no AI has taken, and the latest from one.
    pub(super) fn messages(&mut self, ui: &mut Ui) {
        // The conversation says so itself.
        if self.desk.kept() && !self.ask.is_chat() {
            let to = self.desk.kept_for();
            let name = to.and_then(|id| self.company.name(&id));
            let to = whom(name.as_deref().unwrap_or_default()).to_owned();
            ui.horizontal_wrapped(|ui| {
                ui.weak(format!("Your message waits for {to}."))
                    .on_hover_text("Ask your AI app to look at the board.");
            });
        }
        let Some((said, before)) = self.company.unread().filter(|_| !self.ask.is_chat()) else {
            return;
        };
        let mut earlier = None;
        ui.horizontal_top(|ui| {
            if ui
                .small_button("Dismiss")
                .accessible_name("Dismiss the AI's message")
                .clicked()
            {
                self.company.put_away();
            }
            if before > 0 {
                let button = ui.small_button(format!("{before} earlier"));
                earlier = button.clicked().then_some(button.rect);
            }
            let by = who(said.by.as_deref().unwrap_or_default());
            ui.add(egui::Label::new(format!("{by}: {}", said.text)).wrap());
        });
        if let Some(button) = earlier {
            self.toggle_chat(button);
        }
    }

    /// `/` opens the box for a message where the pointer is.
    pub(super) fn ask_key(&mut self, ctx: &egui::Context) {
        if !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Slash)) {
            return;
        }
        // The letter itself would be typed into the field.
        ctx.input_mut(|i| {
            i.events
                .retain(|e| !matches!(e, egui::Event::Text(t) if t == "/"));
        });
        let board = self.widget.rect();
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        match pointer.filter(|p| board.contains(*p)) {
            Some(at) => {
                let here = self.board_point(at);
                self.ask_at(at, Some(here), false);
            }
            None => self.ask_at(board.center_bottom() - vec2(150., 0.), None, false),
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
        let colors = theme::colors(ui.ctx());
        let ais = self.company.ais();
        if ais.is_empty() && self.has_door() {
            ui.label("No AI connected yet.");
        }
        for (name, doing) in ais.iter().take(6) {
            let (ink, state) = match doing {
                Doing::Listening => (colors.good, "waiting for your message".to_owned()),
                Doing::Working => (colors.accent, "working".into()),
                Doing::Here => (colors.weak, "connected".into()),
                Doing::Nothing(time) => (colors.weak, format!("last here {}", ago(*time))),
            };
            ui.horizontal(|ui| {
                lamp(ui, ink);
                ui.label(RichText::new(who(name)).strong());
                ui.weak(state);
            });
        }
        if !ais.is_empty() {
            ui.weak("To work live, tell your AI: “work with me live on the board”.");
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

    fn allowed(&mut self, ui: &mut Ui) {
        title(ui, "Files AIs may read");
        ui.label("The board's folder.");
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
                }
                ui.label(RichText::new(&name).monospace());
            });
        }
        ui.weak("Refdesk asks for anything else.");
    }

    fn connecting(&mut self, ui: &mut Ui) {
        title(ui, "Connect an AI");
        ui.label(
            "Paste this message into Claude Code, Codex, OpenCode, Pi or another AI app. It sets \
             itself up.",
        );
        let [message, others @ ..] = ways(&program());
        let mut copy = |ui: &mut Ui, (name, text): (&'static str, String), small: bool| {
            let button = match small {
                true => egui::Button::new(name).small(),
                false => egui::Button::new(name),
            };
            if ui.add(button).clicked() {
                ui.ctx().copy_text(text);
                self.copied = Some(name);
            }
            if self.copied == Some(name) {
                ui.colored_label(theme::colors(ui.ctx()).good, "Copied");
            }
        };
        ui.horizontal_wrapped(|ui| copy(ui, message, false));
        ui.horizontal_wrapped(|ui| {
            ui.weak("Or do it yourself:");
            for way in others {
                copy(ui, way, true);
            }
        });
    }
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
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_mcp::{Agent, Host, Reply, Stop};
    use serde_json::{Value, json};
    use std::thread::{self, JoinHandle};
    use std::time::Instant;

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
        fn send(
            &self,
            ai: &str,
            tool: &'static str,
            args: Value,
        ) -> JoinHandle<Result<Reply, String>> {
            let host = self.h.state().host.clone();
            let agent = Agent {
                id: ai.into(),
                name: ai.into(),
            };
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
        assert!(w.shows("Connect an AI"));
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
        w.until("the toast", |w| w.shows("Codex has your message"));
        let reply = watch.join().unwrap().unwrap();
        assert!(reply.text[0].contains("warmer"), "{reply:?}");
        // Twice as far on the board, which is at half its size.
        assert!(
            reply.text[0].contains("\"here\":[200.0,-100.0]"),
            "{reply:?}"
        );
        assert!(!w.shows("To Codex"), "sent, so it is gone");
        assert!(!w.shows("Your message waits"));
        w.until("working", |w| w.shows("Codex is working"));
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
        assert!(!w.h.state().ask.is_open() && w.shows("Copy message for your AI"));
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
        w.h.key_press(Key::Escape);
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
        assert!(w.shows("No AI connected") && w.shows("Copy message for your AI"));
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
    fn what_was_allowed_is_listed_and_can_be_taken_back() {
        let mut w = Window::new();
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
    fn a_question_that_runs_out_leaves_word() {
        let mut w = Window::new();
        w.h.state().gate.set_patience(Duration::from_millis(300));
        let args = json!({"path": w.dir.path().parent().unwrap().join("x.png")});
        let add = w.send("Codex", "board_add_image", args.clone());
        w.until("the end", |_| add.is_finished());
        assert!(add.join().unwrap().is_err());
        w.until("the notice", |w| w.shows("Codex wanted to add x.png"));
        // Asked again, that is what counts.
        w.h.state().gate.set_patience(Duration::from_secs(20));
        let add = w.send("Codex", "board_add_image", args);
        w.until("the question", |w| w.shows("Codex wants to add a file"));
        assert!(w.shows("The AI stops waiting in"));
        w.h.step();
        assert!(!w.shows("Codex wanted to add"));
        w.until("ready", |w| w.h.state().asking.ready);
        w.h.step();
        w.click("Don\u{2019}t allow");
        w.until("the answer", |_| add.is_finished());
    }

    #[test]
    fn what_is_copied_starts_this_refdesk() {
        let [message, claude, codex, json] = ways(Path::new("/opt/my apps/refdesk")).map(|w| w.1);
        assert!(message.contains("\"/opt/my apps/refdesk\""), "{message}");
        assert!(claude.ends_with("refdesk -- \"/opt/my apps/refdesk\" mcp"));
        assert!(codex.ends_with("refdesk -- \"/opt/my apps/refdesk\" mcp"));
        let json: Value = serde_json::from_str(&json).unwrap();
        let entry = &json["mcpServers"]["refdesk"];
        assert_eq!(entry["command"], "/opt/my apps/refdesk");
        assert_eq!(entry["args"], json!(["mcp"]));
        let mut w = Window::new();
        w.click("Connect an AI");
        w.click("Copy message for your AI");
        assert!(w.shows("Copied"));
    }
}
