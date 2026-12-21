//! Canvas interaction state: tools, drags, imports and what gets painted.
use super::*;

impl Workspace {
    pub(super) fn new(board: Board) -> Self {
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
    pub(super) fn show(&mut self, t: impl Into<String>) {
        self.toast = Some((Instant::now(), t.into()))
    }
    pub(super) fn report(&mut self, r: Result<()>) {
        if let Err(e) = r {
            self.show(e.to_string())
        }
    }
    pub(super) fn size(&self) -> f64 {
        if self.tool == Tool::Note {
            self.weight * 2. + 12.
        } else {
            self.weight
        }
    }
    pub(super) fn paint(&mut self, c: &cairo::Context, s: Pt) {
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
    pub(super) fn action(&mut self, a: Action) -> Result<()> {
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
    pub(super) fn zoom(&mut self, p: Pt, k: f64) {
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
    pub(super) fn handle(&self, p: Pt) -> Option<(usize, Handle)> {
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
    pub(super) fn press(&mut self, p: Pt, pan: bool, double: bool) -> Option<u64> {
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
    pub(super) fn motion(&mut self, p: Pt) {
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
    pub(super) fn release(&mut self, cancel: bool) -> Result<()> {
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
    pub(super) fn add(&mut self, paths: Vec<PathBuf>, p: Pt) -> Result<()> {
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
    pub(super) fn poll_import(&mut self) -> bool {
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
    pub(super) fn paste(&mut self, bytes: &[u8]) -> Result<()> {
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
    pub(super) fn export(&mut self, path: PathBuf) -> Result<()> {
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
