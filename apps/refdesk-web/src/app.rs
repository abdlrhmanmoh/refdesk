//! The page: the shared board widget over the board in memory, with the bar and
//! the files that come and go.

use crate::{
    bars,
    kept::{self, Keeper},
    look,
    memory::{MemoryBoard, Picture, ROOM},
    page, props,
};
use egui::{Align2, Context, FontId, RichText, Ui, vec2};
use refdesk_core::{Assets, MAX_IMAGE, Pt};
use refdesk_ui::{BoardSource, BoardWidget, Command, Surface, commands};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use web_sys::File;

const PICTURES: &str = "image/png,image/jpeg,image/gif,image/webp,image/bmp";

/// What reading files leads to, taken in by the next frame.
#[derive(Default)]
struct Inbox {
    pictures: Vec<Picture>,
    /// With what has to be known of it.
    board: Option<(MemoryBoard, Vec<String>)>,
    /// What the person has to know, until they close it.
    notices: Vec<String>,
    /// How many files are still being read.
    reading: usize,
}

struct WebApp {
    board: MemoryBoard,
    widget: BoardWidget,
    keeper: Keeper,
    inbox: Rc<RefCell<Inbox>>,
    notices: Vec<String>,
    /// The board that comes instead of this one, once that is settled.
    next: Option<(MemoryBoard, Vec<String>)>,
}

/// Read each file on its own, so that the page goes on between them.
fn read_files(ctx: &Context, inbox: &Rc<RefCell<Inbox>>, files: Vec<File>) {
    if files.is_empty() {
        return;
    }
    let (ctx, inbox) = (ctx.clone(), inbox.clone());
    inbox.borrow_mut().reading += files.len();
    ctx.request_repaint();
    wasm_bindgen_futures::spawn_local(async move {
        let is_board = |f: &File| f.name().to_lowercase().ends_with(".refdesk");
        let count = files.len();
        // A board comes alone, as it takes the place of this one.
        let files = match files.iter().find(|f| is_board(f)) {
            Some(board) => vec![board.clone()],
            None => files,
        };
        let mut left = count;
        let (mut pictures, mut notices, mut board) = (vec![], vec![], None);
        for file in files {
            let name = file.name();
            if is_board(&file) {
                let opened = match page::read(&file, ROOM).await {
                    Ok(bytes) => MemoryBoard::open(&name, bytes).map_err(|e| format!("{e:#}")),
                    Err(e) => Err(e),
                };
                match opened {
                    Ok(opened) => board = Some(opened),
                    Err(e) => notices.push(e),
                }
            } else {
                let read = match page::read(&file, MAX_IMAGE as usize).await {
                    Ok(bytes) => Picture::read(&name, bytes).map_err(|e| format!("{name}: {e}")),
                    Err(e) => Err(e),
                };
                match read {
                    Ok(picture) => pictures.push(picture),
                    Err(e) => notices.push(e),
                }
            }
            left -= 1;
            inbox.borrow_mut().reading -= 1;
            ctx.request_repaint();
            page::pause().await;
        }
        let mut inbox = inbox.borrow_mut();
        inbox.reading -= left;
        inbox.pictures.extend(pictures);
        inbox.notices.extend(notices);
        inbox.board = board.or(inbox.board.take());
        ctx.request_repaint();
    });
}

impl WebApp {
    fn new(ctx: &Context, board: MemoryBoard, keeper: Keeper) -> Self {
        look::apply(ctx);
        Self {
            board,
            widget: BoardWidget::new(),
            keeper,
            inbox: Rc::default(),
            notices: vec![],
            next: None,
        }
    }

    fn take_in(&mut self) {
        let mut inbox = self.inbox.borrow_mut();
        self.notices.append(&mut inbox.notices);
        let pictures = std::mem::take(&mut inbox.pictures);
        let board = inbox.board.take();
        drop(inbox);
        if !pictures.is_empty() {
            self.widget.end_crop();
            self.board.add(pictures);
        }
        if let Some((board, told)) = board {
            self.replace(board, told);
        }
    }

    fn pick(&self, ctx: &Context, accept: &'static str, several: bool) {
        let (ctx, inbox) = (ctx.clone(), self.inbox.clone());
        wasm_bindgen_futures::spawn_local(async move {
            let files = page::picked(accept, several).await;
            read_files(&ctx, &inbox, files);
        });
    }

    /// Have `board` instead of this one, asking first if this one is in no file.
    fn replace(&mut self, board: MemoryBoard, told: Vec<String>) {
        self.widget.finish(&mut self.board);
        self.next = Some((board, told));
        if !self.board.unsaved() {
            self.settle();
        }
    }

