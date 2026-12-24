//! The links of notes: a hint with the address, and opening it in the person's
//! browser. Boards come from other people, so an address is not trusted.

use super::BoardApp;
use super::jobs::Task;
use crate::company::plainly;
use refdesk_engine::platform;
use std::{sync::Arc, time::Duration};

/// How long the pointer is on a link before the hint shows, in seconds.
const REST: f64 = 0.5;
/// How much of a long address the hint shows, in letters.
const SHOWN: usize = 200;

/// Hands a web address to the system. False when that did not work.
type Browser = Arc<dyn Fn(&str) -> bool + Send + Sync>;

pub(super) struct Links {
    browser: Browser,
    /// The last one asked for; one before it is no longer worth a message.
    opening: Option<Task<bool>>,
    hint: Option<Hint>,
}

struct Hint {
    address: Arc<str>,
    /// When it shows, in egui's time.
    due: f64,
    /// Around the pointer as it was then.
    at: Option<egui::Rect>,
}

impl Default for Links {
    fn default() -> Self {
        Self {
            browser: Arc::new(system_browser),
            opening: None,
            hint: None,
        }
    }
}

/// Whether this can only be a web page: not a file, a program or anything else
/// a system would open by its address.
fn is_web(address: &str) -> bool {
    let web = address.split_once("://").is_some_and(|(scheme, rest)| {
        !rest.is_empty()
            && ["http", "https"]
                .iter()
                .any(|web| scheme.eq_ignore_ascii_case(web))
    });
    web && !address.contains(|c: char| c.is_whitespace() || c.is_control())
}

/// The address with nothing in it that could make it look like another. A long
/// one is cut, but never before the end of the name of the site.
fn shown(address: &str) -> String {
    let name = address.find("://").map_or(0, |n| n + 3);
    let site = address[name..]
        .find(['/', '\\', '?', '#'])
        .map_or(address.len(), |n| name + n);
    let cut = address.char_indices().nth(SHOWN);
    let end = cut.map_or(address.len(), |(n, _)| n.max(site));
    let mut out = plainly(&address[..end]);
    if end < address.len() {
        out.push('…');
    }
    out
}

impl BoardApp {
    /// Open the link that was clicked, and tell about the one pointed at.
    pub(super) fn links(&mut self, ctx: &egui::Context) {
        if let Some(address) = self.widget.take_link() {
            self.open_link(address);
        }
        if let Some(opened) = self.links.opening.as_ref().and_then(Task::poll) {
            self.links.opening = None;
            if opened != Some(true) {
                self.toast.show("The link could not be opened.");
            }
        }
        self.link_hint(ctx);
    }

    fn open_link(&mut self, address: Arc<str>) {
        if !is_web(&address) {
            self.toast.show("Only web addresses can be opened.");
            return;
        }
        let browser = self.links.browser.clone();
        self.links.opening = Some(Task::start(&self.wake, move || browser(&address)));
    }

    fn link_hint(&mut self, ctx: &egui::Context) {
        let Some(address) = self.widget.link() else {
            self.links.hint = None;
            return;
        };
        let (now, pointer) = ctx.input(|i| (i.time, i.pointer.hover_pos()));
        let hint = match &mut self.links.hint {
            Some(hint) if hint.address == *address => hint,
            hint => hint.insert(Hint {
                address: address.clone(),
                due: now + REST,
                at: None,
            }),
        };
        if now < hint.due {
            ctx.request_repaint_after(Duration::from_secs_f64(hint.due - now));
            return;
        }
        // It stays put, clear of the pointer, while that moves along the link.
        let Some(at) = hint
            .at
            .or_else(|| pointer.map(|p| egui::Rect::from_center_size(p, egui::vec2(0., 28.))))
        else {
            return;
        };
        hint.at = Some(at);
        egui::Tooltip::always_open(
            ctx.clone(),
            egui::LayerId::background(),
            egui::Id::unique("link_hint"),
            at,
        )
        .show(|ui| {
            ui.label(shown(&hint.address));
            ui.weak(platform::keys("Ctrl + click opens it"));
        });
    }
}

/// Only for a worker: it may last until the browser is closed.
fn system_browser(address: &str) -> bool {
    assert!(!cfg!(test), "tests must not open a browser");
    open(address)
}

