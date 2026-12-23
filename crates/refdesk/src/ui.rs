//! The desktop shell: toolbar and status around the shared board widget
//! (`refdesk-ui`), with the engine board adapted to it and the live MCP
//! server attached. Pen/note/comment editing is not in the window yet;
//! those items arrive through MCP ops.

use crate::host::{BoardHost, Desk, Waking};
use crate::open_board;
use refdesk_core::{Assets, Item, Pt, View};
use refdesk_engine::{assets, board::Board, data_dir};
use refdesk_ui::{BoardSource, BoardWidget, Surface};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The engine board as the shared widget sees it.
struct EngineSource<'a> {
    board: &'a mut Board,
    error: &'a mut Option<String>,
}

impl EngineSource<'_> {
    fn note(&mut self, result: anyhow::Result<()>) {
        if let Err(e) = result {
            *self.error = Some(format!("{e:#}"));
        }
    }
}

impl BoardSource for EngineSource<'_> {
    fn items(&self) -> &Arc<Vec<Item>> {
        &self.board.doc.items
    }
    fn view(&self) -> View {
        self.board.doc.view
    }
    fn set_view(&mut self, view: View) {
        self.board.doc.view = view;
    }
    fn background(&self) -> Option<String> {
        self.board.doc.background.clone()
    }
    fn selection(&self) -> &[u64] {
        &self.board.selection
    }
    fn select(&mut self, id: Option<u64>, toggle: bool) {
        match id {
            None => self.board.selection.clear(),
            Some(id) if toggle => self.board.toggle(id),
            Some(id) => self.board.select(&[id], false),
        }
    }
    fn begin_drag(&mut self) {
        self.board.begin();
    }
    fn drag_items(&mut self, dx: f64, dy: f64) {
        self.board.move_selected(dx, dy);
    }
    fn end_drag(&mut self, commit: bool) {
        if commit {
            let result = self.board.commit().map(|_| ());
            self.note(result);
        } else {
            self.board.cancel();
        }
    }
    fn fit(&mut self) {
        let result = self.board.focus(None);
        self.note(result);
    }
    fn focus_item(&mut self, id: u64) {
        let result = self.board.focus(Some(id));
        self.note(result);
    }
    fn set_screen_size(&mut self, size: Pt) {
        self.board.screen = size;
    }
    fn on_view_settled(&mut self) {
        let result = self.board.save();
        self.note(result);
    }
}

pub struct BoardApp {
    board: Arc<Mutex<Board>>,
    say: Arc<Mutex<String>>,
    desk: Arc<Desk>,
    /// What is typed for the AI and not yet sent.
    ask: String,
    widget: BoardWidget,
    assets: Arc<dyn Assets>,
    error: Option<String>,
    /// Known from the first frame on; the MCP server wakes the window with it.
    window: Arc<OnceLock<egui::Context>>,
    _server: Option<refdesk_mcp::Server>,
}

impl BoardApp {
    pub fn new(board: Board) -> Self {
        Self::with_socket(board, &data_dir().join("ipc").join("live.sock"))
    }

    fn with_socket(board: Board, socket: &Path) -> Self {
        let assets: Arc<dyn Assets> = Arc::new(board.storage.clone());
        let say = Arc::new(Mutex::new(String::new()));
        let desk = Arc::new(Desk::new(&board));
        let shared = Arc::new(Mutex::new(board));
        let window = Arc::new(OnceLock::<egui::Context>::new());
        let ctx = window.clone();
        let host = Arc::new(Waking {
            host: BoardHost {
                board: shared.clone(),
                say: say.clone(),
            },
            desk: desk.clone(),
            wake: Box::new(move || {
                if let Some(ctx) = ctx.get() {
                    ctx.request_repaint();
                }
            }),
        });
        let mut server = refdesk_mcp::Server::new(host);
        if let Err(e) = server.listen_socket(socket) {
            eprintln!("MCP socket: {e:#}");
        }
        Self {
            board: shared,
            say,
            desk,
            ask: String::new(),
            widget: BoardWidget::new(),
            assets,
            error: None,
            window,
            _server: Some(server),
        }
    }