    fn settle(&mut self) {
        if let Some((board, told)) = self.next.take() {
            self.notices.extend(told);
            self.widget.drop_note();
            self.widget.forget_return();
            self.board = board;
        }
    }

    /// False when it did not work.
    fn save(&mut self) -> bool {
        self.widget.finish(&mut self.board);
        match self.board.file() {
            Ok((bytes, lost)) => {
                if lost > 0 {
                    let what = match lost {
                        1 => "1 picture is not in the file: it is missing".to_owned(),
                        n => format!("{n} pictures are not in the file: they are missing"),
                    };
                    self.notices.push(format!("{what} or damaged."));
                }
                page::download(&format!("{}.refdesk", self.board.name), &bytes);
                self.board.saved = self.board.doc.revision;
                true
            }
            Err(e) => {
                self.notices.push(format!("The board was not saved. {e:#}"));
                false
            }
        }
    }

    fn command(&mut self, ctx: &Context, command: Command) {
        let Some(command) = self.widget.command(&mut self.board, command) else {
            return;
        };
        match command {
            Command::New => self.replace(MemoryBoard::new(), vec![]),
            Command::Open => self.pick(ctx, ".refdesk", false),
            Command::Save => drop(self.save()),
            Command::AddImages => self.pick(ctx, PICTURES, true),
            Command::Undo => self.board.undo(),
            Command::Redo => self.board.redo(),
            Command::Delete => self.board.delete_selected(),
            Command::Fit => self.board.fit(),
            Command::FocusSelection => self.board.focus_selection(),
            // The rest is only on the desktop yet.
            _ => {}
        }
    }

    /// The color of the originals where the picker was clicked, at the same scale
    /// as on the desktop, so that it does not depend on the zoom.
    fn sample(&mut self, at: Pt) {
        let background = self.widget.background(self.board.doc.background.as_deref());
        let scene = refdesk_render::Scene {
            items: &self.board.doc.items,
            view: refdesk_core::View {
                center: at,
                zoom: 32.,
            },
            size: [1, 1],
            background: Some(&background),
            max_side: 16384,
        };
        match refdesk_render::sample(&scene, &*self.board.files, [0, 0]) {
            Ok(color) => self.widget.picked(color),
            Err(e) => self.notices.push(format!("{e:#}")),
        }
    }

    /// What needs to be known for longer, in a strip below the bar.
    fn notices(&mut self, ui: &mut Ui) {
        let kept = if self.keeper.failed {
            Some("This browser could not keep the board. Save it as a file, or it may be lost.")
        } else if self.keeper.off {
            Some(
                "The board kept in this browser could not be read, so it is left as it is. \
                 Save what you make now as a file.",
            )
        } else {
            None
        };
        if kept.is_none() && self.notices.is_empty() {
            return;
        }
        let mut close = false;
        let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(8.);
        let strip = egui::Panel::top("notices").frame(frame);
        strip.show(ui, |ui| {
            let ink = ui.visuals().error_fg_color;
            if let Some(kept) = kept {
                ui.label(RichText::new(kept).color(ink));
            }
            if !self.notices.is_empty() {
                ui.horizontal_top(|ui| {
                    let room = ui.available_width() - 60.;
                    let list = egui::ScrollArea::vertical().max_height(120.);
                    list.max_width(room).show(ui, |ui| {
                        ui.set_width(room);
                        ui.vertical(|ui| {
                            for notice in &self.notices {
                                ui.label(notice);
                            }
                        });
                    });
                    close = ui.button("Close").clicked();
                });
            }
        });
        if close {
            self.notices.clear();
        }
    }

    fn question(&mut self, ctx: &Context) {
        if self.next.is_none() {
            return;
        }
        let mut answer = None;
        let id = egui::Id::unique("question");
        let area = egui::Modal::default_area(id).accessible_name("Save this board?");
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(16.);
        let question = egui::Modal::new(id).area(area).frame(frame);
        let shown = question.show(ctx, |ui| {
            ui.set_max_width(320.);
            ui.heading("Save this board?");
            ui.add_space(4.);
            ui.label("There is room for one board here. The other one takes its place.");
            ui.add_space(8.);
            ui.horizontal(|ui| {
                for (name, save) in [("Save", Some(true)), ("Don't save", Some(false))] {
                    if ui.button(name).clicked() {
                        answer = save;
                    }
                }
                if ui.button("Cancel").clicked() {
                    self.next = None;
                }
            });
        });
        match answer {
            Some(true) if !self.save() => self.next = None,
            Some(_) => self.settle(),
            None if shown.should_close() => self.next = None,
            None => {}
        }
    }