#[cfg(unix)]
fn open(address: &str) -> bool {
    use std::{
        env,
        os::unix::process::CommandExt,
        process::{Command, Stdio},
    };
    let mut command = Command::new(match cfg!(target_os = "macos") {
        true => "open",
        false => "xdg-open",
    });
    command
        .arg(address)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Ctrl+C in the terminal Refdesk was started from is not for the browser.
        .process_group(0);
    // An AppImage puts its own libraries first, which are not for the browser.
    if let (Some(ours), Some(all)) = (env::var_os("APPDIR"), env::var_os("LD_LIBRARY_PATH"))
        && let Ok(others) =
            env::join_paths(env::split_paths(&all).filter(|p| !p.starts_with(&ours)))
    {
        command.env("LD_LIBRARY_PATH", others);
    }
    command.status().is_ok_and(|status| status.success())
}

#[cfg(windows)]
fn open(address: &str) -> bool {
    use std::ptr::null;
    use windows_sys::Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    };
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (open, address) = (wide("open"), wide(address));
    // SAFETY: both texts end in a zero and outlive the call, and the thread lets
    // go of COM only if it got it.
    unsafe {
        let com = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let done = ShellExecuteW(
            std::ptr::null_mut(),
            open.as_ptr(),
            address.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
        if com >= 0 {
            CoUninitialize();
        }
        // Up to 32 is an error.
        done as usize > 32
    }
}

#[cfg(test)]
mod tests {
    //! Boxes and links in the whole window, on a real board.

    use super::super::*;
    use super::{is_web, platform, shown};
    use egui::{CursorIcon, Event, Modifiers, PointerButton, Pos2, vec2};
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_core::Shape;
    use refdesk_text::{from_layout, note_bounds, note_layout};
    use std::sync::Mutex;

    struct Window {
        h: Harness<'static, BoardApp>,
        /// The addresses that got as far as the browser.
        opened: Arc<Mutex<Vec<String>>>,
        _dir: tempfile::TempDir,
    }

