//! The AIs, as the person sees them: who is there and what they did, and the dialog
//! to connect one, keep them out or take back what they may read. The person talks
//! with them in their own apps. What they changed is listed in `pane.rs`.

use super::comments::Comments;
use super::icons::{dot, lamp};
use super::toolbar::Help;
use super::{BoardApp, width_for};
use crate::company::{Doing, IN, News, Seen, plainly, who};
use crate::others::Wish;
use crate::{settings, theme};
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, RichText, Ui};
use refdesk_engine::platform;
use refdesk_ui::Tool;

/// What to tell an AI in its own app.
pub(super) const WORDS: &str = "do my comments on the board";

fn state_of(doing: Doing) -> &'static str {
    match doing {
        Doing::Working => "working",
        Doing::Here | Doing::Nothing => "connected",
    }
}

/// The light of an AI has its own color, and one that is not known to be open
/// that of what it does.
fn ink_of(doing: Doing, color: Option<usize>, colors: &theme::Colors) -> Color32 {
    match (color, doing) {
        (Some(color), _) => colors.ai(color),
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

impl BoardApp {
    /// Say what the AIs did since the last frame.
    pub(super) fn poll_assistants(&mut self, ctx: &egui::Context) {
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

    /// Who is there. A click shows the comments, and what the AIs changed.
    pub(super) fn who_is_there(&mut self, ui: &mut Ui, compact: bool) {
        let summary = self.company.summary();
        let ink = ink_of(summary.doing, summary.color, theme::colors(ui.ctx()));
        let text = match self.has_door() {
            true => &*summary.text,
            false => "AI is at your other window",
        };
        let hint = platform::keys("Comments   J");
        let lamp = dot(ui, ink, summary.doing, text, compact).on_hover_text(hint);
        if lamp.clicked() {
            match self.has_door() {
                true => self.toggle_pane(),
                false => self.help = Some(Help::Assistants),
            }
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
            if self.widget.tools.tool() == Tool::Comment {
                self.widget.tools.set_tool(Tool::Select);
            }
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
        let mut ais = self.company.ais();
        ais.retain(|ai| ai.doing != Doing::Nothing);
        // Not by who called last, or they would change places under the pointer.
        ais.sort_by(|a, b| (&a.called, &a.id).cmp(&(&b.called, &b.id)));
        if ais.is_empty() && self.has_door() {
            ui.label("No AI at the board.");
        }
        for ai in &ais {
            let ink = ink_of(ai.doing, ai.color, theme::colors(ui.ctx()));
            ui.horizontal_wrapped(|ui| {
                lamp(ui, ink, ai.doing);
                ui.label(row_of(ui, ai));
            });
        }
        ui.weak("Pin comments on the board with /, then tell your AI in its own app:");
        self.words(ui);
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

    /// The words that have an AI do the comments, and a way to copy them.
    pub(super) fn words(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("“{WORDS}”"));
            if ui.small_button("Copy").clicked() {
                ui.ctx().copy_text(WORDS.into());
                self.connect.copied = Some(WORDS);
            }
            if self.connect.copied == Some(WORDS) {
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

pub(super) fn title(ui: &mut Ui, text: &str) {
    ui.add_space(10.);
    ui.label(RichText::new(text).strong().size(14.));
}

#[cfg(test)]
mod tests {
    use super::super::{
        lock,
        tests::{app, board},
    };
    use super::*;
    use egui::{Key, Modifiers, vec2};
    use egui_kittest::{Harness, kittest::Queryable};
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
        /// The app of this AI is opened.
        fn here(&mut self, ai: &str) {
            drop(self.h.state().company.enter(&agent(ai)));
            self.h.state().host.here(&agent(ai), true);
            self.h.run();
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
    fn what_an_ai_does_is_told_with_its_name() {
        let mut w = Window::new();
        w.call("Codex", "board_edit", note(0)).unwrap();
        assert!(w.shows("Codex added 1 item"));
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

    const SWITCH: &str = "Allow AI assistants";

    #[test]
    fn one_switch_ends_everything_about_ais() {
        let mut w = Window::new();
        let home = tempfile::tempdir().unwrap();
        w.h.state_mut().files.home = Some(home.path().to_owned());
        let socket = w.dir.path().join("live.sock");
        let pin = json!({"ops": [{"op": "comment", "id": 1, "text": "Deeper?"}]});
        w.call("Codex", "board_edit", pin).unwrap();
        lock(&w.h.state().board).selection.clear();
        w.call("Pi", "board_read", json!({})).unwrap();
        w.h.key_press(Key::J);
        w.h.run();
        assert!(w.shows("Comment, Codex") && w.shows("Show Codex: Deeper?"));

        w.click("Board menu");
        w.h.get_by_label_contains("Settings…").click();
        w.h.run();
        w.click(SWITCH);
        assert_eq!(settings::ai(home.path()), Some(false));
        let revision = lock(&w.h.state().board).doc.revision;
        for (tool, args) in [
            ("board_edit", note(0)),
            ("board_read", json!({})),
            ("board_view", json!({})),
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
        assert!(!w.shows("Comment") && w.h.state().help.is_none());
        w.click("Board menu");
        assert!(!w.shows("AI assistants"));
        w.h.get_by_label_contains("Settings…").click();
        w.h.run();

        w.click(SWITCH);
        assert_eq!(settings::ai(home.path()), Some(true));
        w.click("Connect an AI…");
        assert!(w.shows("No AI at the board.") && w.shows("Copy message"));
        assert!(w.shows("“do my comments on the board”"));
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
    fn two_with_one_name_are_told_apart_everywhere() {
        let mut w = Window::new();
        w.here("Claude Code#a");
        w.here("Claude Code#b");
        w.call("Claude Code#b", "board_edit", note(0)).unwrap();
        assert!(w.shows("Claude Code 2 added 1 item"));
        // They call in turns, and stay who they are.
        w.call("Claude Code#a", "board_edit", note(200)).unwrap();
        assert!(w.shows("Claude Code added 1 item"));
        let pin = json!({"ops": [{"op": "comment", "id": 1, "text": "Deeper?"}]});
        w.call("Claude Code#b", "board_edit", pin).unwrap();
        assert!(w.shows("Comment, Claude Code 2: Deeper?"));
        let comments = lock(&w.h.state().board).doc.comments.clone();
        assert_eq!(
            comments[0].thread[0].by, "Claude Code",
            "as it names itself"
        );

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
    }
}
