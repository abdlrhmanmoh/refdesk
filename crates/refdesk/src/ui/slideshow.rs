//! Drawing from the references against the clock: each picture alone for a set
//! time, then the next. It has a view of its own, so that the board, what is
//! selected and where the person was looking stay as they are.

use super::{BoardApp, dialog, lock, surface};
use egui::{Color32, Context, Key, Modifiers, RichText, Ui, vec2};
use refdesk_core::{BG, CORAL, Edit, Item, Pt, Rect, Shape, View};
use refdesk_engine::board::Board;
use refdesk_ui::BoardSource;
use std::{
    collections::HashSet,
    hash::{BuildHasher, RandomState},
    sync::Arc,
    time::Duration,
};

/// The times to choose from, in seconds.
const TIMES: [(u32, &str); 5] = [
    (30, "30 s"),
    (60, "1 min"),
    (120, "2 min"),
    (300, "5 min"),
    (600, "10 min"),
];
/// From how many seconds before its end the countdown stands out.
const SOON: u32 = 5;
/// Less than this is no time, in seconds: sums of times are never quite exact.
const SLACK: f64 = 0.01;
/// Around the picture, as when an item is framed on the board.
const MARGIN: f64 = 48.;

pub(super) struct Slideshow {
    /// The dialog is up.
    asking: bool,
    /// What was chosen last.
    seconds: u32,
    random: bool,
    show: Option<Show>,
}

impl Default for Slideshow {
    fn default() -> Self {
        Self {
            asking: false,
            seconds: 60,
            random: true,
            show: None,
        }
    }
}

impl Slideshow {
    pub(super) fn asking(&self) -> bool {
        self.asking
    }

    /// The ids are those of a board that is being left.
    pub(super) fn end(&mut self) {
        (self.asking, self.show) = (false, None);
    }
}

/// In egui's time, which goes on while the window is not drawn.
#[derive(Clone, Copy)]
enum Clock {
    /// When the next picture comes.
    Until(f64),
    /// Paused, with this much left.
    Left(f64),
}

struct Show {
    pictures: Vec<u64>,
    /// Which of them is shown. After the last one it is over.
    at: usize,
    /// For each picture, in seconds.
    time: f64,
    clock: Clock,
    /// The board that `pictures` was compared with last.
    items: Arc<Vec<Item>>,
}

impl Show {
    fn restart(&mut self, now: f64) {
        self.clock = match self.clock {
            Clock::Until(_) => Clock::Until(now + self.time),
            Clock::Left(_) => Clock::Left(self.time),
        };
    }

    fn left(&self, now: f64) -> f64 {
        match self.clock {
            Clock::Until(until) => until - now,
            Clock::Left(left) => left,
        }
    }

    /// Leave out what is no longer on the board.
    fn follow(&mut self, items: Arc<Vec<Item>>, now: f64) {
        if Arc::ptr_eq(&self.items, &items) {
            return;
        }
        let there: HashSet<u64> = items.iter().filter(|i| shown(i)).map(|i| i.id).collect();
        let stays = |id: &u64| there.contains(id);
        let current = self.pictures.get(self.at).is_some_and(stays);
        self.at = self.pictures[..self.at]
            .iter()
            .filter(|id| stays(id))
            .count();
        self.pictures.retain(stays);
        if !current {
            self.restart(now);
        }
        self.items = items;
    }

    /// Go on by as many pictures as the time that has passed is worth, which are
    /// several if the window was hidden.
    fn run(&mut self, now: f64) {
        while let Clock::Until(until) = self.clock
            && until - now <= SLACK
            && self.at < self.pictures.len()
        {
            self.at += 1;
            self.clock = Clock::Until(until + self.time);
        }
    }

    fn press(&mut self, key: Key, now: f64) {
        match key {
            Key::Space => {
                self.clock = match self.clock {
                    Clock::Until(until) => Clock::Left(until - now),
                    Clock::Left(left) => Clock::Until(now + left),
                }
            }
            Key::ArrowRight | Key::PageDown => {
                self.at += 1;
                self.restart(now);
            }
            Key::ArrowLeft | Key::PageUp => {
                self.at = self.at.saturating_sub(1);
                self.restart(now);
            }
            Key::Escape => self.at = self.pictures.len(),
            _ => {}
        }
    }
}

/// One item of the board, framed. Nothing that is done here reaches the board.
struct Framed<'a> {
    items: &'a Arc<Vec<Item>>,
    background: Option<String>,
    around: Rect,
    screen: Pt,
}

