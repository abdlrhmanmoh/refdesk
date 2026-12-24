//! Copying the selection and pasting it, a picture or files, through the system
//! clipboard. Reading files and encoding pictures happens on workers.
//!
//! Other programs get a picture, or the words of notes. The clipboard holds
//! nothing beside those that could name our items, so what comes back in a
//! paste is compared with what was put there.

use super::jobs::Task;
use super::{Batch, BoardApp, Landing, Leaving, Notice, discard_elsewhere, lock};
use crate::convert::image_dimensions;
use anyhow::{Context, Result};
use egui::{ColorImage, text_selection::LabelSelectionState};
use image::RgbaImage;
use refdesk_core::{AssetKind, Assets, Item, Pt, Shape, View, document::Document};
use refdesk_engine::{archive::Storage, assets, board::Clip};
use refdesk_render::{ExportOptions, Scene};
use refdesk_ui::Tool;
use std::{
    collections::hash_map::DefaultHasher,
    hash::Hasher,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

/// The most pixels of a copied picture; a larger one is made smaller. On a
/// paste egui decodes it on the window's thread, which this keeps short.
const MOST_PIXELS: f64 = 24e6;
/// The longest side that can be drawn.
const LONGEST: f64 = 16384.;
/// X11 takes at most 16 MB at once, and arboard does not send a picture in
/// parts: the other program would get nothing.
#[cfg(all(target_os = "linux", not(test)))]
const X11_BYTES: usize = 15 << 20;

/// What a paste can bring besides our own items.
pub(super) enum Found {
    Files(Vec<PathBuf>),
    Picture(ColorImage),
    Nothing,
}

/// Looks on the system clipboard, away from the window; tests put their own in
/// its place.
pub(super) type Look = Arc<dyn Fn() -> Found + Send + Sync>;

/// egui reports a picture only when there is no text beside it. But browsers
/// add its address, which on Wayland counts as text, and file managers add the
/// paths.
#[cfg(not(test))]
pub(super) fn look() -> Found {
    let Ok(mut clipboard) = arboard::Clipboard::new() else {
        return Found::Nothing;
    };
    match clipboard.get().file_list() {
        Ok(files) if !files.is_empty() => return Found::Files(files),
        _ => {}
    }
    match clipboard.get_image() {
        Ok(p) => Found::Picture(ColorImage::from_rgba_unmultiplied(
            [p.width, p.height],
            &p.bytes,
        )),
        Err(_) => Found::Nothing,
    }
}

/// What other programs can paste.
#[derive(Clone, Debug)]
pub(super) enum Out {
    Text(String),
    Picture(RgbaImage),
}

/// Puts something on the system clipboard, away from the window, and gives back
/// what went there: a picture may have had to be smaller. Tests put their own in
/// its place.
pub(super) type Put = Arc<dyn Fn(Out) -> Result<Out, String> + Send + Sync>;

/// Under Wayland a thread of arboard's goes on offering what was copied. X11
/// loses it with the last `arboard::Clipboard`, so one is kept as long as the
/// window.
#[cfg(not(test))]
pub(super) fn put() -> Put {
    let kept = Mutex::new(None);
    Arc::new(move |out| {
        let failed = |e: arboard::Error| e.to_string();
        let mut kept = lock(&kept);
        let clipboard = match &mut *kept {
            Some(clipboard) => clipboard,
            none => none.insert(arboard::Clipboard::new().map_err(failed)?),
        };
        match out {
            Out::Text(text) => {
                clipboard.set_text(&text).map_err(failed)?;
                Ok(Out::Text(text))
            }
            Out::Picture(picture) => {
                #[cfg(target_os = "linux")]
                let picture = match through_x11(clipboard) {
                    true => within(picture, X11_BYTES).map_err(|e| format!("{e:#}"))?,
                    false => picture,
                };
                clipboard
                    .set_image(arboard::ImageData {
                        width: picture.width() as usize,
                        height: picture.height() as usize,
                        bytes: picture.as_raw().into(),
                    })
                    .map_err(failed)?;
                Ok(Out::Picture(picture))
            }
        }
    })
}

/// Which way arboard has taken; under Wayland that depends on the desktop. Only
/// X11 has a secondary selection.
#[cfg(all(target_os = "linux", not(test)))]
fn through_x11(clipboard: &mut arboard::Clipboard) -> bool {
    use arboard::{Error, GetExtLinux, LinuxClipboardKind};
    let secondary = clipboard.get().clipboard(LinuxClipboardKind::Secondary);
    !matches!(secondary.text(), Err(Error::ClipboardNotSupported))
}

/// The picture, made smaller until its PNG has at most `most` bytes.
#[cfg(any(target_os = "linux", test))]
fn within(mut picture: RgbaImage, most: usize) -> Result<RgbaImage> {
    while picture.as_raw().len() > most {
        let bytes = refdesk_render::png(&picture)?.len();
        if bytes <= most {
            break;
        }
        // A smaller picture has more detail in each pixel.
        let scale = (most as f64 / bytes as f64).sqrt() * 0.95;
        let side = |v: u32| (f64::from(v) * scale).max(1.) as u32;
        let (w, h) = (side(picture.width()), side(picture.height()));
        // Premultiplied, or the edges take on the color of what is transparent.
        refdesk_core::look::premultiply(&mut picture);
        let filter = image::imageops::FilterType::CatmullRom;
        picture = image::imageops::resize(&picture, w, h, filter);
        for p in picture.pixels_mut() {
            let [r, g, b, a] = p.0;
            let color = egui::Color32::from_rgba_premultiplied(r.min(a), g.min(a), b.min(a), a);
            p.0 = color.to_srgba_unmultiplied();
        }
    }
    Ok(picture)
}

/// How `items` leave Refdesk: only notes as their text, one picture as itself,
/// and anything else as an export draws it.
fn outward(items: &[Item], assets: &dyn Assets) -> Result<Out> {
    let shown: Vec<&Item> = items.iter().filter(|i| !i.hidden).collect();
    if let [item] = shown[..]
        && matches!(item.shape, Shape::Image(_))
    {
        return itself(item, assets).map(Out::Picture);
    }
    if let Some(text) = words(&shown) {
        return Ok(Out::Text(text));
    }
    let document = Document {
        items: Arc::new(items.to_vec()),
        ..Document::empty()
    };
    let ids: Vec<u64> = shown.iter().map(|i| i.id).collect();
    let options = ExportOptions {
        only: Some(&ids),
        jpeg: false,
        transparent: true,
    };
    let png = refdesk_render::export(&document, assets, &options)?;
    Ok(Out::Picture(image::load_from_memory(&png)?.into_rgba8()))
}

/// The text of the notes from top to bottom, when there is nothing but notes
/// and something is written on them.
fn words(shown: &[&Item]) -> Option<String> {
    let mut notes = Vec::new();
    for item in shown {
        let Shape::Note { text, .. } = &item.shape else {
            return None;
        };
        notes.push((item.bounds, text.trim_end()));
    }
    notes.retain(|(_, text)| !text.is_empty());
    notes.sort_by(|([ax, ay, ..], _), ([bx, by, ..], _)| {
        ay.total_cmp(by).then_with(|| ax.total_cmp(bx))
    });
    let texts: Vec<&str> = notes.into_iter().map(|n| n.1).collect();
    (!texts.is_empty()).then(|| texts.join("\n\n"))
}

/// The picture with the pixels its file has: cropped, turned, mirrored and gray
/// as on the board, but neither scaled nor see-through.
fn itself(item: &Item, assets: &dyn Assets) -> Result<RgbaImage> {
    let mut item = item.clone();
    let picture = item.picture_mut().context("not a picture")?;
    let bytes = assets.bytes(AssetKind::Image, &picture.asset)?;
    let size = image_dimensions(&bytes).context("Cannot open this picture")?;
    // Cut between pixels, so that none is blurred.
    let [x, y, w, h] = picture.crop.unwrap_or([0., 0., 1., 1.]);
    let cut = |from: f64, part: f64, of: u32| {
        let of = f64::from(of);
        let start = (from * of).round().clamp(0., of - 1.);
        let end = ((from + part) * of).round().clamp(start + 1., of);
        (start / of, (end - start) / of, end - start)
    };
    let ((x, w, wide), (y, h, high)) = (cut(x, w, size[0]), cut(y, h, size[1]));
    picture.crop = Some([x, y, w, h]);
    let [wide, high] = match picture.turns % 2 {
        1 => [high, wide],
        _ => [wide, high],
    };
    item.opacity = 1.;
    item.bounds = [0., 0., wide, high];
    let [_, _, w, h] = item.outline();
    let scale = (MOST_PIXELS / (w * h)).sqrt().min(LONGEST / w.max(h));
    if scale < 1. {
        item.bounds = [0., 0., wide, high].map(|v| (v * scale).floor().max(1.));
        item.bounds[..2].fill(0.);
    }
    let [x, y, w, h] = item.outline();
    let scene = Scene {
        items: &[item],
        view: View {
            center: [x + w / 2., y + h / 2.],
            zoom: 1.,
        },
        size: [w, h].map(|v| (v - 1e-6).ceil().clamp(1., LONGEST) as u32),
        background: None,
        max_side: u32::MAX,
    };
    refdesk_render::render(&scene, assets)
}

/// What we put on the system clipboard, to know it again.
#[derive(Clone, PartialEq)]
enum Own {
    Text(String),
    /// Its size and a hash of its pixels.
    Picture([usize; 2], u64),
}

impl Own {
    fn of(out: &Out) -> Self {
        match out {
            Out::Text(text) => Self::Text(text.replace("\r\n", "\n")),
            Out::Picture(p) => {
                let size = [p.width() as usize, p.height() as usize];
                // As a paste brings it, so that both are rounded alike.
                let seen = ColorImage::from_rgba_unmultiplied(size, p);
                Self::Picture(size, hash(&seen))
            }
        }
    }

    fn is(&self, picture: &ColorImage) -> bool {
        matches!(self, Self::Picture(size, of) if *size == picture.resolution() && *of == hash(picture))
    }
}

fn hash(picture: &ColorImage) -> u64 {
    let mut hasher = DefaultHasher::new();
    for pixel in picture.pixels() {
        hasher.write(&pixel.to_array());
    }
    hasher.finish()
}

/// Puts things on the system clipboard in the order they were copied, though
/// workers make them. What a newer copy has overtaken stays away.
#[derive(Clone, Default)]
struct Order {
    latest: Arc<AtomicU64>,
    /// Held while something is being put there.
    gate: Arc<Mutex<()>>,
}

impl Order {
    fn next(&self) -> u64 {
        self.latest.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn is_latest(&self, number: u64) -> bool {
        self.latest.load(Ordering::SeqCst) == number
    }

    /// Runs `put`, unless something was copied after `number`.
    fn put<T>(&self, number: u64, put: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let _one_at_a_time = lock(&self.gate);
        if !self.is_latest(number) {
            return Err("Something else was copied meanwhile".into());
        }
        put()
    }
}

fn words_selected(ctx: &egui::Context) -> bool {
    let labels = ctx.plugin_opt::<LabelSelectionState>();
    labels.is_some_and(|labels| labels.lock().has_selection())
}

/// What a paste came to.
enum Pasted {
    /// Our own copy has come back.
    Clip(Arc<Clip>),
    Items(Vec<Item>),
    Files(Vec<PathBuf>),
}

#[derive(Default)]
pub(super) struct Clipboard {
    /// The items copied last.
    clip: Option<Arc<Clip>>,
    /// What stands for them on the system clipboard, once it is there.
    own: Option<Own>,
    order: Order,
    /// A copy being read on a worker, with its number.
    copying: Option<(u64, Task<Result<(Clip, Storage), String>>)>,
    /// Pastes asked for while the copy was being read, each with its board.
    waiting: Vec<Storage>,
    /// The copy on its way to the system clipboard, with its number.
    putting: Option<(u64, Task<Result<Own, String>>)>,
    /// A picked color on its way there.
    color: Option<(String, Task<Result<(), String>>)>,
    /// Pictures from the system clipboard being turned into items. More than
    /// one when they are pasted faster than they are read.
    pasting: Vec<Pasting>,
}

struct Pasting {
    storage: Storage,
    /// The middle of the view when it was pasted.
    at: Pt,
    /// The tool in use then.
    tool: Tool,
    task: Task<Result<Pasted, String>>,
}

impl Clipboard {
    /// Whether a copy or pasted picture is still being read.
    pub(super) fn busy(&self) -> bool {
        self.copying.is_some() || self.pasting()
    }

    /// Whether something is on its way to the board.
    pub(super) fn pasting(&self) -> bool {
        !self.waiting.is_empty() || !self.pasting.is_empty()
    }

    /// Whether something is on its way to other programs.
    #[cfg(test)]
    pub(super) fn putting(&self) -> bool {
        self.copying.is_some() || self.putting.is_some() || self.color.is_some()
    }
}

impl BoardApp {
    /// Take in this frame's clipboard events. They are not key events, and
    /// they are left to a text field while one is typing.
    pub(super) fn clipboard(&mut self, ctx: &egui::Context, off: bool) {
        if off {
            return;
        }
        // A single click on a message selects nothing that can be seen, but egui
        // would copy all of it.
        let clicked = ctx.input(|i| {
            let left = egui::PointerButton::Primary;
            let more =
                i.pointer.button_double_clicked(left) || i.pointer.button_triple_clicked(left);
            i.pointer.primary_clicked() && !more && !i.modifiers.shift
        });
        if clicked && let Some(labels) = ctx.plugin_opt::<LabelSelectionState>() {
            labels.lock().clear_selection();
        }
        for event in ctx.input(|i| i.events.clone()) {
            match event {
                // egui copies the words that are selected in a message.
                egui::Event::Copy if words_selected(ctx) => {}
                egui::Event::Copy => self.copy_selection(),
                egui::Event::Paste(text) => {
                    if !self.paste_own(Some(&text)) {
                        let look = self.look_in_clipboard.clone();
                        self.paste_found(move || look());
                    }
                }
                egui::Event::PasteImage(picture) => {
                    if !self.paste_own(None) {
                        self.paste_found(move || Found::Picture(Arc::unwrap_or_clone(picture)));
                    }
                }
                _ => {}
            }
        }
    }

    /// Read the selection into a clip on a worker. What other programs get is
    /// made after that, as it takes longer.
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
        let task = Task::start(&self.wake, move || {
            let clip = Clip::gather(items, &storage).map_err(|e| format!("{e:#}"))?;
            Ok((clip, storage))
        });
        self.clipboard.copying = Some((self.clipboard.order.next(), task));
    }

    /// Make a picture or text of the items copied and put it on the system
    /// clipboard.
    fn put_clip(&mut self, number: u64, clip: Arc<Clip>, storage: Storage) {
        let (order, put) = (self.clipboard.order.clone(), self.put.clone());
        let task = Task::start(&self.wake, move || {
            let out = outward(&clip.items, &storage).map_err(|e| format!("{e:#}"))?;
            order.put(number, || put(out)).map(|out| Own::of(&out))
        });
        self.clipboard.putting = Some((number, task));
    }

    /// Put a picked color on the system clipboard, and say so once it is there.
    pub(super) fn copy_color(&mut self, color: String) {
        let (order, put) = (self.clipboard.order.clone(), self.put.clone());
        let (number, text) = (order.next(), color.clone());
        let task = Task::start(&self.wake, move || {
            order.put(number, || put(Out::Text(text))).map(drop)
        });
        self.clipboard.color = Some((color, task));
    }

    /// Paste our items when a paste is known to mean them, without a look at
    /// any pixels. `text` is what the clipboard holds, if it is text.
    fn paste_own(&mut self, text: Option<&str>) -> bool {
        let clipboard = &mut self.clipboard;
        if clipboard.copying.is_some() {
            clipboard.waiting.push(lock(&self.board).storage.clone());
            return true;
        }
        // While a copy is on its way there, the clipboard is still behind it.
        let order = &clipboard.order;
        let putting = clipboard.putting.as_ref();
        let own = putting.is_some_and(|(number, _)| order.is_latest(*number))
            || matches!((&clipboard.own, text), (Some(Own::Text(own)), Some(text)) if own == text);
        match &clipboard.clip {
            Some(clip) if own => {
                let clip = clip.clone();
                self.paste_clip(&clip);
                true
            }
            _ => false,
        }
    }

    /// Paste our items back, or beside them.
    fn paste_clip(&mut self, clip: &Clip) {
        let mut board = lock(&self.board);
        let pasted = board.paste(clip, None);
        self.wake.after_save(&board);
        drop(board);
        if let Err(e) = pasted {
            self.paste_failed(format!("{e:#}"));
        }
    }

    /// Turn a picture that `find` brings into a board item, on a worker.
    fn paste_found(&mut self, find: impl FnOnce() -> Found + Send + 'static) {
        let board = lock(&self.board);
        let (storage, at, zoom) = (
            board.storage.clone(),
            board.doc.view.center,
            board.doc.view.zoom,
        );
        drop(board);
        let files = storage.clone();
        let copied = self.clipboard.own.clone().zip(self.clipboard.clip.clone());
        let task = Task::start(&self.wake, move || {
            let picture = match find() {
                Found::Picture(picture) => picture,
                Found::Files(files) => return Ok(Pasted::Files(files)),
                Found::Nothing => return Ok(Pasted::Items(Vec::new())),
            };
            if let Some((own, clip)) = copied
                && own.is(&picture)
            {
                return Ok(Pasted::Clip(clip));
            }
            let [w, h] = picture.resolution();
            let mut rgba = Vec::with_capacity(picture.pixels().len() * 4);
            for pixel in picture.pixels() {
                rgba.extend_from_slice(&pixel.to_srgba_unmultiplied());
            }
            let raw = image::RgbaImage::from_raw(w as u32, h as u32, rgba)
                .ok_or("The pasted picture has no pixels")?;
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(raw)
                .write_to(&mut png, image::ImageFormat::Png)
                .map_err(|e| {
                    format!("The pasted picture could not be turned into an image: {e}")
                })?;
            assets::import_bytes(&files, "Clipboard.png", png.get_ref(), Some(360. / zoom))
                .map(Pasted::Items)
                .map_err(|e| format!("{e:#}"))
        });
        let tool = self.widget.tools.tool();
        self.clipboard.pasting.push(Pasting {
            storage,
            at,
            tool,
            task,
        });
    }

    /// Take in what the clipboard workers did.
    pub(super) fn poll_clipboard(&mut self, ctx: &egui::Context) {
        if let Some((number, task)) = &self.clipboard.copying
            && let Some(done) = task.poll()
        {
            let number = *number;
            self.clipboard.copying = None;
            match done {
                Some(Ok((clip, storage))) => {
                    let clip = Arc::new(clip);
                    self.clipboard.clip = Some(clip.clone());
                    self.clipboard.own = None;
                    self.put_clip(number, clip, storage);
                }
                failed => {
                    let unexpected = "Copying the selection failed unexpectedly.".into();
                    let why = failed.and_then(Result::err).unwrap_or(unexpected);
                    match std::mem::take(&mut self.clipboard.waiting).is_empty() {
                        true => self.error = Some(why),
                        false => self.paste_failed(why),
                    }
                }
            }
        }
        if let Some((number, task)) = &self.clipboard.putting
            && let Some(done) = task.poll()
        {
            let number = *number;
            self.clipboard.putting = None;
            match done {
                Some(Ok(own)) => self.clipboard.own = Some(own),
                // The clipboard has something newer.
                _ if !self.clipboard.order.is_latest(number) => {}
                // A name for our items, through egui's own way to the clipboard.
                _ => {
                    let name = format!("refdesk-clip:{}:{number}", std::process::id());
                    ctx.copy_text(name.clone());
                    self.clipboard.own = Some(Own::Text(name));
                    self.toast.show("Copied, but only for pasting in Refdesk");
                }
            }
        }
        if let Some((_, task)) = &self.clipboard.color
            && let Some(done) = task.poll()
            && let Some((color, _)) = self.clipboard.color.take()
        {
            self.toast.show(match done {
                Some(Ok(())) => format!("{color} copied"),
                _ => format!("Picked {color}"),
            });
        }
        if self.clipboard.copying.is_none()
            && let Some(clip) = self.clipboard.clip.clone()
        {
            for storage in std::mem::take(&mut self.clipboard.waiting) {
                match self.landing(&storage) {
                    Landing::Now => self.paste_clip(&clip),
                    Landing::Later => self.clipboard.waiting.push(storage),
                    Landing::Never => self.pasted_elsewhere(),
                }
            }
        }
        for pasting in std::mem::take(&mut self.clipboard.pasting) {
            let landing = self.landing(&pasting.storage);
            let done = match landing {
                Landing::Later => None,
                _ => pasting.task.poll(),
            };
            match done {
                None => self.clipboard.pasting.push(pasting),
                Some(done) => self.finish_paste(pasting, landing, done),
            }
        }
    }

    /// Put what was read onto the board.
    fn finish_paste(
        &mut self,
        pasting: Pasting,
        landing: Landing,
        done: Option<Result<Pasted, String>>,
    ) {
        let unexpected = || Err("Pasting the picture failed unexpectedly.".into());
        let items = match done.unwrap_or_else(unexpected) {
            Err(why) => return self.paste_failed(why),
            // These are still to be read, and only then have to find their board.
            Ok(Pasted::Files(files)) => {
                return self.queue(Batch::of(files, false), pasting.storage, pasting.at);
            }
            Ok(Pasted::Items(items)) if items.is_empty() => {
                return self.toast.show("There is no picture to paste");
            }
            Ok(Pasted::Clip(clip)) if landing == Landing::Now => return self.paste_clip(&clip),
            Ok(Pasted::Clip(_)) => return self.pasted_elsewhere(),
            Ok(Pasted::Items(items)) => items,
        };
        if landing != Landing::Now {
            discard_elsewhere(pasting.storage, items);
            return self.pasted_elsewhere();
        }
        let mut board = lock(&self.board);
        let added = board.add_new(items, Some(pasting.at));
        self.wake.after_save(&board);
        drop(board);
        if let Err(e) = added {
            self.paste_failed(format!("{e:#}"));
        }
        // Not when the person has gone on to something else.
        if self.widget.tools.tool() == pasting.tool {
            self.widget.tools.set_tool(Tool::Select);
        }
    }

    fn paste_failed(&mut self, why: String) {
        self.error = Some(why);
        // A window that was closing stays, so that this can be read.
        if matches!(self.leaving, Some(Leaving::Close)) {
            self.stay();
        }
    }

    fn pasted_elsewhere(&mut self) {
        self.notices.push(Notice::Text(
            "What you pasted was not added: another board was opened before it was ready.".into(),
        ));
    }

    /// Give up what is on its way, which another program may never hand over.
    pub(super) fn dont_paste(&mut self) {
        self.clipboard.waiting.clear();
        for Pasting { storage, task, .. } in self.clipboard.pasting.drain(..) {
            thread::spawn(move || {
                if let Some(Ok(Pasted::Items(items))) = task.wait() {
                    assets::discard(&storage, &items);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, board};
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use refdesk_core::Edit;
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    /// What the system clipboard would hold.
    type System = Arc<Mutex<Option<Out>>>;

    /// A 40 by 20 picture, no two pixels of which are alike.
    fn pixel(x: u32, y: u32) -> [u8; 4] {
        [x as u8 * 6, y as u8 * 12, 7, 255]
    }

    struct Window {
        h: Harness<'static, BoardApp>,
        system: System,
        _dir: tempfile::TempDir,
    }

    impl Window {
        /// Two notes, a line and, as item 4 under a line of its own, the picture.
        fn new(change: impl FnOnce(&mut Item)) -> Self {
            let (mut board, dir) = board();
            let file = RgbaImage::from_fn(40, 20, |x, y| image::Rgba(pixel(x, y)));
            let file = refdesk_render::png(&file).unwrap();
            let mut items =
                assets::import_bytes(&board.storage, "p.png", &file, Some(400.)).unwrap();
            items[0].bounds = [100., 100., 400., 200.];
            change(&mut items[0]);
            let line = Shape::Stroke {
                points: vec![[100., 200.], [500., 200.]],
                pressure: vec![],
            };
            items.push(Item::path(0, line, "#ffffff", 40.));
            board.apply_edit(Edit::Add(items)).unwrap();
            let mut h = app(board, &dir.path().join("live.sock"));
            let system = System::default();
            let (kept, seen) = (system.clone(), system.clone());
            h.state_mut().put = Arc::new(move |out| {
                *lock(&kept) = Some(out.clone());
                Ok(out)
            });
            h.state_mut().look_in_clipboard = Arc::new(move || match &*lock(&seen) {
                Some(Out::Picture(p)) => Found::Picture(seen_by_egui(p)),
                _ => Found::Nothing,
            });
            Self {
                h,
                system,
                _dir: dir,
            }
        }

        fn until(&mut self, what: &str, done: impl Fn(&BoardApp) -> bool) {
            let limit = Instant::now() + Duration::from_secs(20);
            while !done(self.h.state()) {
                assert!(Instant::now() < limit, "never happened: {what}");
                std::thread::sleep(Duration::from_millis(1));
                self.h.step();
            }
        }

        fn start_copy(&mut self, ids: &[u64]) {
            lock(&self.h.state().board).selection = ids.to_vec();
            self.h.event(egui::Event::Copy);
            self.h.step();
        }

        fn copy(&mut self, ids: &[u64]) -> Out {
            self.start_copy(ids);
            self.until("the copy", |app| !app.clipboard.putting());
            lock(&self.system).clone().unwrap()
        }

        fn copy_picture(&mut self, ids: &[u64]) -> RgbaImage {
            match self.copy(ids) {
                Out::Picture(picture) => picture,
                Out::Text(text) => panic!("text: {text}"),
            }
        }

        /// Ctrl+V, as egui passes it on.
        fn paste(&mut self) {
            let event = match lock(&self.system).as_ref().unwrap() {
                Out::Text(text) => egui::Event::Paste(text.clone()),
                Out::Picture(p) => egui::Event::PasteImage(Arc::new(seen_by_egui(p))),
            };
            self.h.event(event);
            self.h.step();
            self.until("the paste", |app| !app.clipboard.busy());
            assert_eq!(self.h.state().error, None);
        }

        fn items(&self) -> Vec<Item> {
            lock(&self.h.state().board).doc.items.to_vec()
        }

        fn shows(&self, text: &str) -> bool {
            self.h.query_all_by_label(text).next().is_some()
        }
    }

    /// Through a PNG, as on the real one.
    fn seen_by_egui(picture: &RgbaImage) -> ColorImage {
        let png = refdesk_render::png(picture).unwrap();
        let picture = image::load_from_memory(&png).unwrap().into_rgba8();
        let size = [picture.width() as usize, picture.height() as usize];
        ColorImage::from_rgba_unmultiplied(size, &picture)
    }

    #[test]
    fn one_picture_is_copied_with_the_pixels_of_its_file() {
        // The right half but one row, a quarter turn clockwise, see-through.
        let mut w = Window::new(|i| {
            i.opacity = 0.5;
            let p = i.picture_mut().unwrap();
            p.crop = Some([0.5, 0.05, 0.5, 0.95]);
            p.turns = 1;
        });
        let copied = w.copy_picture(&[4]);
        let expected = RgbaImage::from_fn(19, 20, |x, y| image::Rgba(pixel(20 + y, 19 - x)));
        assert_eq!(copied, expected, "and nothing of the line over it");

        let mut w = Window::new(|i| {
            i.gray = true;
            i.picture_mut().unwrap().mirror = true;
        });
        let copied = w.copy_picture(&[4]);
        assert_eq!(copied.dimensions(), (40, 20));
        for (x, y, p) in copied.enumerate_pixels() {
            let [r, g, b, _] = pixel(39 - x, y).map(f64::from);
            let gray = (0.2126 * r + 0.7152 * g + 0.0722 * b).round() as u8;
            assert_eq!(p.0, [gray, gray, gray, 255], "at {x} {y}");
        }

        // Tilted by hand or by an AI, on nothing.
        let mut w = Window::new(|i| i.rot = 45.);
        let copied = w.copy_picture(&[4]);
        assert_eq!(copied.dimensions(), (43, 43));
        assert_eq!(copied.get_pixel(0, 0).0[3], 0);
        assert_eq!(copied.get_pixel(21, 21).0[3], 255);
    }

    #[test]
    fn notes_are_copied_as_text_and_anything_else_as_an_export() {
        let mut w = Window::new(|_| {});
        lock(&w.h.state().board)
            .change(|items| {
                for (n, words) in [(0, "below"), (1, "above\n")] {
                    items[n].bounds[1] = -100. * n as f64;
                    if let Shape::Note { text, .. } = &mut items[n].shape {
                        *text = words.into();
                    }
                }
                Ok(())
            })
            .unwrap();
        let Out::Text(text) = w.copy(&[1, 2]) else {
            panic!("notes are text")
        };
        assert_eq!(text, "above\n\nbelow");
        w.paste();
        assert_eq!(w.items().len(), 7, "the notes, not their words");

        // Twice the board's size and 48 pixels around, with room for the line.
        let drawn = w.copy_picture(&[4, 5]);
        assert_eq!(drawn.dimensions(), (2 * 480 + 96, 2 * 200 + 96));
        assert_eq!(drawn.get_pixel(0, 0).0, [0; 4], "no background");
        assert_eq!(drawn.get_pixel(528, 248).0, [255; 4], "the line is on top");
    }

    #[test]
    fn a_copy_comes_back_as_the_items_themselves() {
        let crop = Some([0.25, 0., 0.5, 1.]);
        let mut w = Window::new(|i| i.picture_mut().unwrap().crop = crop);
        lock(&w.h.state().board)
            .change(|items| {
                items[3].group = Some(4);
                items[4].group = Some(4);
                Ok(())
            })
            .unwrap();
        let revision = lock(&w.h.state().board).doc.revision;
        w.copy(&[4, 5]);
        w.paste();
        let items = w.items();
        assert_eq!(items.len(), 7);
        assert_eq!(items[5].picture().unwrap().crop, crop);
        assert!(matches!(items[6].shape, Shape::Stroke { .. }));
        assert!(items[5].group.is_some() && items[5].group == items[6].group);
        assert_ne!(items[5].group, Some(4));
        assert_eq!(lock(&w.h.state().board).doc.revision, revision + 1);

        // One picture too, also when a program puts text beside it.
        w.copy(&[4]);
        w.h.event(egui::Event::Paste("words".into()));
        w.h.step();
        w.until("the paste", |app| !app.clipboard.busy());
        let items = w.items();
        assert_eq!(items.len(), 8);
        assert_eq!(items[7].picture().unwrap().crop, crop);
    }

    #[test]
    fn what_was_copied_elsewhere_afterwards_wins() {
        let mut w = Window::new(|_| {});
        // Our picture, after a single stroke in a painting program.
        let mut other = w.copy_picture(&[4]);
        other.put_pixel(3, 3, image::Rgba([255; 4]));
        *lock(&w.system) = Some(Out::Picture(other.clone()));
        w.paste();
        let items = w.items();
        assert_eq!(items.len(), 6);
        let Shape::Image(pasted) = &items[5].shape else {
            panic!("a picture")
        };
        let storage = lock(&w.h.state().board).storage.clone();
        let file = storage.bytes(AssetKind::Image, &pasted.asset).unwrap();
        let file = image::load_from_memory(&file).unwrap().into_rgba8();
        assert_eq!(file, other);

        w.copy(&[1]);
        *lock(&w.system) = Some(Out::Text("other words".into()));
        w.paste();
        assert_eq!(w.items().len(), 6);
        w.h.step();
        assert!(w.shows("There is no picture to paste"));
    }

    #[test]
    fn a_paste_does_not_wait_for_the_picture_of_a_copy() {
        let mut w = Window::new(|_| {});
        let (go, held) = mpsc::channel::<()>();
        let held = Mutex::new(held);
        w.h.state_mut().put = Arc::new(move |out| {
            let _ = lock(&held).recv_timeout(Duration::from_secs(20));
            Ok(out)
        });
        *lock(&w.system) = Some(Out::Text("from before".into()));
        w.start_copy(&[4]);
        w.paste();
        w.until("the items", |app| {
            lock(&app.board).doc.items.len() == 6 && app.clipboard.putting()
        });
        w.paste();
        assert_eq!(w.items().len(), 7);
        assert!(w.h.state().clipboard.putting(), "still on its way");
        drop(go);
        w.until("the copy", |app| !app.clipboard.putting());
    }

    #[test]
    fn only_the_last_thing_copied_reaches_the_clipboard() {
        let mut w = Window::new(|_| {});
        let order = w.h.state().clipboard.order.clone();
        // Both are made while something is being put there.
        let gate = order.gate.clone();
        let held = lock(&gate);
        w.start_copy(&[4]);
        w.until("the picture", |app| app.clipboard.putting.is_some());
        w.h.state_mut().copy_color("#ff855e".into());
        drop(held);
        w.until("both", |app| !app.clipboard.putting());
        w.h.step();
        assert!(matches!(&*lock(&w.system), Some(Out::Text(t)) if t == "#ff855e"));
        assert!(w.shows("#ff855e copied"));
        w.paste();
        assert_eq!(w.items().len(), 5, "the picture was overtaken");
    }

    #[test]
    fn without_a_system_clipboard_items_still_come_back() {
        let mut w = Window::new(|_| {});
        w.h.state_mut().put = Arc::new(|_| Err("no clipboard".into()));
        w.start_copy(&[4]);
        let mut name = None;
        w.until("the copy", |app| app.clipboard.copying.is_none());
        while w.h.state().clipboard.putting() {
            w.h.step();
            let commands = &w.h.output().platform_output.commands;
            name = commands.iter().find_map(|c| match c {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            });
        }
        *lock(&w.system) = Some(Out::Text(name.expect("a name for the items")));
        w.paste();
        assert_eq!(w.items().len(), 6);
        assert!(w.shows("Copied, but only for pasting in Refdesk"));
    }

    #[test]
    fn a_huge_picture_is_copied_smaller() {
        let (board, _dir) = board();
        let file = image::RgbImage::from_pixel(8000, 4000, image::Rgb([200, 30, 40]));
        let mut png = std::io::Cursor::new(Vec::new());
        file.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let items = assets::import_bytes(&board.storage, "p.png", png.get_ref(), None).unwrap();
        let copied = itself(&items[0], &board.storage).unwrap();
        assert_eq!(copied.dimensions(), (6928, 3464));
        assert!(copied.pixels().all(|p| p.0 == [200, 30, 40, 255]));
    }

    #[test]
    fn a_picture_is_made_small_enough_for_x11() {
        let mut seed = 1u32;
        let noise = RgbaImage::from_fn(300, 200, |x, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let [r, g, b, _] = seed.to_be_bytes();
            image::Rgba(if x < 150 { [r, g, b, 255] } else { [0; 4] })
        });
        let small = within(noise.clone(), 40_000).unwrap();
        assert!(refdesk_render::png(&small).unwrap().len() <= 40_000);
        assert!(
            small.width() > 150,
            "no smaller than needed: {}",
            small.width()
        );
        let shape = f64::from(small.width()) / f64::from(small.height());
        assert!((shape - 1.5).abs() < 0.02, "{shape}");
        assert_eq!(small.get_pixel(small.width() - 1, 0).0, [0; 4]);
        assert_eq!(within(noise.clone(), 300 * 200 * 4).unwrap(), noise);
    }

    #[test]
    fn words_selected_in_a_message_are_copied_instead_of_items() {
        let mut w = Window::new(|_| {});
        lock(&w.h.state().board).selection = vec![4];
        let line = "Exported to /pictures/study.png";
        let notice = super::super::Notice::Text(line.into());
        w.h.state_mut().notices.push(notice);
        w.h.run();
        // Over all of its words.
        let words = w.h.get_by_label(line).rect();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (from, to) = (words.left_center(), words.right_center());
        w.h.hover_at(from);
        w.h.event(button(from, true));
        w.h.step();
        w.h.hover_at(to);
        w.h.step();
        w.h.event(button(to, false));
        w.h.step();
        w.h.event(egui::Event::Copy);
        w.h.step();
        let commands = &w.h.output().platform_output.commands;
        let copied = |c: &egui::OutputCommand| matches!(c, egui::OutputCommand::CopyText(text) if text == line);
        assert!(commands.iter().any(copied), "{commands:?}");
        assert!(!w.h.state().clipboard.putting());

        // A click on the board, and it is about the items again.
        let empty = w.h.state().widget.rect().left_bottom() + egui::vec2(20., -20.);
        w.h.hover_at(empty);
        w.h.event(button(empty, true));
        w.h.event(button(empty, false));
        w.h.step();
        assert!(matches!(w.copy(&[4]), Out::Picture(_)));
    }

    /// Hold the reading of a copy until the sender is dropped.
    fn hold_copy(w: &mut Window, ids: &[u64]) -> mpsc::Sender<()> {
        w.start_copy(ids);
        let app = w.h.state_mut();
        let (number, copy) = app.clipboard.copying.take().unwrap();
        let (go, held) = mpsc::channel::<()>();
        let task = Task::start(&app.wake, move || {
            let _ = held.recv_timeout(Duration::from_secs(20));
            copy.wait().unwrap()
        });
        app.clipboard.copying = Some((number, task));
        go
    }

    #[test]
    fn items_pasted_before_they_are_read_wait_for_a_drag_to_end() {
        let mut w = Window::new(|_| {});
        let go = hold_copy(&mut w, &[4]);
        w.h.event(egui::Event::Paste("x".into()));
        w.h.step();
        // A press on the first note; the drag is to move that and nothing else.
        let at = w.h.state().widget.rect().center() + egui::vec2(-125., -25.);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        w.h.hover_at(at);
        w.h.event(button(at, true));
        w.h.step();
        drop(go);
        for _ in 0..50 {
            w.h.step();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(w.items().len(), 5);
        let to = at + egui::vec2(-60., -90.);
        w.h.hover_at(to);
        w.h.event(button(to, false));
        w.h.step();
        w.until("the paste", |app| !app.clipboard.busy());
        let items = w.items();
        assert_eq!(items.len(), 6);
        assert_ne!(items[0].bounds[1], -100., "the note has moved");
    }

    #[test]
    fn items_pasted_before_they_are_read_go_to_the_board_they_were_pasted_on() {
        let mut w = Window::new(|_| {});
        let go = hold_copy(&mut w, &[4]);
        w.h.event(egui::Event::Paste("x".into()));
        w.h.step();
        let other = tempfile::tempdir().unwrap();
        let other = other.path().join("other");
        std::fs::create_dir(&other).unwrap();
        w.h.state_mut().open(other);
        w.until("the other board", |app| {
            lock(&app.board).doc.items.is_empty()
        });
        // This one is meant for the board that is there now.
        w.h.event(egui::Event::Paste("x".into()));
        w.h.step();
        drop(go);
        w.until("the paste", |app| !app.clipboard.busy());
        w.h.step();
        assert_eq!(w.items().len(), 1);
        assert!(
            w.h.query_by_label_contains("What you pasted was not added")
                .is_some()
        );
    }
}
