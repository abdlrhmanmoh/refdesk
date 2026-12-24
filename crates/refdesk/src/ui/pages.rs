//! PDFs on their way to the board: how far they are, and for a long one the
//! question which of its pages are wanted.

use super::{BoardApp, dialog, lock, name_of};
use crate::{
    host::Wake,
    pdf::{self, Pages, Pdf},
};
use anyhow::Result;
use egui::{Id, Key, Modifiers, TextEdit, text::CCursor, text::CCursorRange};
use refdesk_engine::{archive::Storage, assets};
use refdesk_ui::Tool;
use std::{
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
};

/// What the worker that reads a PDF shares with the window.
#[derive(Default)]
pub struct Reading {
    /// Pages done, of how many. None are wanted while no PDF is read.
    done: AtomicUsize,
    wanted: AtomicUsize,
    question: Mutex<Option<Question>>,
}

/// Which pages? Without an answer it is dropped, and so is the PDF.
struct Question {
    file: String,
    pages: usize,
    /// What the person has typed.
    text: String,
    answer: mpsc::Sender<Vec<usize>>,
    /// Not drawn yet.
    fresh: bool,
}

impl Reading {
    /// Read `path` on a worker, and wait there for the person to choose if it has
    /// many pages. `None` if it is no PDF.
    pub fn read(
        &self,
        storage: &Storage,
        path: &Path,
        cancel: &AtomicBool,
        wake: &Wake,
    ) -> Result<Option<Pages>> {
        let Some(pdf) = Pdf::open(path, &assets::open_any, cancel)? else {
            return Ok(None);
        };
        let pages = match pdf.pages {
            count @ ..=pdf::UNASKED => (1..=count).collect(),
            count => self.ask(name_of(path), count, cancel, wake),
        };
        self.wanted.store(pages.len(), Ordering::SeqCst);
        let read = pdf.import(storage, &pages, None, cancel, |done| {
            self.done.store(done, Ordering::SeqCst);
            wake.now();
        });
        self.wanted.store(0, Ordering::SeqCst);
        read.map(Some)
    }

    /// Empty if the person wants none of it.
    fn ask(&self, file: String, pages: usize, cancel: &AtomicBool, wake: &Wake) -> Vec<usize> {
        let (answer, answered) = mpsc::channel();
        *lock(&self.question) = Some(Question {
            file,
            pages,
            text: format!("1-{}", pdf::UNASKED),
            answer,
            fresh: true,
        });
        // `dismiss` may have come just before the question.
        if cancel.load(Ordering::SeqCst) {
            self.dismiss();
        }
        wake.now();
        answered.recv().unwrap_or_default()
    }

    pub fn dismiss(&self) {
        lock(&self.question).take();
    }

    /// Such as "page 3 of 40".
    pub fn progress(&self) -> Option<String> {
        let wanted = self.wanted.load(Ordering::SeqCst);
        let at = (self.done.load(Ordering::SeqCst) + 1).min(wanted);
        (wanted > 0).then(|| format!("page {at} of {wanted}"))
    }
}

impl Question {
    /// True when it is settled.
    fn ui(&mut self, ui: &mut egui::Ui) -> bool {
        ui.set_max_width(300.);
        // A blinking caret would keep an idle window drawing.
        ui.visuals_mut().text_cursor.blink = false;
        ui.label(format!("{} has {} pages.", self.file, self.pages));
        ui.add_space(8.);
        let field = Id::unique("pdf_pages");
        if ui.memory(|m| m.focused().is_none()) {
            ui.memory_mut(|m| m.request_focus(field));
        }
        if std::mem::take(&mut self.fresh) {
            // Typing replaces what is there.
            let mut state = egui::text_edit::TextEditState::default();
            let all = CCursorRange::two(CCursor::new(0), CCursor::new(self.text.len()));
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), field);
        }
        ui.horizontal(|ui| {
            let name = ui.label("Pages");
            ui.add(TextEdit::singleline(&mut self.text).id(field))
                .labelled_by(name.id);
        });
        let chosen = pdf::parse(&self.text, self.pages);
        let count = chosen.as_ref().map_or(0, Vec::len);
        if count > pdf::MOST {
            ui.label(format!("At most {} at once.", pdf::MOST));
        }
        ui.add_space(8.);
        let label = match count {
            0 => "Add pages".into(),
            1 => "Add 1 page".into(),
            n => format!("Add {n} pages"),
        };
        let fits = (1..=pdf::MOST).contains(&count);
        let add = ui.add_enabled(fits, egui::Button::new(label)).clicked();
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        let settled = fits && (add || enter);
        if settled && let Some(pages) = chosen {
            let _ = self.answer.send(pages);
        }
        settled
    }
}

