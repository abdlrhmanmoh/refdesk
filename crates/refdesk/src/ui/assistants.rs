//! The AIs, as the person sees them: who is there and what they did, a message
//! for one, and the dialog to connect one, keep them out or take back what they
//! may read. Not a chat: an AI answers in its own app.

use super::icons::{dot, lamp};
use super::toolbar::Help;
use super::{BoardApp, Notice, lock};
use crate::company::{Doing, News, who, whom};
use egui::{Color32, RichText, Ui};
use refdesk_core::CORAL;
use refdesk_engine::platform;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

const LISTENING: Color32 = Color32::from_rgb(0x8a, 0xe0, 0xb4);
const QUIET: Color32 = Color32::from_rgb(0x7c, 0x80, 0x86);

pub(super) fn field() -> egui::Id {
    egui::Id::unique("ask_ai")
}

fn coral() -> Color32 {
    Color32::from_hex(CORAL).unwrap_or(Color32::WHITE)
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
                "{} wanted to add {} from another folder, but had no answer in time. Ask it to \
                 try again, then answer here.",
                who(&by),
                super::question::plainly(&file),
            )));
        }
        if let Some(time) = self.company.settles() {
            ctx.request_repaint_after(time);
        }
    }

    /// Who is there, and one line for the AI. Nothing else the person does
    /// calls one.
    pub(super) fn ask_ai(&mut self, ui: &mut Ui) {
        let summary = self.company.summary();
        let compact = ui.available_width() < 420.;
        let to = match &summary.listener {
            Some(name) => format!("Message {}", whom(name)),
            None => "Message to the AI".into(),
        };
        let width = (ui.available_width() - 110.).clamp(80., 230.);
        let line = egui::TextEdit::singleline(&mut self.ask)
            .id(field())
            .hint_text(&to)
            .char_limit(1000)
            .desired_width(width);
        // The hint is gone once something is typed.
        let on = !self.company.paused();
        let line = ui
            .add_enabled(on, line)
            .accessible_name("Message to the AI");
        let entered = line.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let empty = "Sent empty, it means: look at what I did";
        let button = ui.add_enabled(on, egui::Button::new("Ask AI"));
        if button.on_hover_text(empty).clicked() || entered {
            self.desk.ask(&lock(&self.board), &self.ask);
            self.ask.clear();
            // What the AI said before that has been read.
            self.company.put_away();
        }
        // Last, as its width changes, and what is clicked must not move away.
        let ink = match (&summary.listener, summary.working) {
            (Some(_), _) => LISTENING,
            (None, true) => coral(),
            _ => QUIET,
        };
        let hint = match &summary.listener {
            Some(name) => format!("{} gets your next message", who(name)),
            None => "AI assistants: connect one, and see what they may do".into(),
        };
        if dot(ui, ink, &summary.text, compact)
            .on_hover_text(hint)
            .clicked()
        {
            self.help = Some(Help::Assistants);
        }
    }

    /// The person's message that no AI has taken, and the latest from one.
    pub(super) fn messages(&mut self, ui: &mut Ui) {
        if self.desk.kept() {
            ui.horizontal_wrapped(|ui| {
                ui.weak("Your message waits here until an AI looks at the board.")
                    .on_hover_text("Go to your AI app and ask it to look at the Refdesk board.");
            });
        }
        let Some((said, before)) = self.company.unread() else {
            return;
        };
        ui.horizontal_top(|ui| {
            if ui
                .small_button("Dismiss")
                .accessible_name("Dismiss the AI's message")
                .clicked()
            {
                self.company.put_away();
            }
            if before > 0 && ui.small_button(format!("{before} earlier")).clicked() {
                self.help = Some(Help::Assistants);
            }
            let text = format!("{}: {}", who(&said.by), said.text);
            ui.add(egui::Label::new(text).wrap());
        });
    }

    /// `/` goes to the message field.
    pub(super) fn ask_key(&mut self, ctx: &egui::Context) {
        if !self.company.paused()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Slash))
        {
            // The letter itself would be typed into the field.
            ctx.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, egui::Event::Text(t) if t == "/"));
            });
            self.hidden = false;
            ctx.memory_mut(|m| m.request_focus(field()));
            // The field takes letters from the frame after its next one, and a
            // window at rest would draw that only for the first letter.
            ctx.request_repaint();
        }
    }

    /// What the dialog about the AIs shows.
    pub(super) fn assistants(&mut self, ui: &mut Ui) {
        ui.set_width(460_f32.min(ui.ctx().content_rect().width() - 60.));
        let ais = self.company.ais();
        let paused = self.company.paused();
        if ais.is_empty() {
            ui.label("No AI has looked at this board yet.");
        }
        for (name, doing) in ais.iter().take(6) {
            let (ink, state) = match doing {
                Doing::Listening => (LISTENING, "waiting for your message".to_owned()),
                Doing::Working => (coral(), "working".into()),
                Doing::Nothing(time) => (QUIET, format!("last here {}", ago(*time))),
            };
            ui.horizontal(|ui| {
                lamp(ui, ink);
                ui.label(RichText::new(who(name)).strong());
                ui.weak(state);
            });
        }
        if !ais.is_empty() {
            ui.weak("To work together live, tell your AI: “work with me live on the board”.");
        }
        let mut on = !paused;
        ui.add_space(4.);
        if ui
            .checkbox(&mut on, "Let AIs see and change this board")
            .changed()
        {
            self.company.pause(!on);
            if !on {
                self.desk.dismiss();
                self.gate.end_questions();
            }
        }

        let said = self.company.said();
        if !said.is_empty() {
            title(ui, "Messages from AIs");
            for said in said.iter().take(5) {
                let line = format!("{}: {}", who(&said.by), said.text);
                ui.add(egui::Label::new(line).wrap());
                ui.weak(ago(said.at.elapsed()));
            }
            if self.company.unread().is_some() {
                // The bar below is drawn already, and gets lower.
                self.company.put_away();
                ui.ctx().request_repaint();
            }
        }

        self.list_comments(ui);
        // What there is to do first comes first.
        if ais.is_empty() {
            self.connecting(ui, true);
            self.allowed(ui);
        } else {
            self.allowed(ui);
            self.connecting(ui, false);
        }
    }

    fn allowed(&mut self, ui: &mut Ui) {
        title(ui, "Files AIs may read");
        ui.label("The folder of this board.");
        let (folders, files) = self.gate.list();
        let folders = folders.iter().map(|f| (f, "with all that is in it"));
        for (path, what) in folders.chain(files.iter().map(|f| (f, ""))) {
            let name = super::question::plainly(&platform::shown(path));
            ui.horizontal_wrapped(|ui| {
                let stop = ui.small_button("Stop allowing");
                if stop
                    .accessible_name(format!("Stop allowing {name}"))
                    .clicked()
                {
                    self.gate.revoke(path);
                }
                ui.label(RichText::new(&name).monospace());
                ui.weak(what);
            });
        }
        ui.weak("For any other file Refdesk asks you first.");
    }

    fn connecting(&mut self, ui: &mut Ui, first: bool) {
        title(ui, "Connect an AI");
        ui.label(
            "Copy this message and paste it into Claude Code, Codex, OpenCode, Pi or another AI \
             that can change files on this computer. It sets itself up.",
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
                ui.colored_label(LISTENING, "Copied");
            }
        };
        ui.horizontal_wrapped(|ui| copy(ui, message, false));
        ui.horizontal_wrapped(|ui| {
            ui.weak("Or do it yourself:");
            for way in others {
                copy(ui, way, true);
            }
        });
        if first {
            ui.weak("Then ask it what is on your board. It appears at the top here when it looks.");
        }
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
        // The key goes to the field, and is not typed into it.
        w.h.event(egui::Event::Text("/".into()));
        w.h.key_press(Key::Slash);
        w.h.run();
        assert_eq!(w.h.state().ask, "");
        w.h.event(egui::Event::Text("warmer".into()));
        w.h.run();
        w.h.key_press(Key::Enter);
        w.until("the toast", |w| w.shows("Codex has your message"));
        let reply = watch.join().unwrap().unwrap();
        assert!(reply.text[0].contains("warmer"), "{reply:?}");
        assert!(!w.shows("Your message waits"));
        w.until("working", |w| w.shows("Codex is working"));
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
        assert!(w.shows("Codex: Which one?") && w.shows("Pi: This one."));
        w.click("Close");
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
    fn the_person_can_keep_every_ai_out() {
        let mut w = Window::new();
        let watch = w.send("Codex", "board_watch", json!({"seconds": 20}));
        w.until("listening", |w| w.shows("Codex is listening"));
        w.click("Codex is listening");
        assert!(w.shows("waiting for your message"));
        w.click("Let AIs see and change this board");
        assert!(watch.join().unwrap().unwrap().text[0].contains("stopped"));
        assert!(w.shows("AI access is off"));
        let revision = lock(&w.h.state().board).doc.revision;
        for (tool, args) in [
            ("board_edit", note(0)),
            ("board_read", json!({})),
            ("board_watch", json!({})),
            ("board_add_image", json!({"path": "/etc/hosts"})),
        ] {
            let why = w.call("Codex", tool, args).unwrap_err();
            assert!(why.contains("switched off AI access"), "{tool}: {why}");
        }
        assert_eq!(lock(&w.h.state().board).doc.revision, revision);
        w.click("Let AIs see and change this board");
        w.call("Codex", "board_edit", note(0)).unwrap();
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