    impl Window {
        /// A board with one note, and a browser that only writes down what it
        /// is given.
        fn new(text: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut board = Board::open(dir.path().to_owned()).unwrap();
            let bounds = note_bounds([-300., -150.], text, 16., Some(600.), None);
            let shape = Shape::Note {
                text: text.into(),
                min_height: None,
            };
            let note = Item::new(0, shape, bounds, "#ffe4a1", 16.);
            board.apply_edit(Edit::Add(vec![note])).unwrap();
            board.doc.view = View {
                center: [0., 0.],
                zoom: 1.,
            };
            let socket = dir.path().join("live.sock");
            let opened = Arc::new(Mutex::new(Vec::new()));
            let list = opened.clone();
            // Short frames, so that two clicks can make a double one.
            let mut h = Harness::builder()
                .with_step_dt(1. / 60.)
                .with_max_steps(tests::SETTLES)
                .build_eframe(|_| BoardApp::with_socket(board, &socket));
            h.state_mut().links.browser = Arc::new(move |address| {
                lock(&list).push(address.to_owned());
                true
            });
            h.run();
            Self {
                h,
                opened,
                _dir: dir,
            }
        }
        fn note(&self) -> Item {
            lock(&self.h.state().board).doc.items[0].clone()
        }
        fn words(&self) -> String {
            match self.note().shape {
                Shape::Note { text, .. } => text,
                _ => unreachable!(),
            }
        }
        /// Where a point of a line of the note's layout is on screen.
        fn at(&self, x: f32, line: usize) -> Pos2 {
            let note = self.note();
            let l = &note_layout(&note).unwrap().lines[line];
            let [x, y] = from_layout(&note, [x.into(), f64::from(l.y + l.h / 2.)]);
            self.h.state().widget.rect().center() + vec2(x as f32, y as f32)
        }
        fn link(&self) -> Pos2 {
            let l = note_layout(&self.note()).unwrap();
            let mut runs = l.lines.iter().enumerate().flat_map(|(n, line)| {
                let links = line.runs.iter().filter(|r| r.link.is_some());
                links.map(move |r| (n, r.x + r.w / 2.))
            });
            let (line, x) = runs.next().unwrap();
            self.at(x, line)
        }
        fn hold(&mut self, held: Modifiers) {
            self.h.event(Event::ModifiersChanged(held));
            self.h.run();
        }
        /// Several clicks in quick succession.
        fn clicks(&mut self, at: Pos2, count: usize, modifiers: Modifiers) {
            // Not together with the ones before.
            self.h.run_steps(40);
            self.hold(modifiers);
            self.h.hover_at(at);
            self.h.run();
            for pressed in [true, false].repeat(count) {
                self.h.event(Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers,
                });
                self.h.step();
            }
            self.h.run();
            self.hold(Modifiers::NONE);
        }
        /// What the browser was given, once it has all of it.
        fn opened(&mut self) -> Vec<String> {
            let limit = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while self.h.state().links.opening.is_some() {
                assert!(std::time::Instant::now() < limit, "never happened");
                std::thread::sleep(std::time::Duration::from_millis(1));
                self.h.step();
            }
            std::mem::take(&mut lock(&self.opened))
        }
        fn revision(&self) -> u64 {
            lock(&self.h.state().board).doc.revision
        }
        fn selection(&self) -> Vec<u64> {
            lock(&self.h.state().board).selection.clone()
        }
    }

    #[test]
    fn a_click_on_a_box_is_one_undo_step_and_a_double_click_is_two() {
        let text = "- [ ] buy ink\n- [x] paper";
        let mut w = Window::new(text);
        let (at, before, revision) = (w.at(8., 0), w.note(), w.revision());
        w.clicks(at, 1, Modifiers::NONE);
        assert_eq!(w.words(), "- [x] buy ink\n- [x] paper");
        assert_eq!(w.note().bounds, before.bounds);
        assert_eq!(w.revision(), revision + 1);
        assert_eq!(w.selection(), [0u64; 0]);
        lock(&w.h.state().board).history(false).unwrap();
        assert_eq!(w.note(), before);

        let revision = w.revision();
        w.clicks(at, 2, Modifiers::NONE);
        assert_eq!(w.words(), text, "ticked and unticked");
        assert_eq!(w.revision(), revision + 2);
        assert!(!w.h.state().widget.editing());
        assert_eq!(w.selection(), [0u64; 0]);

        // Beside the box a double click still types into the note.
        let at = w.at(60., 0);
        w.clicks(at, 2, Modifiers::NONE);
        assert!(w.h.state().widget.editing());
        // A click on the box is the text's then.
        let at = w.at(8., 1);
        w.clicks(at, 1, Modifiers::NONE);
        assert!(w.h.state().widget.editing());
        assert_eq!(w.words(), text);
    }

    #[test]
    fn a_double_click_on_a_locked_box_does_nothing() {
        let mut w = Window::new("- [ ] buy ink");
        let lock_it = |items: &mut Vec<Item>| {
            items[0].locked = true;
            Ok(())
        };
        lock(&w.h.state().board).change(lock_it).unwrap();
        let (at, revision) = (w.at(8., 0), w.revision());
        let view = revision_and_view(&lock(&w.h.state().board));
        w.clicks(at, 2, Modifiers::NONE);
        assert_eq!(w.revision(), revision);
        assert_eq!(revision_and_view(&lock(&w.h.state().board)), view);
        assert_eq!(w.selection(), [0u64; 0]);
    }

    #[test]
    fn ctrl_click_opens_a_link_in_the_browser() {
        let mut w = Window::new("see https://example.com/a?b=c.");
        let at = w.link();
        w.clicks(at, 1, Modifiers::NONE);
        assert_eq!(w.opened(), [""; 0]);
        assert_eq!(w.selection(), [1]);
        w.clicks(at, 1, Modifiers::COMMAND);
        assert_eq!(w.opened(), ["https://example.com/a?b=c"]);
        // Nor does this open the editor.
        w.clicks(at, 2, Modifiers::COMMAND);
        assert!(!w.h.state().widget.editing());
        w.opened();
        w.clicks(at, 2, Modifiers::NONE);
        assert!(w.h.state().widget.editing());
        assert_eq!(w.opened(), [""; 0]);
    }

    #[test]
    fn a_browser_that_does_not_open_is_told_about() {
        let mut w = Window::new("https://example.com");
        w.h.state_mut().links.browser = Arc::new(|_| false);
        let at = w.link();
        w.clicks(at, 1, Modifiers::COMMAND);
        w.opened();
        w.h.step();
        w.h.get_by_label("The link could not be opened.");
    }

    const NOT_WEB: [&str; 17] = [
        "file:///etc/passwd",
        "FiLe:///etc/passwd",
        "javascript:alert(1)",
        "JavaScript://example.com/%0aalert(1)",
        "/usr/bin/true",
        "C:\\Windows\\notepad.exe",
        "\\\\server\\share\\a.exe",
        "~/a.sh",
        "a.desktop",
        "ms-settings://home",
        "ssh://example.com",
        "data:text/html,hi",
        "mailto:a@example.com",
        "httpx://example.com",
        "-https://example.com",
        "http:",
        "",
    ];

    #[test]
    fn nothing_but_web_addresses_gets_to_the_browser() {
        // As a note would have it: its links are read from the text.
        for text in NOT_WEB.into_iter().filter(|t| !t.contains("https:")) {
            let mut w = Window::new(&format!("a {text}"));
            for x in [30., 60., 100., 140.] {
                let at = w.at(x, 0);
                w.clicks(at, 1, Modifiers::COMMAND);
            }
            assert_eq!(w.opened(), [""; 0], "{text}");
        }
        // And whatever the widget may ask for.
        let mut w = Window::new("a");
        let odd = [
            "https://example.com --new-window",
            "https://example.com\0",
            "https://a\n",
        ];
        for address in NOT_WEB.into_iter().chain(odd) {
            w.h.state_mut().open_link(address.into());
            assert_eq!(w.opened(), [""; 0], "{address:?}");
        }
        for address in ["http://a.b", "https://a.b/?c#d", "HTTPS://Example.com"] {
            w.h.state_mut().open_link(address.into());
            assert_eq!(w.opened(), [address]);
        }
        assert!(!is_web(" https://a.b") && is_web("hTTp://a.b"));
    }

    #[test]
    fn resting_on_a_link_shows_its_real_address() {
        let how = platform::keys("Ctrl + click opens it");
        // A program that looks like a picture where that letter is obeyed.
        let mut w = Window::new("https://example.com/\u{202e}gnp.exe and more");
        let at = w.link();
        w.h.hover_at(at);
        w.h.step();
        w.h.run_steps(10);
        assert!(w.h.query_by_label(&how).is_none(), "not at once");
        w.h.run_steps(30);
        w.h.get_by_label("https://example.com/\\u{202e}gnp.exe");
        w.h.get_by_label(&how);
        assert_eq!(
            w.h.output().platform_output.cursor_icon,
            CursorIcon::Default
        );

        w.hold(Modifiers::COMMAND);
        assert!(w.h.query_by_label(&how).is_none());
        assert_eq!(
            w.h.output().platform_output.cursor_icon,
            CursorIcon::PointingHand
        );
        w.hold(Modifiers::NONE);
        w.h.run_steps(40);
        w.h.get_by_label(&how);
        // Off the link it goes.
        let beside = w.at(560., 0);
        w.h.hover_at(beside);
        w.h.run();
        assert!(w.h.query_by_label(&how).is_none());
    }

    #[test]
    fn a_hint_that_shows_does_not_keep_the_window_busy() {
        let mut w = Window::new("https://example.com");
        let at = w.link();
        w.h.hover_at(at);
        w.h.run_steps(60);
        w.h.get_by_label("https://example.com");
        // The harness gives up when frames keep being asked for.
        w.h.run();
        let next = &w.h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        assert_eq!(*next, std::time::Duration::MAX);
    }

    #[test]
    fn a_long_address_is_cut_after_the_name_of_the_site() {
        assert_eq!(shown("https://a.b/c"), "https://a.b/c");
        let long = shown(&format!("https://a.b/{}", "é".repeat(500)));
        assert_eq!(long.chars().count(), 201);
        assert!(long.ends_with("é…"));
        // The site is what follows the last @, however far that is.
        let fake = format!("https://google.com{}@evil.example", "x".repeat(500));
        assert_eq!(shown(&format!("{fake}/a")), format!("{fake}…"));
        assert_eq!(shown(&fake), fake);
    }
}