impl BoardApp {
    /// Whether the person is asked for pages now. Not in the middle of something.
    pub(super) fn asks_pages(&self) -> bool {
        let asked = |a: &super::Adding| lock(&a.pdf.question).is_some();
        self.adding.as_ref().is_some_and(asked)
            && !self.leaving()
            && !self.widget.busy()
            && !self.widget.editing()
            && !self.ask.is_open()
            && !self.slideshow.asking()
            && self.navigator.is_none()
            && self.help.is_none()
    }

    pub(super) fn pages_dialog(&mut self, ctx: &egui::Context) {
        if !self.asks_pages() {
            return;
        }
        let Some(adding) = &self.adding else {
            return;
        };
        let mut open = lock(&adding.pdf.question);
        let Some(question) = &mut *open else {
            return;
        };
        let shown = dialog("pages", "Add pages").show(ctx, |ui| question.ui(ui));
        if shown.inner || shown.should_close() {
            *open = None;
            ctx.request_repaint();
        }
    }

    /// Whether Escape would stop the pages that are on their way.
    pub(super) fn escape_stops_pages(&self) -> bool {
        let reading = |a: &super::Adding| {
            a.pdf.progress().is_some() && !a.cancel.load(Ordering::SeqCst) && a.ready.is_none()
        };
        self.adding.as_ref().is_some_and(reading)
            && !self.hidden
            && !self.leaving()
            && !self.widget.busy()
            && self.widget.tools.tool() == Tool::Select
    }

    /// Escape, before the board takes it.
    pub(super) fn stop_pages(&mut self, ctx: &egui::Context) {
        if self.escape_stops_pages()
            && !egui::Popup::is_any_open(ctx)
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
            && let Some(adding) = &mut self.adding
        {
            adding.stop();
            self.toast.show("Stopped. Nothing was added");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Pick,
        tests::{app, board},
    };
    use super::*;
    use crate::pdf::samples;
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_core::Shape;
    use refdesk_engine::board::Board;
    use std::{
        fs,
        path::PathBuf,
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };

    struct Window {
        h: Harness<'static, BoardApp>,
        dir: tempfile::TempDir,
    }

    impl Window {
        /// With two notes and a line on the board.
        fn new() -> Self {
            let (board, dir) = board();
            Self {
                h: app(board, &dir.path().join("live.sock")),
                dir,
            }
        }

        fn file(&self, name: &str, pdf: &[u8]) -> PathBuf {
            let path = self.dir.path().join(name);
            fs::write(&path, pdf).unwrap();
            path
        }

        fn drop(&mut self, files: &[PathBuf]) {
            self.h.state_mut().dropped(files.to_vec());
            self.h.step();
        }

        fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
            let limit = Instant::now() + Duration::from_secs(60);
            while !done(self) {
                assert!(Instant::now() < limit, "never happened: {what}");
                thread::sleep(Duration::from_millis(1));
                self.h.step();
            }
        }

        fn idle(&mut self) {
            self.until("the files", |w| w.h.state().adding.is_none());
            self.h.step();
        }

        fn shows(&self, part: &str) -> bool {
            self.h.query_all_by_label_contains(part).next().is_some()
        }

        fn key(&mut self, key: Key) {
            self.h.key_press(key);
            self.h.step();
        }

        /// The names of the pictures, from back to front.
        fn names(&self) -> Vec<String> {
            let board = lock(&self.h.state().board);
            let name = |item: &refdesk_core::Item| match &item.shape {
                Shape::Image(p) => Some(p.name.clone()),
                _ => None,
            };
            board.doc.items.iter().filter_map(name).collect()
        }

        fn stored(&self) -> usize {
            fs::read_dir(self.dir.path().join("images")).map_or(0, Iterator::count)
        }

        /// Drop a PDF with this many pages, too many to add without a question.
        fn drop_long(&mut self, pages: usize) {
            let path = self.file("anatomy.pdf", &samples::pages(pages));
            self.drop(&[path]);
            self.until("the question", |w| w.h.state().asks_pages());
            self.h.run();
            assert!(self.shows(&format!("anatomy.pdf has {pages} pages.")));
        }

        fn write(&mut self, pages: &str) {
            let field = self
                .h
                .get_by_role_and_label(egui::accesskit::Role::TextInput, "Pages");
            field.type_text(pages);
            self.h.run();
        }
    }

