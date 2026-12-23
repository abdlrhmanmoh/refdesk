//! The desktop shell: toolbar and status around the shared board widget
//! (`refdesk-ui`), with the engine board adapted to it and the live MCP
//! server attached. Pen/note/comment editing is not in the window yet;
//! those items arrive through MCP ops.

use crate::host::BoardHost;
use crate::open_board;
use refdesk_core::{Assets, Item, Pt, View};
use refdesk_engine::{assets, board::Board, data_dir};
use refdesk_ui::{BoardSource, BoardWidget, Surface};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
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
    fn select(&mut self, id: Option<u64>, extend: bool) {
        match id {
            None => self.board.selection.clear(),
            Some(id) if extend => {
                if !self.board.selection.contains(&id) {
                    self.board.selection.push(id);
                }
            }
            Some(id) => self.board.selection = vec![id],
        }
    }
    fn begin_drag(&mut self) {
        self.board.begin();
    }
    fn drag_items(&mut self, dx: f64, dy: f64) {
        let selected: HashSet<u64> = self.board.selection.iter().copied().collect();
        for item in self.board.doc.items_mut() {
            if selected.contains(&item.id) {
                item.bounds[0] += dx;
                item.bounds[1] += dy;
            }
        }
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
    widget: BoardWidget,
    assets: Arc<dyn Assets>,
    error: Option<String>,
    _server: Option<refdesk_mcp::Server>,
}

impl BoardApp {
    pub fn new(board: Board) -> Self {
        let assets: Arc<dyn Assets> = Arc::new(board.storage.clone());
        let say = Arc::new(Mutex::new(String::new()));
        let shared = Arc::new(Mutex::new(board));
        let host = Arc::new(BoardHost {
            board: shared.clone(),
            say: say.clone(),
        });
        let mut server = refdesk_mcp::Server::new(host);
        let socket = data_dir().join("ipc").join("live.sock");
        if let Err(e) = server.listen_socket(&socket) {
            eprintln!("MCP socket: {e:#}");
        }
        Self {
            board: shared,
            say,
            widget: BoardWidget::new(),
            assets,
            error: None,
            _server: Some(server),
        }
    }

    fn reopen(&mut self, path: PathBuf) {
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
                if undo {
                    board.history(false)?;
                } else if redo {
                    board.history(true)?;
                } else if delete && !board.selection.is_empty() {
                    let selected: HashSet<u64> = board.selection.iter().copied().collect();
                    board.change(|items| {
                        items.retain(|it| !selected.contains(&it.id));
                        Ok(())
                    })?;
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
    }
}