impl BoardSource for Framed<'_> {
    fn items(&self) -> &Arc<Vec<Item>> {
        self.items
    }
    fn view(&self) -> View {
        View::fit(self.around, self.screen, MARGIN)
    }
    fn background(&self) -> Option<String> {
        self.background.clone()
    }
    fn selection(&self) -> &[u64] {
        &[]
    }
    fn set_screen_size(&mut self, size: Pt) {
        self.screen = size;
    }
    fn set_view(&mut self, _: View) {}
    fn select(&mut self, _: &[u64], _: bool) {}
    fn toggle(&mut self, _: u64) {}
    fn apply(&mut self, _: Edit) {}
    fn fit(&mut self) {}
    fn focus_item(&mut self, _: u64) {}
}

fn shown(item: &Item) -> bool {
    !item.hidden && matches!(item.shape, Shape::Image(_))
}

/// Whether there is anything to show.
pub(super) fn possible(board: &Board) -> bool {
    board.doc.items.iter().any(shown)
}

/// The selected pictures if there are several, or else all, in the order in which
/// Page Down goes through them. True if they are the selected ones.
fn pictures(board: &Board) -> (Vec<u64>, bool) {
    let items = &board.doc.items;
    let chosen = board.chosen().into_iter().map(|n| &items[n]);
    let chosen: Vec<u64> = chosen.filter(|i| shown(i)).map(|i| i.id).collect();
    match chosen.len() {
        2.. => (chosen, true),
        _ => (
            items.iter().filter(|i| shown(i)).map(|i| i.id).collect(),
            false,
        ),
    }
}

/// The keys pressed since the last frame, without those that are held down and
/// repeat.
fn pressed(ctx: &Context) -> Vec<Key> {
    let key = |event: &egui::Event| match event {
        egui::Event::Key {
            key,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
            ..
        } => Some(*key),
        _ => None,
    };
    ctx.input(|i| i.events.iter().filter_map(key).collect())
}

impl BoardApp {
    /// Open the dialog, from the board menu.
    pub(super) fn ask_slideshow(&mut self) {
        // The board did not take the note being typed, and `error` says why.
        if !self.widget.editing() {
            self.widget.end_crop();
            self.slideshow.asking = true;
        }
    }

    pub(super) fn slideshow_dialog(&mut self, ctx: &Context) {
        if !self.slideshow.asking {
            return;
        }
        let board = lock(&self.board);
        let (mut pictures, selected) = pictures(&board);
        let items = board.doc.items.clone();
        drop(board);
        let line = match (pictures.len(), selected) {
            (n, true) => format!("{n} selected pictures"),
            (1, false) => "1 picture on the board".into(),
            (n, false) => format!("{n} pictures on the board"),
        };
        let choice = &mut self.slideshow;
        let shown = dialog("slideshow", "Slideshow").show(ctx, |ui| {
            ui.label(line);
            ui.add_space(8.);
            ui.horizontal(|ui| {
                for (seconds, name) in TIMES {
                    ui.selectable_value(&mut choice.seconds, seconds, name);
                }
            });
            ui.add_space(4.);
            ui.checkbox(&mut choice.random, "In random order");
            ui.add_space(8.);
            ui.button("Start").clicked()
        });
        // An AI can take the last picture away meanwhile.
        let none = pictures.is_empty();
        if shown.inner && !none {
            if choice.random {
                let random = RandomState::new();
                pictures.sort_by_cached_key(|id| random.hash_one(id));
            }
            let time = f64::from(choice.seconds);
            choice.show = Some(Show {
                pictures,
                at: 0,
                time,
                clock: Clock::Until(ctx.input(|i| i.time) + time),
                items,
            });
        }
        if shown.inner || shown.should_close() || none {
            choice.asking = false;
            ctx.request_repaint();
        }
    }