    #[test]
    fn the_pages_of_a_dropped_pdf_become_pictures_in_rows_in_one_step() {
        let mut w = Window::new();
        let path = w.file("anatomy.pdf", &samples::pages(6));
        w.drop(&[path]);
        w.until("progress", |w| w.shows("Adding page 2 of 6…"));
        w.idle();
        let expected: Vec<_> = (1..=6).map(|n| format!("anatomy, page {n}")).collect();
        assert_eq!(w.names(), expected);
        let board = w.h.state().board.clone();
        let mut board = lock(&board);
        let pages: Vec<_> = board.doc.items[3..].iter().map(|i| i.bounds).collect();
        let ids: Vec<u64> = board.doc.items[3..].iter().map(|i| i.id).collect();
        assert_eq!(board.selection, ids);
        let after = |a: &[f64; 4], b: &[f64; 4]| {
            let row = (a[1] - b[1]).abs() < 0.01;
            row && b[0] > a[0] + a[2] || !row && b[1] > a[1] + a[3]
        };
        assert!(pages.windows(2).all(|p| after(&p[0], &p[1])), "{pages:?}");
        assert!(pages[5][1] > pages[0][1], "more than one row");
        board.history(false).unwrap();
        assert_eq!(board.doc.items.len(), 3);
        drop(board);
        assert!(w.h.state().notices.is_empty());
    }

    #[test]
    fn a_pdf_can_be_chosen_with_pictures_and_what_fails_is_said() {
        let mut w = Window::new();
        let pages = [samples::page(1), samples::bomb(), samples::page(3)];
        let pdf = w.file("Hands.PDF", &samples::file(&pages, ""));
        let picture = w.dir.path().join("z.png");
        image::RgbaImage::new(8, 6).save(&picture).unwrap();
        w.h.state_mut().pick = Box::new(move |pick| {
            assert_eq!(pick, Pick::Files);
            let files = vec![pdf.clone(), picture.clone()];
            Box::pin(async move { files })
        });
        w.h.key_press_modifiers(Modifiers::COMMAND, Key::O);
        w.until("the files", |w| w.names().len() == 3);
        w.idle();
        assert_eq!(w.names(), ["Hands, page 1", "Hands, page 3", "z.png"]);
        assert!(w.shows("Not added: Hands.PDF (page 2 could not be read)"));
    }

    #[test]
    fn a_long_pdf_asks_which_pages() {
        let mut w = Window::new();
        w.drop_long(230);
        assert!(w.shows("Add 40 pages"));
        // What is typed replaces the range that was suggested.
        for (typed, button) in [
            ("1-230", "Add 230 pages"),
            (",231", "Add pages"),
            ("\u{8}", "Add 2"),
        ] {
            if typed == "\u{8}" {
                for _ in 0..4 {
                    w.key(Key::Backspace);
                }
            } else {
                w.write(typed);
            }
            w.h.run();
            assert!(w.shows(button), "{typed}");
        }
        assert!(w.shows("At most 200 at once."));
        w.key(Key::Enter);
        assert!(w.h.state().asks_pages(), "too many");
        w.h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        w.h.run();
        w.write("229-230, 5, 7");
        assert!(!w.shows("At most"));
        w.h.get_by_label("Add 4 pages").click();
        w.h.step();
        w.idle();
        let expected = [5, 7, 229, 230].map(|n| format!("anatomy, page {n}"));
        assert_eq!(w.names(), expected);
        assert!(w.h.state().notices.is_empty());
    }

    #[test]
    fn keys_belong_to_the_question_and_escape_adds_nothing() {
        let mut w = Window::new();
        lock(&w.h.state().board).selection = vec![1];
        w.drop_long(41);
        w.key(Key::Delete);
        w.key(Key::P);
        w.h.key_press_modifiers(Modifiers::COMMAND, Key::F);
        w.h.step();
        assert!(w.h.state().navigator.is_none());
        assert_eq!(w.h.state().widget.tools.tool(), Tool::Select);
        assert_eq!(lock(&w.h.state().board).doc.items.len(), 3);
        w.key(Key::Escape);
        w.idle();
        assert_eq!(lock(&w.h.state().board).selection, [1]);
        assert!(w.names().is_empty() && w.h.state().notices.is_empty());
    }

