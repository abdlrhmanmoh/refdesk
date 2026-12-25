//! This window among the other ones of the same person. Each shows a board of its
//! own. The AIs have one way in, which leads to one window at a time.

use super::jobs::Task;
use super::toolbar::Help;
use super::{Asking, BoardApp, lock};
use crate::others::{Ear, Wish};
use crate::settings;
use egui::{Context, UserAttentionType, ViewportCommand};
use std::time::{Duration, Instant};

/// How long another window may take to let go of the way in.
const HANDOVER: Duration = Duration::from_secs(3);

impl BoardApp {
    /// Ctrl with plus, minus and 0 change the size of the controls, as in a
    /// browser, also while a field has the other keys.
    pub(super) fn size_keys(&mut self, ctx: &Context) {
        use egui::gui_zoom::kb_shortcuts::{ZOOM_IN, ZOOM_IN_SECONDARY, ZOOM_OUT, ZOOM_RESET};
        let pressed = |key| ctx.input_mut(|i| i.consume_shortcut(key));
        let look = if pressed(&ZOOM_IN) || pressed(&ZOOM_IN_SECONDARY) {
            self.look.step(true)
        } else if pressed(&ZOOM_OUT) {
            self.look.step(false)
        } else if pressed(&ZOOM_RESET) {
            self.look.sized(100)
        } else {
            return;
        };
        self.look = look;
        ctx.request_repaint();
    }

    /// Write down how the person wants the window to look, and tell the others.
    pub(super) fn keep_look(&mut self) {
        if let Some(done) = self.keeping.as_ref().and_then(Task::poll) {
            self.keeping = None;
            match done {
                Some(Err(e)) => self.error = Some(format!("{e:#}")),
                _ => {
                    if let Some(others) = &self.others {
                        others.tell_later(Wish::Settings);
                    }
                }
            }
        }
        if let Some(home) = &self.files.home
            && self.keeping.is_none()
            && self.look != self.kept
        {
            self.kept = self.look;
            let (home, look) = (home.clone(), self.look);
            self.keeping = Some(Task::start(&self.wake, move || {
                settings::set_look(&home, look)
            }));
        }
    }

    /// Hear from other windows, and be found by a second start.
    pub(super) fn meet_others(&mut self) {
        let (board, wishes, wake) = (self.board.clone(), self.wishes.clone(), self.wake.clone());
        let hear = move |wish: Wish| {
            let mine = match &wish {
                // Its name came as text, which not every name is.
                Wish::Board(path, _) => {
                    lock(&board).root.to_string_lossy() == path.to_string_lossy()
                }
                Wish::Settings | Wish::LetGo => true,
            };
            if mine {
                lock(&wishes).push(wish);
                wake.now();
            }
            mine
        };
        let dir = self.socket.parent().map(ToOwned::to_owned);
        match Ear::open(&dir.unwrap_or_default(), hear) {
            Ok(ear) => self.others = Some(ear),
            Err(e) => eprintln!("Refdesk cannot hear from its other windows: {e}"),
        }
    }