    /// Draw the picture whose turn it is instead of everything else in the
    /// window. False when there is no slideshow, or no longer.
    pub(super) fn slideshow(&mut self, ui: &mut Ui, frame: &eframe::Frame) -> bool {
        self.widget.solo = None;
        let Some(show) = &mut self.slideshow.show else {
            return false;
        };
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let board = lock(&self.board);
        let (items, background) = (board.doc.items.clone(), board.doc.background.clone());
        drop(board);
        show.follow(items.clone(), now);
        show.run(now);
        for key in pressed(&ctx) {
            show.press(key, now);
        }
        let id = show.pictures.get(show.at);
        let Some(item) = id.and_then(|id| items.iter().find(|i| i.id == *id)) else {
            self.slideshow.show = None;
            // The key that ended it is not meant for the board as well.
            ctx.input_mut(|i| i.events.clear());
            return false;
        };
        let left = show.left(now);
        let seconds = (left - SLACK).ceil() as u32;
        let time = match show.clock {
            Clock::Until(_) => {
                // A window at rest draws nothing: ask for the next second.
                let next = left - f64::from(seconds - 1);
                ctx.request_repaint_after(Duration::from_secs_f64(next));
                format!("{}:{:02}", seconds / 60, seconds % 60)
            }
            Clock::Left(_) => "Paused".into(),
        };
        let line = format!("{time}   {} / {}", show.at + 1, show.pictures.len());
        self.widget.solo = Some(item.id);
        self.widget.hidden = true;
        // As with the controls hidden, these stay until they are settled.
        self.failure_panel(ui);
        self.notice_lines(ui);
        let mut framed = Framed {
            items: &items,
            background,
            around: item.outline(),
            screen: [1., 1.],
        };
        let color = |hex: &str| Color32::from_hex(hex).unwrap_or(Color32::BLACK);
        let panel = egui::CentralPanel::default().frame(egui::Frame::new().fill(color(BG)));
        panel.show(ui, |ui| {
            let (surface, assets) = (surface(frame), self.assets.clone());
            self.widget.show(ui, &mut framed, surface, assets);
            let ink = match seconds <= SOON {
                true => color(CORAL),
                false => Color32::from_gray(200),
            };
            countdown(ui, self.widget.rect(), &line, ink);
        });
        self.question(&ctx);
        true
    }
}

/// In the lower right corner, on a shade that keeps it legible on any picture.
fn countdown(ui: &mut Ui, board: egui::Rect, line: &str, ink: Color32) {
    let corner = egui::UiBuilder::new()
        .max_rect(board.shrink(12.))
        .layout(egui::Layout::right_to_left(egui::Align::BOTTOM));
    ui.scope_builder(corner, |ui| {
        egui::Frame::new()
            .fill(Color32::from_black_alpha(120))
            .corner_radius(5.)
            .inner_margin(vec2(8., 4.))
            .show(ui, |ui| {
                let text = RichText::new(line).color(ink).size(13.);
                ui.add(egui::Label::new(text).extend().selectable(false));
            });
    });
}

#[cfg(test)]
mod tests {
    use super::super::tests::{SETTLES, app, board};
    use super::super::{Leaving, revision_and_view};
    use super::*;
    use egui::{Event, MouseWheelUnit, PointerButton, TouchPhase, ViewportId};
    use egui_kittest::{Harness, kittest::NodeT, kittest::Queryable};
    use refdesk_core::Picture;

    /// The folder comes last, so that it goes last: the server waits for its
    /// socket when the window closes.
    struct Window {
        h: Harness<'static, BoardApp>,
        _dir: tempfile::TempDir,
    }

    /// Two notes and a line, then the pictures 11 to 14, of which 12 is locked,
    /// and a hidden one.
    fn window() -> Window {
        let (mut board, dir) = board();
        board
            .change(|items| {
                items.extend((11..=15).map(|id| {
                    let shape = Shape::Image(Picture {
                        asset: "a.png".into(),
                        ..Default::default()
                    });
                    let at = [id as f64 * 300., 0., 200., 100.];
                    let mut item = Item::new(id, shape, at, "#ffffff", 1.);
                    (item.locked, item.hidden) = (id == 12, id == 15);
                    item
                }));
                Ok(())
            })
            .unwrap();
        board.selection = vec![1, 11];
        let h = app(board, &dir.path().join("live.sock"));
        Window { h, _dir: dir }
    }

    impl Window {
        /// Started from the menu, for a minute each and in the board's order.
        fn started() -> Self {
            let mut w = window();
            w.ask();
            w.click("In random order");
            w.click("Start");
            w
        }

        fn click(&mut self, name: &str) {
            self.h.get_by_label(name).click();
            self.h.run();
        }

        fn ask(&mut self) {
            self.click("Board menu");
            self.h.get_by_label_contains("Slideshow…").click();
            self.h.run();
        }

        fn key(&mut self, key: Key) {
            self.h.key_press(key);
            self.h.run();
        }

        /// Draw nothing for `seconds`, and then one frame.
        fn wait(&mut self, seconds: f64) {
            let now = self.h.ctx.input(|i| i.time);
            self.h.input_mut().time = Some(now + seconds);
            self.h.step();
            self.h.input_mut().time = None;
        }

        fn shown(&self) -> Option<u64> {
            self.h.state().widget.solo
        }

        fn shows(&self, part: &str) -> bool {
            self.h.query_all_by_label_contains(part).next().is_some()
        }

        /// How long the window sleeps now if nothing happens.
        fn sleeps(&self) -> Duration {
            self.h.output().viewport_output[&ViewportId::ROOT].repaint_delay
        }

