//! Copying the selection and pasting it or a picture, through the system
//! clipboard. Reading files and encoding pictures happens on workers.

use super::jobs::Task;
use super::{BoardApp, discard_elsewhere, lock};
use crate::host::same_storage;
use egui::ColorImage;
use refdesk_core::{Item, Pt};
use refdesk_engine::{archive::Storage, assets, board::Clip};
use refdesk_ui::Tool;

#[derive(Default)]
pub(super) struct Clipboard {
    /// The items copied last, and the marker that stands for them on the
    /// system clipboard.
    pub(super) clip: Option<(String, Clip)>,
    /// A copy being read on a worker, with its number.
    copying: Option<(u64, Task<Result<Clip, String>>)>,
    /// Counts copies, so a marker never stands for newer items.
    serial: u64,
    /// Pictures from the system clipboard being turned into items. More than
    /// one when they are pasted faster than they are read.
    pasting: Vec<Pasting>,
}

struct Pasting {
    storage: Storage,
    /// The middle of the view when it was pasted.
    at: Pt,
    task: Task<Result<Vec<Item>, String>>,
}

impl Clipboard {
    /// Whether a copy or pasted picture is still being read.
    pub(super) fn busy(&self) -> bool {
        self.copying.is_some() || !self.pasting.is_empty()
    }
}

impl BoardApp {
    /// Take in this frame's clipboard events. They are not key events, and
    /// they are left to a text field while one is typing.
    pub(super) fn clipboard(&mut self, ctx: &egui::Context, off: bool) {
        if off {
            return;
        }
        for event in ctx.input(|i| i.events.clone()) {
            match event {
                egui::Event::Copy => self.copy_selection(),
                egui::Event::Paste(text) => self.paste_items(&text),
                egui::Event::PasteImage(picture) => self.paste_picture(&picture),
                _ => {}
            }
        }
    }

    /// Read the selection into a clip on a worker, then mark it on the system
    /// clipboard.
    fn copy_selection(&mut self) {
        let board = lock(&self.board);
        let items: Vec<Item> = board
            .chosen()
            .into_iter()
            .map(|n| board.doc.items[n].clone())
            .collect();
        if items.is_empty() {
            return;
        }
        let storage = board.storage.clone();
        drop(board);
        self.clipboard.serial += 1;
        let serial = self.clipboard.serial;
        let task = Task::start(&self.wake, move || {
            Clip::gather(items, &storage).map_err(|e| format!("{e:#}"))
        });
        self.clipboard.copying = Some((serial, task));
    }

    /// Paste our items back, or beside them, when the clipboard still holds
    /// the marker for them.
    fn paste_items(&mut self, text: &str) {
        let Some((marker, clip)) = self.clipboard.clip.clone() else {
            return;
        };
        if marker != text {
            return;
        }
        let mut board = lock(&self.board);
        match board.paste(&clip, None) {
            Ok(_) => self.wake.after_save(&board),
            Err(e) => self.error = Some(format!("{e:#}")),
        }
    }

    /// Turn a picture from the system clipboard into a board item on a worker.
    fn paste_picture(&mut self, picture: &ColorImage) {
        let board = lock(&self.board);
        let (storage, at, zoom) = (
            board.storage.clone(),
            board.doc.view.center,
            board.doc.view.zoom,
        );
        drop(board);
        let [w, h] = picture.resolution();
        let size = [w as u32, h as u32];
        let mut rgba = Vec::with_capacity(picture.pixels().len() * 4);
        for pixel in picture.pixels() {
            rgba.extend_from_slice(&pixel.to_srgba_unmultiplied());
        }
        let files = storage.clone();
        let task = Task::start(&self.wake, move || {
            let raw = image::RgbaImage::from_raw(size[0], size[1], rgba)
                .ok_or("The pasted picture has no pixels")?;
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(raw)
                .write_to(&mut png, image::ImageFormat::Png)
                .map_err(|e| {
                    format!("The pasted picture could not be turned into an image: {e}")
                })?;
            assets::import_bytes(&files, "Clipboard.png", png.get_ref(), Some(360. / zoom))
                .map_err(|e| format!("{e:#}"))
        });
        self.clipboard.pasting.push(Pasting { storage, at, task });
    }

    /// Take in what the clipboard workers did.
    pub(super) fn poll_clipboard(&mut self, ctx: &egui::Context) {
        if let Some((serial, task)) = &self.clipboard.copying {
            if let Some(done) = task.poll() {
                let serial = *serial;
                self.clipboard.copying = None;
                // A newer copy has taken over; this one is stale.
                if serial == self.clipboard.serial {
                    match done {
                        Some(Ok(clip)) => {
                            let marker = format!("refdesk-clip:{serial}");
                            ctx.copy_text(marker.clone());
                            self.clipboard.clip = Some((marker, clip));
                        }
                        Some(Err(e)) => self.error = Some(e),
                        None => {
                            self.error = Some("Copying the selection failed unexpectedly.".into())
                        }
                    }
                }
            }
        }
        let mut n = 0;
        while n < self.clipboard.pasting.len() {
            match self.clipboard.pasting[n].task.poll() {
                None => n += 1,
                Some(done) => {
                    let pasting = self.clipboard.pasting.remove(n);
                    self.finish_paste(pasting, done);
                }
            }
        }
    }

    /// Put a picture that was read onto the board, or throw it away when the
    /// board it was meant for is gone.
    fn finish_paste(&mut self, pasting: Pasting, done: Option<Result<Vec<Item>, String>>) {
        let items = match done {
            Some(Ok(items)) => items,
            Some(Err(e)) => {
                self.error = Some(e);
                return;
            }
            None => {
                self.error = Some("Pasting the picture failed unexpectedly.".into());
                return;
            }
        };
        if !same_storage(&lock(&self.board).storage, &pasting.storage)
            || self.leaving.is_some()
            || self.may_close
        {
            discard_elsewhere(pasting.storage, items);
            return;
        }
        let mut board = lock(&self.board);
        if let Err(e) = board.add_new(items, Some(pasting.at)) {
            self.error = Some(format!("{e:#}"));
        }
        self.wake.after_save(&board);
        drop(board);
        self.widget.tools.set_tool(Tool::Select);
    }
}
