use crate::{board::*, bridge, platform, render};
mod controls;
mod icons;
mod welcome;
use Action::*;
use anyhow::{Result, ensure};
use controls::*;
use gtk::{gdk, gio, glib, prelude::*};
use serde_json::json;
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

mod notes;
#[derive(Clone, Copy, PartialEq)]
enum Handle {
    Body,
    Width,
    Height,
    Corner,
}
enum Drag {
    Pan(View, Pt),
    Move(usize, Handle, Pt),
    Note(Pt),
    Draw(Pt),
}
struct WheelZoom {
    anchor: Pt,
    from: f64,
    to: f64,
    started: Instant,
}
struct Workspace {
    wheel: Option<WheelZoom>,
    board: Board,
    pointer: Pt,
    hidden: bool,
    grid: bool,
    tool: Tool,
    color: usize,
    weight: f64,
    space: bool,
    drag: Option<Drag>,
    editing: Option<notes::Editor>,
    batch: Option<crate::project::Batch>,
    before: Vec<Item>,
    toast: Option<(Instant, String)>,
    dirty: Option<Instant>,
}
type Shared = Rc<RefCell<Workspace>>;

#[cfg(test)]
mod preview;
#[cfg(test)]
#[test]
#[ignore = "Measure steady-state canvas CPU rendering; run with --release --ignored --nocapture"]
fn pan_benchmark() {
    let root = std::env::temp_dir().join(format!("refdesk-perf-{}", std::process::id()));
    let mut u = Workspace::new(Board::open(root.clone()).unwrap());
    let path = root.join("images/1.png");
    image::load_from_memory(include_bytes!("../examples/camera.png"))
        .unwrap()
        .resize_exact(2040, 3154, image::imageops::FilterType::Nearest)
        .save(&path)
        .unwrap();
    u.board.doc.items.push(Item {
        id: 1,
        bounds: [-275., -425., 550., 850.],
        size: 1.,
        color: CORAL.into(),
        shape: Shape::Image {
            asset: "1.png".into(),
            name: "camera".into(),
            source: None,
            pixels: None,
            turns: 0,
            mirror: false,
        },
    });
    let surface = cairo::ImageSurface::create(cairo::Format::Rgb24, 1140, 1030).unwrap();
    let c = cairo::Context::new(&surface).unwrap();
    for z in [0.9, 0.3, 1.8] {
        u.board.doc.view.zoom = z;
        let mut times = Vec::new();
        for n in 0..45 {
            u.board.doc.view.center = [n as f64 * 1.25, n as f64 * 0.68];
            let t = Instant::now();
            u.paint(&c, [1140., 1030.]);
            surface.flush();
            if n >= 5 {
                times.push(t.elapsed().as_secs_f64() * 1000.)
            }
        }
        times.sort_by(f64::total_cmp);
        println!(
            "zoom {z} — median {:.2} ms, p95 {:.2} ms",
            times[20], times[37]
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}
#[cfg(test)]
#[test]
#[ignore = "Set REFDESK_STRESS_PROJECT to a generated .refdesk board"]
fn stress_render() {
    let root =
        PathBuf::from(std::env::var_os("REFDESK_STRESS_PROJECT").expect("provide test project"));
    let start = Instant::now();
    let mut u = Workspace::new(Board::open(root).unwrap());
    // Notes, strokes and repeated placements of one asset are not cache entries.
    let total = u
        .board
        .doc
        .items
        .iter()
        .filter_map(|i| match &i.shape {
            Shape::Image { asset, .. } => Some(asset.as_str()),
            _ => None,
        })
        .collect::<std::collections::HashSet<_>>()
        .len();
    let screen = [1140., 1030.];
    u.board.screen = screen;
    u.board.focus(None).unwrap();
    println!(
        "{total} distinct assets, manifest open {:.2}ms",
        start.elapsed().as_secs_f64() * 1000.
    );
    let surface = cairo::ImageSurface::create(cairo::Format::Rgb24, 1140, 1030).unwrap();
    let c = cairo::Context::new(&surface).unwrap();
    u.board.images.background(&u.board.storage);
    let start = Instant::now();
    u.paint(&c, screen);
    while u.board.images.len() < total {
        assert!(
            start.elapsed().as_secs() < 30,
            "previews did not settle: {} of {}",
            u.board.images.len(),
            total
        );
        if u.board.images.pump() {
            u.paint(&c, screen)
        } else {
            std::thread::sleep(Duration::from_millis(1))
        }
    }
    println!(
        "All {total} previews resident {:.2}s",
        start.elapsed().as_secs_f64()
    );
    let fit = u.board.doc.view;
    for (label, z) in [
        ("overview", fit.zoom),
        ("medium", fit.zoom * 5.),
        ("detail", 1.),
    ] {
        u.board.doc.view = fit;
        u.board.doc.view.zoom = z;
        let mut times = vec![];
        for n in 0..90 {
            u.board.doc.view.center[0] = fit.center[0] + ((n as f64) * 0.1).sin() * 70. / z;
            let t = Instant::now();
            u.board.images.pump();
            u.paint(&c, screen);
            surface.flush();
            if n >= 10 {
                times.push(t.elapsed().as_secs_f64() * 1000.)
            }
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{label} median {:.2} ms, p95 {:.2} ms",
            times[40], times[75]
        );
    }
}
impl Workspace {
    fn new(board: Board) -> Self {
        Self {
            board,
            pointer: [0.; 2],
            hidden: false,
            grid: false,
            wheel: None,
            tool: Tool::Select,
            color: 0,
            weight: 3.,
            space: false,
            drag: None,
            editing: None,
            batch: None,
            before: vec![],
            toast: None,
            dirty: None,
        }
    }
    fn show(&mut self, t: impl Into<String>) {
        self.toast = Some((Instant::now(), t.into()))
    }
    fn report(&mut self, r: Result<()>) {
        if let Err(e) = r {
            self.show(e.to_string())
        }
    }
    fn size(&self) -> f64 {
        if self.tool == Tool::Note {
            self.weight * 2. + 12.
        } else {
            self.weight
        }
    }
    fn paint(&mut self, c: &cairo::Context, s: Pt) {
        let b = &mut self.board;
        b.screen = s;
        let v = b.doc.view;
        render::canvas(c, b, s, v, self.grid && !self.hidden, !self.hidden);
        if !self.hidden
            && b.doc.items.is_empty()
            && self.editing.is_none()
            && matches!(self.tool, Tool::Select | Tool::Pan)
        {
            welcome::draw(c, s);
        }
        if let Some(Drag::Note(origin)) = self.drag {
            let [x, y] = v.screen(origin, s);
            let [a, d] = self.pointer;
            if (a - x).abs() + (d - y).abs() > 6. {
                c.rectangle(x, y, a - x, d - y);
                render::ink(c, COLORS[self.color]);
                c.set_line_width(2.);
                let _ = c.stroke();
            }
        }
        if let Some((_, message)) = &self.toast {
            render::notice(c, s[0], message);
        }
    }
    fn action(&mut self, a: Action) -> Result<()> {
        self.wheel = None;
        let b = &mut self.board;
        match a {
            Pick(t) => {
                self.tool = t;
                b.selected = None
            }
            Undo | Redo => b.history(a == Redo)?,
            Fit => {
                b.focus(None)?;
                b.save()?
            }
            Zoom(k) => {
                let center = b.screen.map(|n| n / 2.);
                self.zoom(center, k)
            }
            Color(i) => self.color = i,
            Size => {
                self.weight = match self.weight as i32 {
                    1 => 3.,
                    3 => 6.,
                    6 => 10.,
                    _ => 1.,
                }
            }
            Actual => {
                b.doc.view.zoom = 1.;
                self.dirty = Some(Instant::now());
            }
            Grid => self.grid = !self.grid,
            Save => {
                b.checkpoint()?;
                self.show("Board saved");
            }
            _ => unreachable!("dialog actions are handled by dispatch"),
        }
        Ok(())
    }
    fn zoom(&mut self, p: Pt, k: f64) {
        if self.drag.is_some() {
            return;
        }
        let b = &mut self.board;
        let v = &mut b.doc.view;
        let old = v.world(p, b.screen);
        v.zoom = (v.zoom * 1.16_f64.powf(k)).clamp(0.001, 32.);
        let new = v.world(p, b.screen);
        v.center[0] += old[0] - new[0];
        v.center[1] += old[1] - new[1];
        self.dirty = Some(Instant::now())
    }
    fn handle(&self, p: Pt) -> Option<(usize, Handle)> {
        if self.hidden {
            return None;
        }
        let b = &self.board;
        let n = b.index(b.selected?).ok()?;
        let i = &b.doc.items[n];
        let [l, t, w, h] = i.bounds;
        let screen = |x, y| b.doc.view.screen([x, y], b.screen);
        let [a, d] = screen(l + w, t + h);
        let radius = if matches!(i.shape, Shape::Image { .. }) {
            (w.min(h) * b.doc.view.zoom * 0.18).clamp(5., 11.)
        } else {
            11.
        };
        if dist([a + 4., d + 4.], p) < radius {
            return Some((n, Handle::Corner));
        }
        if matches!(i.shape, Shape::Note { .. }) {
            if dist([a + 4., screen(l, t + h / 2.)[1]], p) < 11. {
                return Some((n, Handle::Width));
            }
            if dist([screen(l + w / 2., t)[0], d + 4.], p) < 11. {
                return Some((n, Handle::Height));
            }
        }
        None
    }
    fn press(&mut self, p: Pt, pan: bool, double: bool) -> Option<u64> {
        self.wheel = None;
        let handle = self.handle(p);
        let b = &mut self.board;
        let v = b.doc.view;
        let q = v.world(p, b.screen);
        let [x, y] = q;
        if pan || self.space || self.tool == Tool::Pan {
            self.drag = Some(Drag::Pan(v, p));
            return None;
        }
        if self.tool == Tool::Note {
            self.pointer = p;
            self.drag = Some(Drag::Note(q));
            return None;
        }
        if self.tool == Tool::Select {
            let j = handle
                .map(|(n, _)| n)
                .or_else(|| b.doc.items.iter().rposition(|i| i.hit(q, 5. / v.zoom)));
            b.selected = j.map(|n| b.doc.items[n].id);
            if let Some(n) = j {
                let i = &b.doc.items[n];
                if double && handle.is_none() && matches!(i.shape, Shape::Image { .. }) {
                    let id = i.id;
                    let _ = b.focus(Some(id));
                    self.dirty = Some(Instant::now());
                    return None;
                }
                if double && handle.is_none() && matches!(i.shape, Shape::Note { .. }) {
                    return Some(i.id);
                }
                self.before = b.doc.items.clone();
                self.drag = Some(Drag::Move(
                    n,
                    handle.map(|p| p.1).unwrap_or(Handle::Body),
                    q,
                ));
            }
            return None;
        }
        self.before = b.doc.items.clone();
        b.selected = None;
        let id = b.alloc();
        let shape = match self.tool {
            Tool::Pen => Shape::Stroke { points: vec![q] },
            Tool::Arrow => Shape::Arrow { points: [q, q] },
            _ => Shape::Rect,
        };
        b.doc.items.push(Item {
            id,
            bounds: [x, y, 0., 0.],
            shape,
            color: COLORS[self.color].into(),
            size: (self.weight / v.zoom).clamp(0.05, 1000.),
        });
        self.drag = Some(Drag::Draw(q));
        None
    }
    fn motion(&mut self, p: Pt) {
        self.pointer = p;
        let Some(drag) = &self.drag else { return };
        let b = &mut self.board;
        let v = b.doc.view;
        let q = v.world(p, b.screen);
        let [x, y] = q;
        match *drag {
            Drag::Pan(start, pt) => {
                b.doc.view.center = [
                    start.center[0] + (pt[0] - p[0]) / start.zoom,
                    start.center[1] + (pt[1] - p[1]) / start.zoom,
                ]
            }
            Drag::Note(_) => (),
            Drag::Move(n, resize, pt) => {
                let orig = &self.before[n];
                let [l, t, w, h] = orig.bounds;
                let mut i = orig.clone();
                if resize != Handle::Body && matches!(i.shape, Shape::Note { .. }) {
                    let width =
                        (resize != Handle::Height).then_some((w + x - pt[0]).max(i.size * 3.5));
                    let height = (resize != Handle::Width).then_some((h + y - pt[1]).max(0.));
                    if i.reflow(width, height).is_err() {
                        return;
                    }
                } else if resize != Handle::Body {
                    let k = 1. + ((x - pt[0]) * w + (y - pt[1]) * h) / (w * w + h * h).max(1e-6);
                    i.transform(l, t, k.clamp(0.02, 100.))
                } else {
                    i.transform(l + x - pt[0], t + y - pt[1], 1.)
                }
                if i.valid().is_ok() {
                    b.doc.items[n] = i
                }
            }
            Drag::Draw(a) => {
                let i = b.doc.items.last_mut().unwrap();
                match &mut i.shape {
                    Shape::Stroke { points } => {
                        if dist(*points.last().unwrap(), q) * v.zoom > 0.65 {
                            points.push(q);
                            let [l, t, w, h] = i.bounds;
                            i.bounds = [
                                x.min(l),
                                y.min(t),
                                x.max(l + w) - x.min(l),
                                y.max(t + h) - y.min(t),
                            ]
                        }
                    }
                    Shape::Arrow { points } => {
                        points[1] = q;
                        i.rebound()
                    }
                    _ => i.bounds = [x.min(a[0]), y.min(a[1]), (x - a[0]).abs(), (y - a[1]).abs()],
                }
            }
        }
    }
    fn release(&mut self, cancel: bool) -> Result<()> {
        let Some(d) = self.drag.take() else {
            return Ok(());
        };
        let b = &mut self.board;
        if matches!(d, Drag::Note(_)) {
            return Ok(());
        }
        if let Drag::Pan(old, _) = d {
            if cancel {
                b.doc.view = old
            }
            return b.save();
        }
        let prev = std::mem::take(&mut self.before);
        if cancel || matches!(d,Drag::Move(n,_,_) if prev[n].bounds==b.doc.items[n].bounds) {
            b.doc.items = prev;
            return Ok(());
        }
        if matches!(d, Drag::Draw(_)) {
            let a = b.doc.items.last().unwrap();
            if !matches!(a.shape, Shape::Stroke { .. })
                && (a.bounds[2] + a.bounds[3] < 1. || a.valid().is_err())
            {
                b.doc.items = prev;
                return Ok(());
            }
        }
        b.commit(prev)
    }
    fn add(&mut self, paths: Vec<PathBuf>, p: Pt) -> Result<()> {
        ensure!(
            self.drag.is_none() && self.batch.is_none(),
            "Finish the current drag or import first"
        );
        let b = &self.board;
        let job = crate::project::Batch::start(
            b.storage.staging(),
            paths,
            b.doc.view.world(p, b.screen),
            b.doc.view.zoom,
        )?;
        self.show("Looking for images…");
        self.batch = Some(job);
        Ok(())
    }
    fn poll_import(&mut self) -> bool {
        if self.drag.is_some() || self.editing.is_some() {
            return false;
        }
        let Some(job) = self.batch.as_mut() else {
            return false;
        };
        let prev = job.done;
        let finished = job.poll();
        let total = job.total;
        if finished {
            let job = self.batch.take().unwrap();
            match job.finish(&mut self.board) {
                Ok(n) => {
                    self.tool = Tool::Select;
                    self.show(if n == total {
                        platform::keys(&format!("Imported {n} · Ctrl Z to undo"))
                    } else {
                        format!("Imported {n} · {} skipped", total - n)
                    })
                }
                Err(e) => self.show(e.to_string()),
            }
        } else if job.done != prev {
            let done = job.done;
            self.show(format!("Importing {done} / {total}…"))
        } else {
            return false;
        }
        true
    }
    fn paste(&mut self, bytes: &[u8]) -> Result<()> {
        ensure!(self.drag.is_none(), "Finish the current drag first");
        let b = &mut self.board;
        let id = b.alloc();
        let mut i = crate::assets::ingest(
            b.storage.staging(),
            id,
            bytes,
            "Clipboard".into(),
            [0., 0.],
            Some(360. / b.doc.view.zoom),
        )?;
        let [x, y] = b.doc.view.center;
        i.bounds[0] = x - i.bounds[2] / 2.;
        i.bounds[1] = y - i.bounds[3] / 2.;
        let prev = b.doc.items.clone();
        b.doc.items.push(i);
        b.commit(prev)?;
        b.selected = Some(id);
        self.tool = Tool::Select;
        Ok(())
    }
    fn export(&mut self, path: PathBuf) -> Result<()> {
        let b = &mut self.board;
        let r = b.area().unwrap_or(b.doc.view.region(b.screen));
        let scale = (3200. / r[2].max(r[3]).max(1.)).min(2.);
        let s = [(r[2] * scale + 96.).ceil(), (r[3] * scale + 96.).ceil()];
        let bytes = render::snapshot(b, s, View::fit(r, s, 48.))?;
        std::fs::write(path, bytes)?;
        self.show("PNG exported");
        Ok(())
    }
}
fn dispatch(area: &gtk::DrawingArea, state: &Shared, a: Action) {
    if matches!(a, New | Open | SaveAs | Folder) {
        projects(area, state, a);
    } else if matches!(a, Import | Export) {
        let win = area.root().unwrap().downcast::<gtk::Window>().unwrap();
        let state = state.clone();
        let area = area.clone();
        let dialog = gtk::FileDialog::new();
        if a == Import {
            dialog.set_title("Add references");
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("Images"));
            for ext in ["png", "jpg", "jpeg", "gif", "webp", "bmp"] {
                filter.add_suffix(ext)
            }
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            dialog.set_filters(Some(&filters));
            dialog.open_multiple(Some(&win), gio::Cancellable::NONE, move |result| {
                if let Ok(files) = result {
                    let paths = files
                        .iter::<gio::File>()
                        .filter_map(|f| f.ok()?.path())
                        .collect();
                    let mut u = state.borrow_mut();
                    let p = u.board.screen.map(|x| x / 2.);
                    let r = u.add(paths, p);
                    u.report(r);
                    area.queue_draw()
                }
            })
        } else {
            dialog.set_initial_name(Some("refdesk.png"));
            dialog.save(Some(&win), gio::Cancellable::NONE, move |result| {
                if let Some(path) = result.ok().and_then(|f| f.path()) {
                    let mut u = state.borrow_mut();
                    let r = u.export(path);
                    u.report(r);
                    area.queue_draw()
                }
            })
        }
    } else {
        let mut u = state.borrow_mut();
        let r = u.action(a);
        u.report(r);
        area.queue_draw()
    }
}
fn projects(area: &gtk::DrawingArea, state: &Shared, action: Action) {
    let win = area.root().unwrap().downcast::<gtk::Window>().unwrap();
    let dialog = gtk::FileDialog::new();
    let area = area.clone();
    let state = state.clone();
    let parent = win.clone();
    let chosen = move |result: Result<gio::File, glib::Error>| {
        let Some(path) = result.ok().and_then(|f| f.path()) else {
            return;
        };
        let mut u = state.borrow_mut();
        let operation = || -> Result<()> {
            ensure!(
                u.batch.is_none() && u.drag.is_none(),
                "Finish the current import first"
            );
            let center = u.board.screen.map(|a| a / 2.);
            if action == Folder {
                return u.add(vec![path], center);
            }
            if action != SaveAs {
                u.board.checkpoint()?;
            }
            let mut b = match action {
                Open => crate::project::open(&path)?,
                New => crate::project::create(&path, None)?,
                _ => crate::project::create(&path, Some(&u.board))?,
            };
            crate::project::remember(&b.root)?;
            b.images.background(&b.storage);
            b.screen = u.board.screen;
            win.set_title(Some(&format!(
                "Refdesk — {}",
                b.root.file_name().unwrap_or_default().to_string_lossy()
            )));
            *u = Workspace::new(b);
            Ok(())
        };
        let r = operation();
        u.report(r);
        area.queue_draw()
    };
    if action == Folder {
        dialog.set_title("Import an image folder");
        dialog.select_folder(Some(&parent), gio::Cancellable::NONE, chosen)
    } else if action == Open {
        dialog.set_title("Open a .refdesk file or a folder’s board.json");
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Refdesk projects"));
        filter.add_suffix("refdesk");
        filter.add_pattern("board.json");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        dialog.set_filters(Some(&filters));
        dialog.open(Some(&parent), gio::Cancellable::NONE, chosen)
    } else {
        dialog.set_title(if action == New {
            "New project"
        } else {
            "Save project as"
        });
        dialog.set_initial_name(Some("Study.refdesk"));
        dialog.save(Some(&parent), gio::Cancellable::NONE, chosen)
    }
}
fn keys(area: &gtk::DrawingArea, state: &Shared, help: &gtk::MenuButton) {
    let help = help.clone();
    use gdk::Key as K;
    let ctl = gtk::EventControllerKey::new();
    let st = state.clone();
    ctl.connect_key_released(move |_, k, _, _| {
        if k == K::space {
            st.borrow_mut().space = false
        }
    });
    let st = state.clone();
    let weak = area.downgrade();
    ctl.connect_key_pressed(move |_, key, _, mods| {
        let area = weak.upgrade().unwrap();
        let ctrl = platform::command(mods);
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let k = key.to_lower();
        let mut u = st.borrow_mut();
        u.wheel = None;
        if k == K::Escape {
            let _ = u.release(true);
            u.hidden = false;
            u.tool = Tool::Select;
            u.board.selected = None;
            area.queue_draw();
            return glib::Propagation::Stop;
        }
        if u.drag.is_some() {
            return glib::Propagation::Stop;
        }
        let a = if ctrl {
            match k {
                K::z => Some(if shift { Redo } else { Undo }),
                K::y => Some(Redo),
                K::n if shift => Some(New),
                K::o if shift => Some(Open),
                K::s if shift => Some(SaveAs),
                K::s => Some(Save),
                K::i => Some(Folder),
                K::o => Some(Import),
                K::e => Some(Export),
                K::v => {
                    let st = st.clone();
                    let area = area.clone();
                    area.clipboard()
                        .read_texture_async(gio::Cancellable::NONE, move |res| {
                            let mut u = st.borrow_mut();
                            if let Ok(Some(t)) = res {
                                let r = u.paste(&t.save_to_png_bytes());
                                u.report(r)
                            } else {
                                u.show("Copy an image first")
                            };
                            area.queue_draw()
                        });
                    None
                }
                _ => return glib::Propagation::Proceed,
            }
        } else {
            match k {
                K::space => {
                    u.space = true;
                    None
                }
                K::Tab => {
                    u.hidden = !u.hidden;
                    None
                }
                K::question => {
                    if !u.hidden {
                        drop(u);
                        help.popup();
                        return glib::Propagation::Stop;
                    }
                    None
                }
                K::g => Some(Grid),
                K::_1 | K::KP_1 => Some(Actual),
                K::p => Some(Pick(Tool::Pen)),
                K::v => Some(Pick(Tool::Select)),
                K::h => Some(Pick(Tool::Pan)),
                K::a => Some(Pick(Tool::Arrow)),
                K::r => Some(Pick(Tool::BoxTool)),
                K::n => Some(Pick(Tool::Note)),
                K::f if shift => {
                    let id = u.board.selected;
                    let r = u.board.focus(id);
                    u.report(r);
                    None
                }
                K::f => Some(Fit),
                K::plus | K::equal => Some(Zoom(1.)),
                K::minus => Some(Zoom(-1.)),
                K::Delete | K::BackSpace | K::t | K::m | K::bracketleft | K::bracketright => {
                    if let Some(id) = u.board.selected {
                        let op = match k {
                            K::t => Op::Rotate { id },
                            K::m => Op::Mirror { id },
                            K::bracketleft => Op::Back { id },
                            K::bracketright => Op::Front { id },
                            _ => Op::Delete { id },
                        };
                        let r = u.board.edit(vec![op]).map(|_| ());
                        u.report(r)
                    }
                    None
                }
                _ => return glib::Propagation::Proceed,
            }
        };
        drop(u);
        if let Some(a) = a {
            dispatch(&area, &st, a)
        }
        area.queue_draw();
        glib::Propagation::Stop
    });
    area.add_controller(ctl);
}
fn pointers(area: &gtk::DrawingArea, state: &Shared) {
    let motion = gtk::EventControllerMotion::new();
    let st = state.clone();
    let weak = area.downgrade();
    motion.connect_motion(move |_, x, y| {
        let area = weak.upgrade().unwrap();
        let mut u = st.borrow_mut();
        let redraw = u.drag.is_some();
        u.motion([x, y]);
        let cursor = if u.space || u.tool == Tool::Pan {
            "grab"
        } else if u.tool == Tool::Select {
            match u.handle([x, y]).map(|h| h.1) {
                Some(Handle::Width) => "ew-resize",
                Some(Handle::Height) => "ns-resize",
                Some(Handle::Corner) => "nwse-resize",
                _ => "default",
            }
        } else if u.tool == Tool::Note {
            "text"
        } else {
            "crosshair"
        };
        if area.cursor().and_then(|c| c.name()).as_deref() != Some(cursor) {
            area.set_cursor_from_name(Some(cursor));
        }
        if redraw {
            area.queue_draw()
        }
    });
    area.add_controller(motion);
    let click = gtk::GestureClick::new();
    click.set_button(0);
    let weak = area.downgrade();
    let st = state.clone();
    click.connect_pressed(move |ctl, n, x, y| {
        let area = weak.upgrade().unwrap();
        if !notes::finish(&area, &st, false) {
            return;
        }
        area.grab_focus();
        let mut u = st.borrow_mut();
        if u.drag.is_some() {
            return;
        }
        let p = [x, y];
        let note = u.press(p, ctl.current_button() != 1, n == 2);
        drop(u);
        if let Some(note) = note {
            notes::begin(&area, &st, Some(note), [0.; 4])
        }
        area.queue_draw()
    });
    let weak = area.downgrade();
    let st = state.clone();
    click.connect_released(move |_, _, x, y| {
        let mut u = st.borrow_mut();
        u.motion([x, y]);
        let area = weak.upgrade().unwrap();
        if let Some(Drag::Note([l, t])) = u.drag {
            let [a, b] = u.board.doc.view.world([x, y], u.board.screen);
            u.drag = None;
            drop(u);
            notes::begin(
                &area,
                &st,
                None,
                [a.min(l), b.min(t), (a - l).abs(), (b - t).abs()],
            );
        } else {
            let r = u.release(false);
            u.report(r);
        }
        area.queue_draw()
    });
    let st = state.clone();
    click.connect_cancel(move |_, _| {
        let _ = st.borrow_mut().release(true);
    });
    area.add_controller(click);
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    let st = state.clone();
    let weak = area.downgrade();
    scroll.connect_scroll(move |scroll, _, dy| {
        let mut u = st.borrow_mut();
        if u.editing.is_some() || u.drag.is_some() {
            return glib::Propagation::Stop;
        }
        let p = u.pointer;
        let area = weak.upgrade().unwrap();
        if scroll.unit() == gdk::ScrollUnit::Surface {
            // Precision touchpads already emit continuous surface-pixel deltas.
            u.wheel = None;
            u.zoom(p, (-dy / 40.).clamp(-3., 3.));
            area.queue_draw();
        } else {
            let from = u.board.doc.view.zoom;
            let running = u.wheel.is_some();
            let base = u.wheel.as_ref().map_or(from, |w| w.to);
            let to = (base * 1.16_f64.powf(-dy.clamp(-4., 4.))).clamp(0.001, 32.);
            u.wheel = Some(WheelZoom {
                anchor: p,
                from,
                to,
                started: Instant::now(),
            });
            if !running {
                let state = st.clone();
                area.add_tick_callback(move |area, _| {
                    let mut u = state.borrow_mut();
                    let Some(ref anim) = u.wheel else {
                        return glib::ControlFlow::Break;
                    };
                    let t = (anim.started.elapsed().as_secs_f64() / 0.110).min(1.);
                    let next = anim.from * (anim.to / anim.from).powf(1. - (1. - t).powi(3));
                    let delta = (next / u.board.doc.view.zoom).ln() / 1.16_f64.ln();
                    let anchor = anim.anchor;
                    u.zoom(anchor, delta);
                    area.queue_draw();
                    if t >= 1. {
                        u.wheel = None;
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                });
            }
        }
        glib::Propagation::Stop
    });
    area.add_controller(scroll);
    let dropper = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    let st = state.clone();
    let weak = area.downgrade();
    dropper.connect_drop(move |_, value, x, y| {
        let Ok(list) = value.get::<gdk::FileList>() else {
            return false;
        };
        let paths = list.files().iter().filter_map(|f| f.path()).collect();
        let mut u = st.borrow_mut();
        let r = u.add(paths, [x, y]);
        let ok = r.is_ok();
        u.report(r);
        weak.upgrade().unwrap().queue_draw();
        ok
    });
    area.add_controller(dropper);
}
pub fn run(project: Option<PathBuf>) -> Result<()> {
    let (_lock, rx) = match bridge::start() {
        Ok(pair) => pair,
        Err(e) => {
            if let Some(path) = project {
                bridge::call("open_project", json!({"path":platform::canonical(&path)?}))?;
                return Ok(());
            }
            if bridge::call("present", json!({})).is_ok() {
                return Ok(());
            }
            return Err(e);
        }
    };
    let mut board = if let Some(path) = project {
        let b = crate::project::open(&path)?;
        crate::project::remember(&b.root)?;
        b
    } else {
        crate::project::resume()?
    };
    board.images.background(&board.storage);
    let state = Rc::new(RefCell::new(Workspace::new(board)));
    let app = gtk::Application::builder()
        .application_id("io.refdesk.Refdesk")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let rx = RefCell::new(Some(rx));
    app.connect_activate(move |app| {
        let Some(rx) = rx.take() else { return };
        let area = gtk::DrawingArea::builder()
            .focusable(true)
            .width_request(500)
            .height_request(450)
            .build();
        let st = state.clone();
        area.set_draw_func(move |_, c, w, h| st.borrow_mut().paint(c, [w as f64, h as f64]));
        pointers(&area, &state);

        let win = gtk::ApplicationWindow::builder()
            .application(app)
            .title(if state.borrow().board.root==data_dir(){String::from("Refdesk")}else{format!("Refdesk — {}",state.borrow().board.root.file_name().unwrap_or_default().to_string_lossy())})
            .default_width(1140)
            .default_height(760)
            .build();
        let mut controls = Controls::attach(&win, &area, &state);
        keys(&area, &state, &controls.help);
        let st = state.clone();
        let weak=area.downgrade();
        win.connect_close_request(move |_| {
            if let Some(area)=weak.upgrade(){if !notes::finish(&area,&st,false){return glib::Propagation::Stop}}
            let mut u = st.borrow_mut();
            if u.batch.is_some(){u.show("Please wait for import to finish");return glib::Propagation::Stop}
            let _ = u.release(false);
            if let Err(e) = u.board.checkpoint() {
                u.show(format!("Save failed: {e}"));if let Some(a)=weak.upgrade(){a.queue_draw()}return glib::Propagation::Stop
            }
            glib::Propagation::Proceed
        });
        let st = state.clone();
        let weak = area.downgrade();
        let views=bridge::Views::start();
        let mut idle=Instant::now();
        let mut seen=None;
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let Some(area) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let mut u = st.borrow_mut();
            if u.board.images.pump() | u.poll_import(){area.queue_draw()}
            controls.sync(&u);
            if u.toast
                .as_ref()
                .is_some_and(|(t, _)| t.elapsed().as_secs_f32() > 2.4)
            {
                u.toast = None;
                area.queue_draw()
            }
            if u.dirty.is_some_and(|t| t.elapsed().as_millis() > 400) && u.drag.is_none() {
                let r = u.board.save();
                u.report(r);
                u.dirty = None
            }
            if seen!=Some(u.board.doc.revision) || u.drag.is_some() {
                seen=Some(u.board.doc.revision);idle=Instant::now()
            }else if idle.elapsed()>Duration::from_secs(1) {
                if let crate::archive::Storage::Packed(p)=&u.board.storage {p.idle(&u.board)}
                idle=Instant::now()
            }
            if let Ok(req) = rx.try_recv() {
                if req.name=="open_project" {
                    let mut run=||->Result<()>{
                        ensure!(u.batch.is_none() && u.drag.is_none() && u.editing.is_none(),"Finish the current edit or import first");
                        let path:PathBuf=serde_json::from_value(req.args["path"].clone())?;
                        if path!=u.board.root{
                            u.board.checkpoint()?;
                            let mut b=crate::project::open(&path)?;
                            crate::project::remember(&b.root)?;
                            b.images.background(&b.storage);b.screen=u.board.screen;
                            *u=Workspace::new(b);area.queue_draw();
                        }
                        if let Some(win)=area.root().and_downcast::<gtk::Window>(){
                            win.set_title(Some(&format!("Refdesk — {}",u.board.root.file_name().unwrap_or_default().to_string_lossy())));win.present()
                        }
                        Ok(())
                    };
                    let _=req.reply.send(match run(){Ok(())=>json!({}),Err(e)=>json!({"error":e.to_string()})});
                    return glib::ControlFlow::Continue
                }
                if req.name=="board_view" && u.drag.is_none() {
                    views.submit(&u.board,req);
                    return glib::ControlFlow::Continue
                }
                let value = if req.name == "present" {
                    if let Some(win) = area.root().and_downcast::<gtk::Window>() {
                        win.present()
                    }
                    json!({})
                } else if u.editing.as_ref().is_some_and(|e|e.conflicts(&req.name,&req.args)) {
                    json!({"error":"User is typing in a note. Leave that note and camera unchanged, or retry after they finish."})
                } else if u.drag.is_some() {
                    json!({"error":"User is drawing or dragging; retry shortly"})
                } else {
                    if req.name=="board_focus"||req.args["fit"]==true {u.wheel=None;}
                    match bridge::handle(&mut u.board, &req.name, &req.args) {
                        Ok(v) => {
                            if matches!(req.name.as_str(), "board_edit" | "board_history") {
                                u.show(platform::keys("Shared edit   ·   Ctrl Z to undo"))
                            }
                            v
                        }
                        Err(e) => json!({"error":format!("{e:#}")}),
                    }
                };
                let _ = req.reply.send(value);
                if !matches!(req.name.as_str(), "board_read" | "board_view") { area.queue_draw() }
            }
            glib::ControlFlow::Continue
        });
        win.present();
        area.grab_focus();
    });
    app.run_with_args::<&str>(&[]);
    Ok(())
}