        fn change(&mut self, edit: impl FnOnce(&mut Vec<Item>)) {
            let mut board = lock(&self.h.state().board);
            let edit = |items: &mut Vec<Item>| {
                edit(items);
                Ok(())
            };
            board.change(edit).unwrap();
        }
    }

    #[test]
    fn it_asks_little_and_remembers_it() {
        let mut w = window();
        w.ask();
        assert!(w.shows("4 pictures on the board"));
        let toggled = |w: &Window, name| w.h.get_by_label(name).accesskit_node().toggled();
        use egui::accesskit::Toggled;
        assert_eq!(toggled(&w, "In random order"), Some(Toggled::True));
        w.click("In random order");
        w.click("2 min");
        // The board does not get the keys, nor this one when it closes.
        w.key(Key::Delete);
        w.key(Key::Escape);
        assert!(!w.shows("Start"));
        assert_eq!(lock(&w.h.state().board).selection, [1, 11]);
        assert_eq!(lock(&w.h.state().board).doc.items.len(), 8);

        lock(&w.h.state().board).selection = vec![1, 13, 11, 15];
        w.ask();
        assert!(w.shows("2 selected pictures"));
        assert_eq!(toggled(&w, "In random order"), Some(Toggled::False));
        w.click("Start");
        assert!(w.shows("2:00   1 / 2") || w.shows("1:59   1 / 2"));
        assert_eq!(w.shown(), Some(11));

        // Nothing to show, no entry.
        w.key(Key::Escape);
        w.change(|items| items.retain(|i| !shown(i)));
        w.h.run();
        w.click("Board menu");
        assert!(w.shows("Find…") && !w.shows("Slideshow…"));
    }

    #[test]
    fn every_picture_has_its_time_once_and_then_it_ends() {
        let mut w = Window::started();
        for (n, id) in [11, 12, 13, 14].into_iter().enumerate() {
            assert_eq!(w.shown(), Some(id));
            assert!(w.shows(&format!("   {} / 4", n + 1)));
            assert!(!w.shows("Board menu"));
            w.wait(60.);
        }
        assert_eq!(w.shown(), None);
        assert!(w.shows("Board menu") && !w.shows(" / 4"));
    }

    #[test]
    fn in_random_order_every_picture_comes_once() {
        let mut w = window();
        w.change(|items| {
            for id in 20..60 {
                let mut item = items[3].clone();
                item.id = id;
                items.push(item);
            }
        });
        w.ask();
        w.click("Start");
        let mut order = Vec::new();
        while let Some(id) = w.shown() {
            order.push(id);
            w.key(Key::PageDown);
        }
        assert!(!order.is_sorted(), "{order:?}");
        order.sort_unstable();
        let all: Vec<u64> = (11..15).chain(20..60).collect();
        assert_eq!(order, all);
    }

    #[test]
    fn the_time_is_right_also_after_the_window_was_hidden() {
        let mut w = Window::started();
        w.wait(150.);
        assert_eq!(w.shown(), Some(13));
        assert!(w.shows("0:30   3 / 4") || w.shows("0:29   3 / 4"));
        w.wait(3600.);
        assert_eq!(w.shown(), None);
    }

    #[test]
    fn keys_go_on_and_back_and_pause() {
        let mut w = Window::started();
        w.key(Key::ArrowLeft);
        assert_eq!(w.shown(), Some(11), "there is none before the first");
        w.key(Key::ArrowRight);
        w.key(Key::PageDown);
        assert_eq!(w.shown(), Some(13));
        w.key(Key::PageUp);
        assert_eq!(w.shown(), Some(12));
        w.wait(20.);
        assert!(w.shows("0:40   2 / 4") || w.shows("0:39   2 / 4"));

        w.key(Key::Space);
        assert!(w.shows("Paused   2 / 4"));
        w.wait(1000.);
        assert_eq!(w.shown(), Some(12));
        w.key(Key::Space);
        assert!(w.shows("0:39   2 / 4") || w.shows("0:38   2 / 4"));
        // Going on to another picture does not end the pause.
        w.key(Key::Space);
        w.key(Key::ArrowRight);
        assert!(w.shows("Paused   3 / 4"));
        w.wait(1000.);
        assert_eq!(w.shown(), Some(13));
        w.key(Key::Space);
        w.wait(50.);
        assert_eq!(w.shown(), Some(13));
        w.wait(10.);
        assert_eq!(w.shown(), Some(14));
    }

