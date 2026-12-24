//! The question whether an AI may have a file read, over the board and beside
//! the work: it takes no keys, and no clicks until the pointer has been at rest
//! since it came up. Until then what is pressed there is meant for the board.

use super::{BoardApp, Notice};
use crate::company::who;
use crate::gate::{Answer, Question};
use egui::{Align2, Color32, Context, Order, RichText, Sense, Ui, UserAttentionType};
use egui::{ViewportCommand, vec2};
use refdesk_core::CORAL;
use refdesk_engine::platform;
use std::time::Duration;

/// How long the pointer has to rest before the question can be answered, in
/// seconds: longer than between two strokes or the clicks of a double click.
const REST: f64 = 0.7;
const WIDTH: f32 = 400.;
/// From how many seconds before its end the question says so.
const SOON: u64 = 30;

#[derive(Default)]
pub(super) struct Asking {
    /// The question on screen, and since when the pointer has been at rest.
    shown: Option<(u64, f64)>,
    /// Whether it can be answered.
    pub(super) ready: bool,
    /// The question the desktop was last told of, for a window out of sight.
    called: Option<u64>,
    /// The window's title says that there is a question.
    titled: bool,
}

/// A name from the outside, with what could make it look like another spelled
/// out: line breaks, and letters that turn or hide the text around them.
pub(super) fn plainly(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let hides = matches!(c,
            '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}');
        if c.is_control() || hides {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

fn headline(question: &Question) -> String {
    let who = plainly(who(&question.agent));
    match question.files.len() {
        1 => format!("{who} wants to add a file to the board"),
        n => format!("{who} wants to add {n} files to the board"),
    }
}

impl BoardApp {
    /// Say outside the window that there is a question. Also runs while the
    /// window is minimized or covered.
    pub(super) fn call_to_question(&mut self, ctx: &Context) {
        let question = self.gate.question().map(|(question, _)| question);
        if question.is_some() != self.asking.titled {
            self.asking.titled = question.is_some();
            let title = match &question {
                Some(question) => format!("{} — Refdesk", headline(question)),
                None => self.title(),
            };
            ctx.send_viewport_cmd(ViewportCommand::Title(title));
        }
        let call = |kind| ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(kind));
        match question {
            Some(question) if !ctx.input(|i| i.raw.focused) => {
                if self.asking.called != Some(question.ticket) {
                    self.asking.called = Some(question.ticket);
                    call(UserAttentionType::Informational);
                }
            }
            None if self.asking.called.take().is_some() => call(UserAttentionType::Reset),
            _ => {}
        }
    }

    /// Show the oldest question that waits, over the board.
    pub(super) fn question(&mut self, ctx: &Context) {
        let Some((question, more)) = self.gate.question() else {
            (self.asking.shown, self.asking.ready) = (None, false);
            return;
        };
        let now = ctx.input(|i| i.time);
        let occupied = self.widget.editing() || self.navigator.is_some() || self.help.is_some();
        let pressed = ctx.input(|i| {
            let button = |e: &egui::Event| matches!(e, egui::Event::PointerButton { .. });
            i.pointer.any_down() || i.events.iter().any(button)
        });
        let same = |s: &(u64, f64)| s.0 == question.ticket;
        if occupied || self.asking.shown.as_ref().is_none_or(|s| !same(s)) {
            self.asking.shown = Some((question.ticket, now));
            self.asking.ready = false;
        } else if pressed && !self.asking.ready {
            self.asking.shown = Some((question.ticket, now));
        }
        let since = self.asking.shown.map_or(now, |s| s.1);
        if !occupied && now - since >= REST {
            self.asking.ready = true;
        } else if !occupied && !self.asking.ready {
            ctx.request_repaint_after(Duration::from_secs_f64(REST - (now - since)));
        }
        // It is asked again now, so there is nothing left to tell of the last time.
        self.notices.retain(|n| !matches!(n, Notice::Missed(_)));
        let left = self.gate.left().filter(|left| left.as_secs() < SOON);
        if left.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
        } else if let Some(all) = self.gate.left() {
            ctx.request_repaint_after(all.saturating_sub(Duration::from_secs(SOON - 1)));
        }
        let ready = self.asking.ready;
        let board = self.widget.rect();
        let mut answer = None;
        // Under menus and dialogs, which the person opened themselves.
        egui::Area::new(egui::Id::unique("question").with(question.ticket))
            .order(Order::Middle)
            .interactable(ready)
            .sense(if ready { Sense::CLICK } else { Sense::empty() })
            .pivot(Align2::RIGHT_TOP)
            .fixed_pos(board.right_top() + vec2(-12., 12.))
            .show(ctx, |ui| {
                let coral = Color32::from_hex(CORAL).unwrap_or(Color32::WHITE);
                egui::Frame::popup(ui.style())
                    .stroke((1.5, coral))
                    .inner_margin(12.)
                    .show(ui, |ui| {
                        ui.set_max_width(WIDTH.min(board.width() - 50.));
                        ui.style_mut().interaction.selectable_labels = false;
                        ui.label(RichText::new(headline(&question)).strong());
                        if occupied {
                            ui.weak("Finish what you are doing here to answer.");
                        } else {
                            answer = card(ui, &question, more, ready, board.height());
                        }
                        if let Some(left) = left {
                            let left = left.as_secs() + 1;
                            ui.weak(format!("The AI stops waiting in {left} s."));
                        }
                    });
            });
        if let Some(answer) = answer {
            self.gate.answer(question.ticket, answer);
            ctx.request_repaint();
        }
    }
}