    pub(super) fn poll_others(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let wishes = std::mem::take(&mut *lock(&self.wishes));
        for wish in wishes {
            match wish {
                Wish::Board(_, token) => come_forward(ctx, frame, token),
                Wish::LetGo => self.close_door(),
                Wish::Settings => {
                    if let Some(home) = &self.files.home {
                        // Not over a choice made here that is still to be written.
                        if self.look == self.kept && self.keeping.is_none() {
                            self.look = settings::look(home);
                            self.kept = self.look;
                        }
                        self.gate.set_asks(settings::asks_files(home));
                        let on = settings::ai(home) == Some(true);
                        self.switch_ai(on);
                        if !on && self.help == Some(Help::Assistants) {
                            self.help = None;
                        }
                    }
                }
            }
            ctx.request_repaint();
        }
        // The window that had the way in may be gone since this one was in use.
        let focused = ctx.input(|i| i.raw.focused);
        let before = std::mem::replace(&mut self.focused, focused);
        let returned = focused && !before;
        let taking = self.taking.is_some_and(|until| Instant::now() < until);
        if self.ai && self.server.is_none() && (returned || taking) {
            self.open_door();
        }
        if self.server.is_some() || !taking {
            self.taking = None;
        } else {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    /// Whether AIs come to this window.
    pub(super) fn has_door(&self) -> bool {
        self.server.is_some()
    }

    /// Have the AIs come to this window from now on.
    pub(super) fn take_door(&mut self) {
        if let Some(others) = &self.others {
            others.tell_later(Wish::LetGo);
        }
        self.taking = Some(Instant::now() + HANDOVER);
    }

    /// Open the way in here, unless another window has it.
    pub(super) fn open_door(&mut self) {
        let mut server = refdesk_mcp::Server::new(self.host.clone());
        if server.listen_socket(&self.socket).is_ok() {
            self.server = Some(server);
        }
    }

    /// End everything that has to do with an AI being here.
    pub(super) fn close_door(&mut self) {
        // Nobody waits any more, so that the server ends at once.
        self.company.switch(false);
        self.desk.dismiss();
        self.gate.forget();
        self.company.forget();
        self.ask = Default::default();
        self.asking = Asking::default();
        self.server = None;
        self.company.switch(self.ai);
    }
}

/// Where the desktop does not let a window do that by itself, it marks it.
/// `token` is from the program that was just started, which may.
fn come_forward(ctx: &Context, frame: &eframe::Frame, token: Option<String>) {
    #[cfg(target_os = "linux")]
    if let Some(token) = token
        && wayland::activate(frame, token).is_some()
    {
        return;
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (frame, token);
    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(ViewportCommand::Focus);
    let kind = UserAttentionType::Informational;
    ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(kind));
}

/// winit can activate a window with a token only while making it.
#[cfg(target_os = "linux")]
mod wayland {
    use wayland_client::{
        Connection, Dispatch, Proxy, QueueHandle,
        backend::{Backend, ObjectId},
        delegate_noop,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_registry, wl_surface::WlSurface},
    };
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
    use winit::raw_window_handle::{
        HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
    };

    struct Nothing;
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Nothing {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    delegate_noop!(Nothing: ignore XdgActivationV1);

    /// `None` when this is no Wayland window, or the desktop does not offer it.
    pub(super) fn activate(frame: &eframe::Frame, token: String) -> Option<()> {
        let RawDisplayHandle::Wayland(display) = frame.display_handle().ok()?.as_raw() else {
            return None;
        };
        let RawWindowHandle::Wayland(window) = frame.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: both belong to the live window of the frame being drawn, and
        // nothing made from them here outlives this call.
        let (connection, surface) = unsafe {
            let backend = Backend::from_foreign_display(display.display.as_ptr().cast());
            let surface = window.surface.as_ptr().cast();
            (
                Connection::from_backend(backend),
                ObjectId::from_ptr(WlSurface::interface(), surface).ok()?,
            )
        };
        let surface = WlSurface::from_id(&connection, surface).ok()?;
        // A queue of our own: what winit waits for is not touched.
        let (globals, queue) = registry_queue_init::<Nothing>(&connection).ok()?;
        let activation: XdgActivationV1 = globals.bind(&queue.handle(), 1..=1, ()).ok()?;
        activation.activate(token, &surface);
        activation.destroy();
        connection.flush().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::board;
    use super::*;
    use crate::others::tell_all;
    use egui_kittest::{Harness, kittest::Queryable};
    use serde_json::json;
    use std::{path::Path, thread};

    type Window = Harness<'static, BoardApp>;

    /// A window on a board of its own; `home` is what they share.
    fn window(home: &Path) -> (tempfile::TempDir, Window) {
        let (board, dir) = board();
        let socket = home.join("ipc/live.sock");
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280., 760.))
            .build_eframe(|_| {
                let ai = settings::ai(home) == Some(true);
                let mut app = BoardApp::build(board, socket, ai);
                app.files.home = Some(home.to_owned());
                app.meet_others();
                app
            });
        h.run();
        (dir, h)
    }

    fn shows(h: &Window, part: &str) -> bool {
        h.query_all_by_label_contains(part).next().is_some()
    }

    fn until(windows: &mut [&mut Window], what: &str, done: impl Fn(&[&mut Window]) -> bool) {
        let limit = Instant::now() + Duration::from_secs(20);
        while !done(windows) {
            assert!(Instant::now() < limit, "never happened: {what}");
            thread::sleep(Duration::from_millis(1));
            windows.iter_mut().for_each(|h| h.step());
        }
    }

    /// The board that a call by an AI reaches.
    fn reached(home: &Path) -> Option<String> {
        let read = refdesk_mcp::call(&home.join("ipc/live.sock"), "board_read", json!({}));
        let state: serde_json::Value = serde_json::from_str(&read.ok()?.text[0]).ok()?;
        Some(state["project_path"].to_string())
    }

    fn root(h: &Window) -> String {
        json!(lock(&h.state().board).root).to_string()
    }

    #[test]
    fn the_switch_holds_for_every_window() {
        let home = tempfile::tempdir().unwrap();
        settings::set_ai(home.path(), true).unwrap();
        let (_a, mut a) = window(home.path());
        let (_b, mut b) = window(home.path());
        assert!(a.state().has_door() && b.state().ai && !b.state().has_door());
        // Switched off in the one that the AIs do not even come to.
        b.state_mut().help = Some(Help::Settings);
        b.run();
        b.get_by_label("Allow AI assistants").click();
        b.run();
        until(&mut [&mut a], "off", |w| !w[0].state().ai);
        assert_eq!(reached(home.path()), None);
        assert!(!shows(&a, "AI"));
        b.get_by_label("Allow AI assistants").click();
        b.run();
        until(&mut [&mut a], "on", |w| w[0].state().ai);
        assert_eq!(reached(home.path()), Some(root(&b)));
    }

    #[test]
    fn the_ais_come_to_the_window_that_asks_for_them() {
        let home = tempfile::tempdir().unwrap();
        settings::set_ai(home.path(), true).unwrap();
        let (_a, mut a) = window(home.path());
        let (_b, mut b) = window(home.path());
        assert_eq!(reached(home.path()), Some(root(&a)));
        a.run();
        assert!(shows(&a, "is working"));
        b.get_by_label("AI is at your other window").click();
        b.run();
        b.get_by_label("Use AI in this window").click();
        until(&mut [&mut a, &mut b], "handed over", |w| {
            w[1].state().has_door()
        });
        assert!(!a.state().has_door());
        assert_eq!(reached(home.path()), Some(root(&b)));
        a.run();
        assert!(shows(&a, "AI is at your other window"));
        // Once that is closed, the other gets it back when it is used again.
        drop(b);
        for focused in [false, true] {
            a.input_mut().focused = focused;
            a.step();
        }
        assert_eq!(reached(home.path()), Some(root(&a)));
    }

    #[test]
    fn a_second_start_finds_the_window_with_its_board() {
        let home = tempfile::tempdir().unwrap();
        let (_a, mut a) = window(home.path());
        let (_b, _other) = window(home.path());
        let ipc = home.path().join("ipc");
        let wish = |root| Wish::Board(root, None);
        let mine = lock(&a.state().board).root.clone();
        assert!(!tell_all(&ipc, &wish(home.path().join("none.refdesk"))));
        assert!(tell_all(&ipc, &wish(mine)));
        a.step();
        let sent = &a.output().viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(sent.contains(&ViewportCommand::Focus), "{sent:?}");
    }
}