    #[test]
    fn it_draws_once_a_second_and_never_while_paused() {
        let mut w = Window::started();
        for left in (56..60).rev() {
            let next = w.sleeps();
            assert!(next > Duration::ZERO && next <= Duration::from_secs(1));
            w.wait(next.as_secs_f64());
            assert!(w.shows(&format!("0:{left}   1 / 4")), "{left}");
        }
        w.key(Key::Space);
        assert_eq!(w.sleeps(), Duration::MAX);
    }

    #[test]
    fn the_last_seconds_stand_out() {
        let ink = |w: &Window| {
            let mut texts = w.h.output().shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().contains(" / 4") => Some(t),
                _ => None,
            });
            let text = texts.next().unwrap();
            let board = w.h.state().widget.rect();
            assert!(board.shrink(12.).contains_rect(text.visual_bounding_rect()));
            assert!(text.pos.x > board.right() - 120. && text.pos.y > board.bottom() - 50.);
            text.galley.job.sections[0].format.color
        };
        let coral = Color32::from_hex(CORAL).unwrap();
        let mut w = Window::started();
        w.key(Key::ArrowRight);
        w.wait(54.);
        assert_ne!(ink(&w), coral);
        w.wait(1.5);
        assert_eq!(ink(&w), coral);
        w.wait(5.);
        assert_eq!(w.shown(), Some(13));
        assert_ne!(ink(&w), coral);
    }

    #[test]
    fn the_end_leaves_everything_as_it_was() {
        for hidden in [false, true] {
            let mut w = window();
            w.click("Pen");
            w.ask();
            w.h.state_mut().hidden = hidden;
            w.click("Start");
            let state = |w: &Window| {
                let app = w.h.state();
                let board = lock(&app.board);
                assert_eq!(board.selection, [1, 11]);
                assert_eq!(app.hidden, hidden);
                assert_eq!(app.widget.tools.tool(), refdesk_ui::Tool::Pen);
                assert!(!app.unsaved(&board));
                (revision_and_view(&board), board.doc.items.clone())
            };
            let before = state(&w);
            // None of this is for the board, nor for the tool.
            let at = w.h.state().widget.rect().center();
            w.h.hover_at(at);
            for pressed in [true, false, true, false, true] {
                w.h.event(Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
            w.h.hover_at(at + vec2(50., 50.));
            w.h.event(Event::PointerButton {
                pos: at + vec2(50., 50.),
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            });
            w.h.event(Event::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta: vec2(0., 3.),
                phase: TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            });
            for key in [Key::Delete, Key::Tab, Key::F, Key::V, Key::T, Key::Enter] {
                w.key(key);
            }
            for key in [Key::Z, Key::D, Key::A, Key::F, Key::S] {
                w.h.key_press_modifiers(Modifiers::COMMAND, key);
                w.h.run();
            }
            assert!(w.shown().is_some() && w.shows("   1 / 4"));
            w.key(Key::ArrowRight);
            w.key(Key::Escape);
            assert_eq!(w.shown(), None);
            let after = state(&w);
            assert_eq!(after.0, before.0);
            assert!(Arc::ptr_eq(&after.1, &before.1));
            assert_eq!(w.shows("Board menu"), !hidden);
        }
    }

    #[test]
    fn a_picture_deleted_meanwhile_is_left_out() {
        let mut w = Window::started();
        w.key(Key::ArrowRight);
        w.wait(30.);
        // One before, and one to come.
        w.change(|items| items.retain(|i| i.id != 11 && i.id != 13));
        w.wait(1.);
        assert_eq!(w.shown(), Some(12));
        assert!(w.shows("0:29   1 / 2") || w.shows("0:28   1 / 2"));
        // The one that is shown: the next has all of its time.
        w.change(|items| items.retain(|i| i.id != 12));
        w.wait(1.);
        assert_eq!(w.shown(), Some(14));
        assert!(w.shows("1:00   1 / 1"));
        w.change(|items| items.retain(|i| i.id != 14));
        w.wait(1.);
        assert_eq!(w.shown(), None);
        assert!(w.shows("Board menu"));
    }

    #[test]
    fn it_ends_with_the_board() {
        let mut w = Window::started();
        let other = tempfile::tempdir().unwrap();
        let fresh = Board::open(other.path().to_owned()).unwrap();
        w.h.state_mut()
            .start_leaving(Leaving::Open(Box::new(fresh), None));
        for _ in 0..SETTLES {
            w.h.step();
            assert_eq!(w.shown(), None);
        }
        assert_eq!(
            lock(&w.h.state().board).root,
            other.path().canonicalize().unwrap()
        );

        let mut w = Window::started();
        w.h.state_mut().start_leaving(Leaving::Close);
        w.h.step();
        assert_eq!(w.shown(), None);
    }
}
