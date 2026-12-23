//! The color picker's other half: the original under the click has to be
//! decoded, so a worker reads it.

use super::jobs::Task;
use super::{BoardApp, lock};
use crate::host::same_storage;
use refdesk_core::{BG, Item, Pt, View};
use refdesk_engine::archive::Storage;
use refdesk_render::{Scene, sample};
use std::sync::Arc;

/// Pictures are sampled this large, so that the color does not depend on how
/// far the board is zoomed.
const ZOOM: f64 = 32.;

/// The board as it was clicked.
struct Click {
    storage: Storage,
    items: Arc<Vec<Item>>,
    background: String,
    at: Pt,
    /// The drawing color then.
    before: String,
}

struct Reading {
    storage: Storage,
    before: String,
    task: Task<Result<String, String>>,
}

/// One pick is read at a time, and only the last one asked for counts.
#[derive(Default)]
pub(super) struct Eyedropper {
    reading: Option<Reading>,
    next: Option<Click>,
}

impl Eyedropper {
    /// Whether a color is still being read.
    #[cfg(test)]
    pub(super) fn busy(&self) -> bool {
        self.reading.is_some() || self.next.is_some()
    }
}

impl BoardApp {
    /// Take in what the widget asks for, and what a worker has read for it.
    pub(super) fn eyedropper(&mut self, ctx: &egui::Context) {
        if let Some(message) = self.widget.take_message() {
            self.toast.show(message);
        }
        if let Some(at) = self.widget.take_sample() {
            let board = lock(&self.board);
            self.eyedropper.next = Some(Click {
                storage: board.storage.clone(),
                items: board.doc.items.clone(),
                background: board.doc.background.clone().unwrap_or_else(|| BG.into()),
                at,
                before: self.widget.tools.color.clone(),
            });
        }
        self.picked(ctx);
        if self.eyedropper.reading.is_none()
            && let Some(click) = self.eyedropper.next.take()
        {
            let Click {
                storage,
                items,
                background,
                at,
                before,
            } = click;
            let files = storage.clone();
            let task = Task::start(&self.wake, move || {
                let scene = Scene {
                    items: &items,
                    view: View {
                        center: at,
                        zoom: ZOOM,
                    },
                    size: [1, 1],
                    background: Some(&background),
                    max_side: 16384,
                };
                sample(&scene, &files, [0, 0]).map_err(|e| format!("{e:#}"))
            });
            self.eyedropper.reading = Some(Reading {
                storage,
                before,
                task,
            });
        }
    }

    /// Use the color that was read, unless it has been overtaken meanwhile.
    fn picked(&mut self, ctx: &egui::Context) {
        // Changing the tool would end a drag under way.
        if self.widget.busy() {
            return;
        }
        let Some(done) = self.eyedropper.reading.as_ref().and_then(|r| r.task.poll()) else {
            return;
        };
        let Some(reading) = self.eyedropper.reading.take() else {
            return;
        };
        // Another click, another board or another color chosen since.
        if self.eyedropper.next.is_some()
            || !same_storage(&lock(&self.board).storage, &reading.storage)
            || self.widget.tools.color != reading.before
        {
            return;
        }
        match done {
            Some(Ok(color)) => {
                self.toast.show(format!("Picked {color}"));
                self.widget.picked(color);
            }
            Some(Err(why)) => self.toast.show(why),
            None => self.toast.show("Picking the color failed unexpectedly."),
        }
        // The toolbar above has been drawn already.
        ctx.request_repaint();
    }
}