    /// One line for the AI. Nothing else the person does calls one.
    fn ask_ai(&mut self, ui: &mut egui::Ui) {
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.ask)
                .id(ask_field())
                .hint_text("Message to the AI")
                .char_limit(1000)
                .desired_width(260.),
        );
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button("Ask AI").clicked() || entered {
            self.desk.ask(&lock(&self.board), &self.ask);
            self.ask.clear();
        }
        if self.desk.kept() {
            ui.weak("Kept: no AI is waiting")
                .on_hover_text("An AI gets it the next time it looks. Ask yours to look.");
        }
    }

    fn reopen(&mut self, path: PathBuf) {
        // This window already holds the lock of its own board.
        if refdesk_engine::platform::canonical(&path).is_ok_and(|p| p == lock(&self.board).root) {
            self.error = None;
            return;
        }
        match open_board(&path) {
            Ok(fresh) => {
                self.assets = Arc::new(fresh.storage.clone());
                *lock(&self.board) = fresh;
                self.error = None;
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
    }
}

impl eframe::App for BoardApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Before the board is read, so no edit falls between the two unseen.
        self.window.get_or_init(|| ui.ctx().clone());
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Open…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Boards", &["refdesk", "pur"])
                        .pick_file()
                {
                    self.reopen(path);
                }
                let mut board = lock(&self.board);
                if ui
                    .add_enabled(board.can_undo(), egui::Button::new("Undo"))
                    .clicked()
                    && let Err(e) = board.history(false)
                {
                    self.error = Some(format!("{e:#}"));
                }
                if ui
                    .add_enabled(board.can_redo(), egui::Button::new("Redo"))
                    .clicked()
                    && let Err(e) = board.history(true)
                {
                    self.error = Some(format!("{e:#}"));
                }
                if ui.button("Fit").clicked() {
                    let _ = board.focus(None);
                    let _ = board.save();
                }
                ui.label(
                    board
                        .root
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
            });
        });

        // Also the frame in which Enter or Escape takes the focus from the field.
        let typing = ui.memory(|m| m.has_focus(ask_field()));
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                let board = lock(&self.board);
                ui.label(format!(
                    "{} items · rev {} · zoom {:.0}%",
                    board.doc.items.len(),
                    board.doc.revision,
                    board.doc.view.zoom * 100.
                ));
                drop(board);
                ui.separator();
                self.ask_ai(ui);
                let said = lock(&self.say).clone();
                if !said.is_empty() {
                    ui.separator();
                    ui.label(said);
                }
                if let Some(error) = &self.error {
                    ui.separator();
                    ui.label(egui::RichText::new(error).color(egui::Color32::LIGHT_RED));
                }
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            let surface = frame.wgpu_render_state().map(|state| Surface {
                device: state.device.clone(),
                queue: state.queue.clone(),
                format: state.target_format,
            });
            let mut board = lock(&self.board);
            {
                let mut source = EngineSource {
                    board: &mut board,
                    error: &mut self.error,
                };
                self.widget
                    .show(ui, &mut source, surface, self.assets.clone());
            }

            // Keyboard shortcuts (Escape lives in the widget: it cancels drags).
            // Keys typed into the message field are not meant for the board.
            let typing = typing || ui.memory(|m| m.has_focus(ask_field()));
            let (undo, redo, delete, save, fit) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::Z) && i.modifiers.command && !i.modifiers.shift,
                    (i.key_pressed(egui::Key::Y) && i.modifiers.command)
                        || (i.key_pressed(egui::Key::Z)
                            && i.modifiers.command
                            && i.modifiers.shift),
                    i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace),
                    i.key_pressed(egui::Key::S) && i.modifiers.command,
                    i.key_pressed(egui::Key::F),
                )
            });
            let result: anyhow::Result<()> = (|| {
                if typing {
                } else if undo {
                    board.history(false)?;
                } else if redo {
                    board.history(true)?;
                } else if delete && !board.selection.is_empty() {
                    board.delete_selected()?;
                } else if save {
                    board.save()?;
                } else if fit {
                    board.focus(None)?;
                }
                Ok(())
            })();
            if let Err(e) = result {
                self.error = Some(format!("{e:#}"));
            }

            // Import dropped files at the view centre.
            let dropped: Vec<PathBuf> = ui.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .filter_map(|f| {
                        (!f.path().as_os_str().is_empty()).then(|| f.path().to_path_buf())
                    })
                    .collect()
            });
            for path in dropped {
                let at = board.doc.view.center;
                if let Err(e) = assets::import(&board.storage, &path, None)
                    .and_then(|items| board.add_new(items, Some(at)))
                {
                    self.error = Some(format!("{e:#}"));
                    break;
                }
            }
        });
        // What the person did this frame; a comment of theirs calls an AI.
        self.desk.notice(&lock(&self.board));
    }
}