    #[test]
    fn escape_stops_the_pages_on_their_way() {
        let mut w = Window::new();
        // The last page alone would take seconds.
        let mut pages: Vec<_> = (1..=2).map(samples::page).collect();
        pages.push(samples::endless());
        let path = w.file("anatomy.pdf", &samples::file(&pages, ""));
        w.drop(&[path]);
        w.until("the last page", |w| {
            w.shows("Adding page 3 of 3…   Esc to stop")
        });
        assert_eq!(w.stored(), 2);
        let since = Instant::now();
        w.key(Key::Escape);
        assert!(w.shows("Stopped. Nothing was added"));
        w.idle();
        assert!(
            since.elapsed() < Duration::from_secs(2),
            "{:?}",
            since.elapsed()
        );
        w.until("the files to go", |w| w.stored() == 0);
        assert!(w.names().is_empty());
    }

    #[test]
    fn another_board_gets_neither_the_pages_nor_the_question() {
        let mut w = Window::new();
        let other = |name: &str| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(name);
            Board::open(path.clone()).unwrap().save().unwrap();
            (path, dir)
        };
        let (next, _next) = other("next");
        let pages = [samples::page(1), samples::endless()];
        let path = w.file("anatomy.pdf", &samples::file(&pages, ""));
        w.drop(&[path]);
        w.until("the second page", |w| w.shows("Adding page 2 of 2"));
        w.h.state_mut().open(next);
        w.until("the other board", |w| {
            lock(&w.h.state().board).root.ends_with("next")
        });
        w.idle();
        assert!(lock(&w.h.state().board).doc.items.is_empty());
        assert!(w.shows("1 file was not added: another board was opened"));
        w.until("the files to go", |w| w.stored() == 0);

        w.drop_long(41);
        let (last, _last) = other("last");
        w.h.state_mut().open(last);
        w.until("the last board", |w| {
            lock(&w.h.state().board).root.ends_with("last")
        });
        w.idle();
        assert!(!w.h.state().asks_pages());
        assert!(w.names().is_empty());
    }

    #[test]
    fn a_locked_pdf_says_only_that() {
        let mut w = Window::new();
        let locked = w.file("locked.pdf", &samples::locked());
        w.drop(std::slice::from_ref(&locked));
        w.idle();
        w.h.get_by_label("This PDF has a password.");
        assert!(!w.shows("Not added") && !w.shows("locked.pdf"));
        w.h.state_mut().notices.clear();
        // Among others it has to be told which one it was.
        let good = w.file("good.pdf", &samples::pages(1));
        w.drop(&[good, locked]);
        w.idle();
        assert!(w.shows("Not added: locked.pdf (This PDF has a password.)"));
        assert_eq!(w.names(), ["good, page 1"]);
    }

    #[test]
    fn the_question_waits_for_a_note_being_typed_and_for_a_closing_window() {
        let mut w = Window::new();
        let path = w.file("anatomy.pdf", &samples::pages(41));
        w.h.state_mut().help = Some(super::super::Help::Shortcuts);
        w.drop(&[path]);
        let asked = |w: &Window| {
            let adding = w.h.state().adding.as_ref();
            adding.is_some_and(|a| lock(&a.pdf.question).is_some())
        };
        w.until("the question", asked);
        w.h.run();
        assert!(!w.shows("anatomy.pdf has"));
        w.key(Key::Escape);
        w.h.run();
        assert!(asked(&w) && w.shows("anatomy.pdf has 41 pages."));
        // One that closes has a question of its own, which settles this one too.
        let input = w.h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT);
        input.unwrap().events.push(egui::ViewportEvent::Close);
        w.h.step();
        w.h.step();
        assert!(!w.shows("anatomy.pdf has"));
        w.h.get_by_label("Don’t add them").click();
        w.idle();
        assert!(w.names().is_empty());
    }

    #[test]
    fn a_folder_with_a_pdf_gives_its_pages_too() {
        let mut w = Window::new();
        fs::create_dir(w.dir.path().join("refs")).unwrap();
        w.file("refs/a.pdf", &samples::pages(2));
        let folder = Arc::new(w.dir.path().join("refs"));
        w.drop(std::slice::from_ref(&*folder));
        w.idle();
        assert_eq!(w.names(), ["a, page 1", "a, page 2"]);
    }
}