fn card(ui: &mut Ui, question: &Question, more: usize, ready: bool, room: f32) -> Option<Answer> {
    let height = (room - 220.).clamp(36., 180.);
    egui::ScrollArea::vertical()
        .id_salt("files")
        .max_height(height)
        .show(ui, |ui| {
            for file in &question.files {
                let name = plainly(&platform::shown(file));
                ui.add(egui::Label::new(RichText::new(name).monospace()).wrap());
            }
        });
    let folder = plainly(&platform::shown(&question.folder));
    ui.weak("The AI can then see what is in it.");
    ui.add_space(4.);
    let mut answer = None;
    let only = match question.files.len() {
        1 => "Allow only this file".to_owned(),
        n => format!("Allow only these {n} files"),
    };
    ui.add_enabled_ui(ready, |ui| {
        ui.horizontal_wrapped(|ui| {
            for (text, of) in [
                ("Allow this folder", Answer::Folder),
                (only.as_str(), Answer::Files),
                ("Don’t allow", Answer::No),
            ] {
                // Never in reach of the Tab key, so Enter and Space cannot press it.
                if ui
                    .add(egui::Button::new(text).sense(Sense::CLICK))
                    .clicked()
                {
                    answer = Some(of);
                }
            }
        });
    });
    ui.weak(format!(
        "“This folder” is {folder} with all that is in it. What you allow holds until you close \
         Refdesk or open another board."
    ));
    match more {
        0 => {}
        1 => drop(ui.weak("1 more question is waiting.")),
        n => drop(ui.weak(format!("{n} more questions are waiting."))),
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, board};
    use super::*;
    use crate::ui::lock;
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, ViewportId};
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_mcp::{Agent, Host, Reply, Stop};
    use serde_json::{Value, json};
    use std::{
        path::{Path, PathBuf},
        thread::{self, JoinHandle},
        time::Instant,
    };

    const FOLDER: &str = "Allow this folder";
    const FILE: &str = "Allow only this file";
    const NO: &str = "Don’t allow";

    type Call = JoinHandle<Result<Reply, String>>;

    struct Desk {
        h: Harness<'static, BoardApp>,
        dir: tempfile::TempDir,
        /// A folder that is not the board's, with two pictures.
        pics: tempfile::TempDir,
        sent: Vec<ViewportCommand>,
    }

    impl Desk {
        fn new() -> Self {
            let (board, dir) = board();
            let pics = tempfile::tempdir().unwrap();
            for name in ["a.png", "b.png"] {
                let picture = image::RgbaImage::new(8, 6);
                picture.save(pics.path().join(name)).unwrap();
            }
            Self {
                h: app(board, &dir.path().join("live.sock")),
                dir,
                pics,
                sent: Vec::new(),
            }
        }
        fn picture(&self, name: &str) -> PathBuf {
            self.pics.path().join(name)
        }
        fn call(&self, ai: &str, tool: &'static str, args: Value, stop: &Stop) -> Call {
            let (host, stop) = (self.h.state().host.clone(), stop.clone());
            let agent = Agent {
                id: ai.into(),
                name: ai.into(),
            };
            thread::spawn(move || {
                host.ask(&agent, tool, &args, &stop)?;
                host.call(&agent, tool, args, &stop)
            })
        }
        fn add(&self, ai: &str, path: &Path) -> Call {
            let args = json!({"path": path});
            self.call(ai, "board_add_image", args, &Stop::default())
        }
        fn step(&mut self) {
            self.h.step();
            let root = &self.h.output().viewport_output[&ViewportId::ROOT];
            self.sent.extend(root.commands.iter().cloned());
        }
        fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
            let limit = Instant::now() + Duration::from_secs(20);
            while !done(self) {
                assert!(Instant::now() < limit, "never happened: {what}");
                thread::sleep(Duration::from_millis(1));
                self.step();
            }
        }
        fn shows(&self, part: &str) -> bool {
            self.h.query_all_by_label_contains(part).next().is_some()
        }
        /// Until this AI's question can be answered.
        fn ready(&mut self, ai: &str) {
            self.until("the question", |d| {
                d.shows(&format!("{ai} wants to add")) && d.h.state().asking.ready
            });
            self.step();
        }
        fn click(&mut self, label: &str) {
            self.h.get_by_label(label).click();
            self.step();
            self.step();
        }
        fn end(&mut self, call: Call) -> Result<Reply, String> {
            self.until("the answer", |_| call.is_finished());
            call.join().unwrap()
        }
        fn items(&self) -> usize {
            lock(&self.h.state().board).doc.items.len()
        }
        fn selected(&self) -> Vec<u64> {
            lock(&self.h.state().board).selection.clone()
        }
        fn mouse(&mut self, pos: Pos2, pressed: bool) {
            self.h.hover_at(pos);
            self.h.event(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        /// Move the first note under this point of the window.
        fn note_under(&self, at: Pos2) {
            let from = at - self.h.state().widget.rect().center();
            let mut board = lock(&self.h.state().board);
            let zoom = board.doc.view.zoom;
            let [x, y] = [from.x, from.y].map(|v| f64::from(v) / zoom);
            let put = |items: &mut Vec<refdesk_core::Item>| {
                let [left, top, w, h] = items[0].bounds;
                items[0].move_by(x - left - w / 2., y - top - h / 2.);
                Ok(())
            };
            board.change(put).unwrap();
        }
    }

    #[test]
    fn the_question_names_the_ai_and_the_file_and_the_work_goes_on() {
        let mut d = Desk::new();
        let call = d.add("Claude Code", &d.picture("a.png"));
        d.ready("Claude Code");
        let real = platform::resolve(&d.picture("a.png"));
        assert!(d.shows(&platform::shown(&real)));
        assert!(d.shows(&platform::shown(real.parent().unwrap())));
        // The person works on, and so do the same AI and others.
        lock(&d.h.state().board).selection = vec![3];
        d.h.key_press(Key::Delete);
        d.step();
        assert_eq!(d.items(), 2);
        for ai in ["Claude Code", "another"] {
            let note = json!({"ops": [{"op": "note", "x": 0, "y": 0, "text": "hi"}]});
            let other = d.call(ai, "board_edit", note, &Stop::default());
            d.end(other).unwrap();
        }
        assert_eq!(d.items(), 4);
        assert!(!call.is_finished());
        d.click(FILE);
        d.end(call).unwrap();
        assert_eq!(d.items(), 5);
        assert!(!d.shows("wants to add"));

        // The other file is asked for again, and the folder then holds for all.
        let call = d.add("Claude Code", &d.picture("b.png"));
        d.ready("Claude Code");
        d.click(FOLDER);
        d.end(call).unwrap();
        let ops: Vec<Value> = ["a.png", "b.png"]
            .map(|n| json!({"op": "image", "path": d.picture(n), "x": 0, "y": 0}))
            .into();
        let call = d.call("x", "board_edit", json!({"ops": ops}), &Stop::default());
        d.end(call).unwrap();
        assert_eq!(d.items(), 8);
    }

    /// The commands of the command line are all one AI, so this also shows that
    /// a question does not hold up what else that AI does.
    #[test]
    fn the_command_line_is_asked_about_too_and_can_go_on() {
        let mut d = Desk::new();
        let socket = d.dir.path().join("live.sock");
        let args = json!({"path": d.picture("a.png")});
        let add = {
            let socket = socket.clone();
            thread::spawn(move || refdesk_mcp::call(&socket, "board_add_image", args))
        };
        d.ready("A command in a terminal");
        assert!(refdesk_mcp::call(&socket, "board_read", json!({})).is_ok());
        d.click(NO);
        d.until("the answer", |_| add.is_finished());
        let why = add.join().unwrap().unwrap_err().to_string();
        assert!(why.contains("did not allow"), "{why}");
        assert_eq!(d.items(), 3);
        // Pictures that name no file are nobody's to ask about.
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>"#;
        refdesk_mcp::call(&socket, "board_add_image", json!({"svg": svg})).unwrap();
        assert_eq!(d.items(), 4);
    }

    #[test]
    fn typing_and_keys_go_where_they_were_meant() {
        let mut d = Desk::new();
        let middle = d.h.state().widget.rect().center();
        d.h.key_press(Key::N);
        d.step();
        d.mouse(middle, true);
        d.mouse(middle, false);
        d.step();
        d.step();
        assert!(d.h.state().widget.editing());
        let call = d.add("x", &d.picture("a.png"));
        d.until("the question", |d| d.shows("x wants to add a file"));
        for _ in 0..6 {
            d.step();
        }
        assert!(d.shows("Finish what you are doing") && !d.shows(FILE));
        d.h.event(Event::Text("so it is".into()));
        d.h.key_press(Key::Enter);
        d.step();
        assert!(d.h.state().widget.editing());
        d.h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
        d.step();
        let typed = lock(&d.h.state().board).doc.items[3].clone();
        let refdesk_core::Shape::Note { text, .. } = &typed.shape else {
            panic!("no note")
        };
        assert_eq!(text, "so it is\n");
        // Not typing any more, no key answers either.
        d.ready("x");
        d.h.key_press(Key::Enter);
        d.h.key_press(Key::Space);
        d.step();
        let mut elsewhere = false;
        for _ in 0..60 {
            d.h.key_press(Key::Tab);
            d.step();
            elsewhere |= d.h.ctx.memory(|m| m.focused()).is_some();
            for button in [FOLDER, FILE, NO] {
                assert!(!d.h.get_by_label(button).is_focused(), "{button}");
            }
        }
        assert!(elsewhere, "Tab goes through what can be pressed with Enter");
        assert!(!call.is_finished() && d.shows(FILE));
        d.click(NO);
        assert!(d.end(call).is_err());
    }

    #[test]
    fn clicks_go_to_the_board_until_the_pointer_has_been_at_rest() {
        let mut d = Desk::new();
        let call = d.add("x", &d.picture("a.png"));
        d.ready("x");
        let button = d.h.get_by_label(FILE).rect().center();
        d.click(NO);
        assert!(d.end(call).is_err());

        d.note_under(button);
        let call = d.add("y", &d.picture("b.png"));
        d.until("the question", |d| d.shows("y wants to add"));
        assert!(d.h.get_by_label(FILE).rect().contains(button));
        // As someone does who was already working there.
        for _ in 0..4 {
            d.mouse(button, true);
            d.step();
            assert!(!d.h.state().asking.ready);
            d.mouse(button, false);
            d.step();
            assert_eq!(d.selected(), [1]);
        }
        assert!(!call.is_finished());

        // A drag under way passes under it and is not cut short.
        let revision = lock(&d.h.state().board).doc.revision;
        d.mouse(button, true);
        d.step();
        for n in 1..8 {
            d.h.hover_at(button - vec2(n as f32 * 30., 0.));
            d.step();
            assert!(!d.h.state().asking.ready);
        }
        d.h.hover_at(button);
        d.h.hover_at(button - vec2(0., 100.));
        d.mouse(button - vec2(0., 100.), false);
        d.step();
        assert_eq!(lock(&d.h.state().board).doc.revision, revision + 1);
        assert!(!call.is_finished());

        // Then it is a question like any other, and the board does not get it.
        d.ready("y");
        let selected = d.selected();
        d.click(FILE);
        d.end(call).unwrap();
        assert_eq!(selected, [1]);
    }

    #[test]
    fn several_questions_come_one_at_a_time() {
        let mut d = Desk::new();
        let more = tempfile::tempdir().unwrap();
        let first = d.add("first", &d.picture("a.png"));
        d.ready("first");
        let second = d.add("second", &more.path().join("none.png"));
        d.until("the second", |d| d.shows("1 more question is waiting."));
        assert!(!d.shows("second wants"));
        let button = d.h.get_by_label(FOLDER).rect().center();
        // A double click answers the first only.
        for _ in 0..2 {
            d.mouse(button, true);
            d.mouse(button, false);
            d.step();
        }
        d.end(first).unwrap();
        d.ready("second");
        assert!(!second.is_finished());
        d.click(NO);
        assert!(d.end(second).unwrap_err().contains("did not allow"));
    }

    #[test]
    fn a_window_out_of_sight_calls_without_taking_the_focus() {
        let mut d = Desk::new();
        d.h.input_mut().focused = false;
        d.sent.clear();
        let stop = Stop::default();
        let args = json!({"path": d.picture("a.png")});
        let call = d.call("x", "board_add_image", args, &stop);
        let calls = ViewportCommand::RequestUserAttention(UserAttentionType::Informational);
        d.until("the call", |d| d.sent.contains(&calls));
        let titles = |d: &Desk| -> Vec<String> {
            let title = |c: &ViewportCommand| match c {
                ViewportCommand::Title(title) => Some(title.clone()),
                _ => None,
            };
            d.sent.iter().filter_map(title).collect()
        };
        assert_eq!(titles(&d), ["x wants to add a file to the board — Refdesk"]);
        for _ in 0..5 {
            d.step();
        }
        assert_eq!(d.sent.iter().filter(|c| **c == calls).count(), 1, "once");
        assert!(!d.sent.contains(&ViewportCommand::Focus));
        // The client cancels: nothing is left of it.
        stop.set();
        assert!(d.end(call).is_err());
        d.until("the end", |d| !d.shows("wants to add"));
        assert!(titles(&d)[1].starts_with("Refdesk — "), "{:?}", titles(&d));
        let quiet = ViewportCommand::RequestUserAttention(UserAttentionType::Reset);
        assert!(d.sent.contains(&quiet));
    }

    #[test]
    fn another_board_ends_the_question_and_what_was_allowed() {
        let mut d = Desk::new();
        let call = d.add("x", &d.picture("a.png"));
        d.ready("x");
        d.click(FOLDER);
        d.end(call).unwrap();
        let other = tempfile::tempdir().unwrap();
        let call = d.add("x", &other.path().join("in.png"));
        d.ready("x");
        d.h.state_mut().open(other.path().to_owned());
        let why = d.end(call).unwrap_err();
        assert!(why.contains("opening another board"), "{why}");
        let real = platform::canonical(other.path()).unwrap();
        d.until("the other board", |d| {
            lock(&d.h.state().board).root == real && !d.h.state().leaving()
        });
        // The folder was allowed for the board before.
        let call = d.add("x", &d.picture("b.png"));
        d.ready("x");
        d.click(NO);
        assert!(d.end(call).is_err());
    }

    #[test]
    fn closing_the_window_ends_the_question() {
        let mut d = Desk::new();
        let call = d.add("x", &d.picture("a.png"));
        d.ready("x");
        let root = d.h.input_mut().viewports.get_mut(&ViewportId::ROOT);
        root.unwrap().events.push(egui::ViewportEvent::Close);
        assert!(d.end(call).unwrap_err().contains("is closing"));

        // Also when the window goes without a word.
        let mut d = Desk::new();
        let socket = d.dir.path().join("live.sock");
        let args = json!({"path": d.picture("a.png")});
        let call = thread::spawn(move || refdesk_mcp::call(&socket, "board_add_image", args));
        d.ready("A command in a terminal");
        let gate = d.h.state().gate.clone();
        drop(d.h);
        assert!(call.join().unwrap().is_err());
        let limit = Instant::now() + Duration::from_secs(10);
        while gate.question().is_some() {
            assert!(Instant::now() < limit, "still waiting");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_name_cannot_pass_for_another() {
        assert_eq!(plainly("/a/ü b.png"), "/a/ü b.png");
        assert_eq!(plainly("a\nb\u{202e}gnp.c"), "a\\u{a}b\\u{202e}gnp.c");
    }
}