fn ask_field() -> egui::Id {
    egui::Id::unique("ask_ai")
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::Role;
    use egui::{Modifiers, PointerButton, Pos2, pos2, vec2};
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_core::Shape;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct State {
        board: Board,
        widget: BoardWidget,
        rect: egui::Rect,
        _dir: tempfile::TempDir,
    }

    fn note(id: u64, bounds: [f64; 4]) -> Item {
        let shape = Shape::Note {
            text: "a".into(),
            min_height: None,
        };
        Item::new(id, shape, bounds, "#ffe4a1", 16.)
    }
    /// Two notes overlapping at the right of the first, and a level line.
    fn board() -> (Board, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut board = Board::open(dir.path().to_owned()).unwrap();
        let line = Shape::Stroke {
            points: vec![[-200., 200.], [200., 200.]],
            pressure: vec![],
        };
        board
            .change(|items| {
                items.push(note(1, [-300., -100., 200., 100.]));
                items.push(note(2, [-140., -100., 200., 100.]));
                items.push(Item::path(3, line, "#ffffff", 4.));
                Ok(())
            })
            .unwrap();
        board.doc.view = View {
            center: [0., 0.],
            zoom: 0.5,
        };
        (board, dir)
    }

    /// The window's board area on the engine board, without the panels.
    fn harness() -> Harness<'static, State> {
        let (board, dir) = board();
        let assets: Arc<dyn Assets> = Arc::new(board.storage.clone());
        let state = State {
            board,
            widget: BoardWidget::new(),
            rect: egui::Rect::NOTHING,
            _dir: dir,
        };
        let mut h = Harness::builder()
            .with_size(vec2(800., 600.))
            .build_ui_state(
                move |ui, state: &mut State| {
                    state.rect = ui.available_rect_before_wrap();
                    let mut error = None;
                    let mut source = EngineSource {
                        board: &mut state.board,
                        error: &mut error,
                    };
                    state.widget.show(ui, &mut source, None, assets.clone());
                    assert_eq!(error, None);
                },
                state,
            );
        h.run();
        h
    }

    fn screen(h: &Harness<State>, x: f64, y: f64) -> Pos2 {
        let view = h.state().board.doc.view;
        let c = h.state().rect.center();
        pos2(
            c.x + ((x - view.center[0]) * view.zoom) as f32,
            c.y + ((y - view.center[1]) * view.zoom) as f32,
        )
    }
    fn button(h: &mut Harness<State>, at: Pos2, pressed: bool, modifiers: Modifiers) {
        h.event_modifiers(
            egui::Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            },
            modifiers,
        );
    }
    fn click_with(h: &mut Harness<State>, x: f64, y: f64, modifiers: Modifiers) {
        let at = screen(h, x, y);
        h.hover_at(at);
        h.run();
        button(h, at, true, modifiers);
        button(h, at, false, modifiers);
        h.run();
    }
    fn click(h: &mut Harness<State>, x: f64, y: f64) {
        click_with(h, x, y, Modifiers::NONE);
    }
    fn shift_click(h: &mut Harness<State>, x: f64, y: f64) {
        click_with(h, x, y, Modifiers::SHIFT);
    }
    /// Held too long for egui to call it a click.
    fn slow_click(h: &mut Harness<State>, x: f64, y: f64) {
        let at = screen(h, x, y);
        h.hover_at(at);
        h.run();
        button(h, at, true, Modifiers::NONE);
        h.run_steps(8);
        button(h, at, false, Modifiers::NONE);
        h.run();
    }
    /// Drag by screen pixels.
    fn drag(h: &mut Harness<State>, x: f64, y: f64, by: egui::Vec2) {
        let from = screen(h, x, y);
        h.hover_at(from);
        h.run();
        button(h, from, true, Modifiers::NONE);
        h.hover_at(from + by * 0.5);
        h.hover_at(from + by);
        button(h, from + by, false, Modifiers::NONE);
        h.run();
    }
    fn selection(h: &Harness<State>) -> Vec<u64> {
        let mut ids = h.state().board.selection.clone();
        ids.sort_unstable();
        ids
    }
    fn corner(h: &Harness<State>, id: u64) -> [f64; 2] {
        let [x, y, ..] = h.state().board.get(id).unwrap().bounds;
        [x, y]
    }
    fn near(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01
    }

    #[test]
    fn click_shift_click_and_empty_click_choose_items() {
        let mut h = harness();
        let revision = h.state().board.doc.revision;
        click(&mut h, -250., -50.);
        assert_eq!(selection(&h), [1]);
        // Where the notes overlap, the one on top.
        click(&mut h, -120., -50.);
        assert_eq!(selection(&h), [2]);
        shift_click(&mut h, -250., -50.);
        assert_eq!(selection(&h), [1, 2]);
        // A level line has no height, but can be clicked on.
        shift_click(&mut h, 0., 204.);
        assert_eq!(selection(&h), [1, 2, 3]);
        shift_click(&mut h, -250., -50.);
        assert_eq!(selection(&h), [2, 3]);
        shift_click(&mut h, 300., -200.);
        assert_eq!(selection(&h), [2, 3], "a shifted miss keeps the selection");
        click(&mut h, 300., -200.);
        assert_eq!(selection(&h), [0u64; 0]);
        slow_click(&mut h, -250., -50.);
        assert_eq!(selection(&h), [1]);
        slow_click(&mut h, 300., -200.);
        assert_eq!(selection(&h), [0u64; 0]);
        assert_eq!(h.state().board.doc.revision, revision, "not an edit");
    }

    #[test]
    fn dragging_a_selected_item_moves_the_whole_selection() {
        let mut h = harness();
        click(&mut h, -250., -50.);
        shift_click(&mut h, 0., 200.);
        let revision = h.state().board.doc.revision;
        drag(&mut h, -250., -50., vec2(60., 40.));
        // At half zoom, twice as far on the board.
        assert!(near(corner(&h, 1), [-180., -20.]), "{:?}", corner(&h, 1));
        assert!(near(corner(&h, 2), [-140., -100.]));
        let Shape::Stroke { points, .. } = &h.state().board.get(3).unwrap().shape else {
            unreachable!()
        };
        assert!(near(points[0], [-80., 280.]), "{points:?}");
        assert_eq!(selection(&h), [1, 3]);
        assert_eq!(h.state().board.doc.revision, revision + 1);
        h.state_mut().board.history(false).unwrap();
        assert!(near(corner(&h, 1), [-300., -100.]));
        assert!(near(corner(&h, 3), [-200., 200.]));

        // An item outside the selection is taken alone.
        drag(&mut h, 40., -50., vec2(30., 0.));
        assert_eq!(selection(&h), [2]);
        assert!(near(corner(&h, 2), [-80., -100.]), "{:?}", corner(&h, 2));
        assert!(near(corner(&h, 1), [-300., -100.]));

        // A click without a drag narrows a larger selection to the one item.
        shift_click(&mut h, -250., -50.);
        click(&mut h, -250., -50.);
        assert_eq!(selection(&h), [1]);
    }

    /// The whole window, with its server on a socket of its own.
    fn app(board: Board, socket: &Path) -> Harness<'static, BoardApp> {
        let mut h = Harness::builder().build_eframe(|_| BoardApp::with_socket(board, socket));
        h.run();
        h
    }

    #[test]
    fn an_edit_over_the_live_socket_asks_for_a_repaint() {
        let (board, dir) = board();
        let socket = dir.path().join("live.sock");
        let mut h = app(board, &socket);
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        h.ctx.set_request_repaint_callback(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let mut repaints = |tool: &str, args| {
            // Draw what is pending: egui reports only the first of several requests.
            h.run();
            asked.store(0, Ordering::SeqCst);
            refdesk_mcp::call(&socket, tool, args).unwrap();
            // The wake-up follows the edit on the server's thread, maybe after
            // the answer has already been read.
            std::thread::sleep(std::time::Duration::from_millis(100));
            asked.load(Ordering::SeqCst) > 0
        };
        assert!(!repaints("board_read", json!({})));
        let op = json!({"op": "note", "x": 0, "y": 0, "text": "hi"});
        assert!(repaints("board_edit", json!({"ops": [op]})), "board");
        assert!(repaints("board_focus", json!({"id": 1})), "selection");
        assert!(!repaints("board_focus", json!({"id": 1})), "no change");
        let region = json!({"region": [0, 0, 50, 50]});
        assert!(repaints("board_focus", region), "camera");
        assert!(repaints("board_say", json!({"text": "done"})), "message");
        assert!(repaints("board_history", json!({"direction": "undo"})));
    }

    #[test]
    fn choosing_the_open_board_again_keeps_it_and_its_undo() {
        let (board, dir) = board();
        let mut h = app(board, &dir.path().join("live.sock"));
        h.state_mut().reopen(dir.path().to_owned());
        assert_eq!(h.state().error, None);
        assert!(lock(&h.state().board).can_undo());
    }

    fn ask_field_of(h: &mut Harness<BoardApp>) {
        h.get_by_role(Role::TextInput).focus();
        h.run();
        assert!(h.ctx.memory(|m| m.has_focus(ask_field())));
    }

    #[test]
    fn typing_a_message_does_nothing_to_the_board() {
        let (mut board, dir) = board();
        board.selection = vec![1];
        let view = board.doc.view;
        let revision = board.doc.revision;
        let mut h = app(board, &dir.path().join("live.sock"));
        ask_field_of(&mut h);
        h.get_by_role(Role::TextInput).type_text("fit");
        h.run();
        assert_eq!(h.state().ask, "fit");
        for key in [egui::Key::Delete, egui::Key::Backspace, egui::Key::F] {
            h.key_press(key);
            h.run();
        }
        for key in [egui::Key::Z, egui::Key::Y, egui::Key::S] {
            h.key_press_modifiers(Modifiers::COMMAND, key);
            h.run();
        }
        {
            let board = lock(&h.state().board);
            assert_eq!(board.doc.items.len(), 3);
            assert_eq!(board.doc.revision, revision);
            assert_eq!(board.doc.view.zoom, view.zoom);
        }
        // With the field left, the keys act on the board again.
        h.key_press(egui::Key::Escape);
        h.run();
        h.key_press(egui::Key::Delete);
        h.run();
        assert_eq!(lock(&h.state().board).doc.items.len(), 2);

        // So does a click on the board, without Enter or Escape.
        ask_field_of(&mut h);
        // The second note, left of and above the board's middle at half zoom.
        let at = pos2(380., 275.);
        h.hover_at(at);
        h.run();
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        h.run();
        assert!(!h.ctx.memory(|m| m.has_focus(ask_field())));
        assert_eq!(lock(&h.state().board).selection.len(), 1, "an item is hit");
        h.key_press(egui::Key::Delete);
        h.run();
        assert_eq!(lock(&h.state().board).doc.items.len(), 1);
    }

    #[test]
    fn enter_and_the_button_send_the_message() {
        let (board, dir) = board();
        let socket = dir.path().join("live.sock");
        let mut h = app(board, &socket);
        // Waits on a thread of its own, or returns at once with what was kept.
        let watch = || {
            let reply = refdesk_mcp::call(&socket, "board_watch", json!({"seconds": 1})).unwrap();
            serde_json::from_str::<serde_json::Value>(&reply.text[0]).unwrap()
        };
        ask_field_of(&mut h);
        h.get_by_role(Role::TextInput).type_text("warmer, please");
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
        assert_eq!(h.state().ask, "");
        assert!(h.query_by_label("Kept: no AI is waiting").is_some());
        assert_eq!(watch()["message"], "warmer, please");
        h.run();
        assert!(h.query_by_label("Kept: no AI is waiting").is_none());
        assert_eq!(watch(), json!({"asked": false}));

        h.get_by_label("Ask AI").click();
        h.run();
        let got = watch();
        assert_eq!((&got["asked"], &got["message"]), (&json!(true), &json!("")));
    }

    #[test]
    fn delete_leaves_hidden_items_alone() {
        let (mut board, dir) = board();
        board
            .change(|items| {
                items[1].hidden = true;
                Ok(())
            })
            .unwrap();
        board.selection = vec![1, 2];
        let socket = dir.path().join("live.sock");
        let mut h = app(board, &socket);
        h.key_press(egui::Key::Delete);
        h.run();
        let board = lock(&h.state().board);
        let left: Vec<u64> = board.doc.items.iter().map(|i| i.id).collect();
        assert_eq!(left, [2, 3]);
    }
}