    /// How far reading files is, over the board.
    fn progress(&self, ctx: &Context) {
        let reading = self.inbox.borrow().reading;
        if reading == 0 {
            return;
        }
        let text = format!("Reading files… {reading} to go");
        egui::Area::new(egui::Id::unique("progress"))
            .order(egui::Order::Foreground)
            .interactable(false)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(self.widget.rect().center_top() + vec2(0., 16.))
            .show(ctx, |ui| {
                let frame = egui::Frame::new().fill(look::TOAST).corner_radius(5.);
                frame.inner_margin(vec2(14., 8.)).show(ui, |ui| {
                    let text = RichText::new(text).color(look::PALE).size(13.);
                    ui.add(egui::Label::new(text).extend());
                });
            });
    }

    /// What to do with an empty board.
    fn welcome(&self, ui: &Ui) {
        if !self.board.doc.items.is_empty() || self.widget.busy() || self.widget.editing() {
            return;
        }
        for (y, text, size) in [
            (-14., "Drop images or a board here", 22.),
            (18., "Or press P to sketch", 14.),
        ] {
            let at = self.widget.rect().center() + vec2(0., y);
            let font = FontId::proportional(size);
            ui.painter()
                .text(at, Align2::CENTER_CENTER, text, font, look::PALE);
        }
    }
}

impl eframe::App for WebApp {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.take_in();
        if let Some(error) = self.board.error.take() {
            self.notices.push(error);
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        let dropped = dropped.iter().filter_map(|f| f.web_file().cloned());
        read_files(&ctx, &self.inbox, dropped.collect());

        // A press outside a note saves it before the control pressed acts.
        self.widget.click_out(&ctx, &mut self.board);
        let pressed = bars::bar(ui, &self.board, &self.widget.tools);
        props::bar(ui, &mut self.widget);
        self.notices(ui);
        // Else they are for a field, a slider or a menu.
        let typing = self.widget.editing()
            || self.next.is_some()
            || egui::Popup::is_any_open(&ctx)
            || !self.widget.has_keys(&ctx);
        for command in commands(&ctx, typing).into_iter().chain(pressed) {
            self.command(&ctx, command);
            // The bar was drawn as it was.
            ctx.request_repaint();
        }

        egui::CentralPanel::no_frame().show(ui, |ui| {
            let surface = frame.wgpu_render_state().map(|state| Surface {
                device: state.device.clone(),
                queue: state.queue.clone(),
                format: state.target_format,
            });
            let assets: Arc<dyn Assets> = self.board.files.clone();
            self.widget.show(ui, &mut self.board, surface, assets);
            self.welcome(ui);
        });
        if let Some(at) = self.widget.take_sample() {
            self.sample(at);
            ctx.request_repaint();
        }
        if let Some(address) = self.widget.take_link()
            && ["http://", "https://"].iter().any(|web| {
                let start = address.get(..web.len());
                start.is_some_and(|start| start.eq_ignore_ascii_case(web))
            })
        {
            ctx.open_url(egui::OpenUrl::new_tab(&*address));
        }
        if self.board.error.is_some() {
            ctx.request_repaint();
        }
        self.question(&ctx);
        self.progress(&ctx);
        self.keeper.keep(&ctx, &self.board);
        if self.widget.editing() {
            page::warn(true);
        }
    }
}

/// Trunk's loader runs this once the module is there.
#[wasm_bindgen::prelude::wasm_bindgen(start)]
async fn start() -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::JsCast;
    eframe::WebLogger::init(log::LevelFilter::Warn).ok();
    page::alone("Refdesk is open in another tab. Go on there, or close it to go on here.").await?;
    let (board, keeper) = kept::start().await;
    let canvas = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("board"))
        .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
        .ok_or("the page has no canvas")?;
    let runner = eframe::WebRunner::new();
    let started = runner.start(
        canvas,
        eframe::WebOptions::default(),
        Box::new(|cc| {
            // With WebGL the canvas says so itself.
            if let Some(state) = &cc.wgpu_render_state {
                let lost = |_, _| page::lost();
                state.device.set_device_lost_callback(lost);
            }
            Ok(Box::new(WebApp::new(&cc.egui_ctx, board, keeper)))
        }),
    );
    match started.await {
        Ok(()) => page::ready(),
        Err(e) => {
            log::warn!("no graphics: {e:?}");
            page::say(
                "Refdesk cannot draw here: it needs WebGL 2 or WebGPU, \
                 which this browser does not have or has switched off.",
            );
        }
    }
    // It goes on for as long as the page is there.
    std::mem::forget(runner);
    Ok(())
}
