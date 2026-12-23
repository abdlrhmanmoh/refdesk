//! Canvas interaction state: tools, drags, imports and what gets painted.
use super::*;
use anyhow::Context as _;
use std::collections::HashSet;

impl Workspace {
    pub(super) fn start(session: crate::project::Session) -> Result<Self> {
        let mut board = session.board;
        board.background_saves()?;
        board.images.background(&board.storage);
        let mut workspace = Self::new(board);
        workspace._project_lock = Some(session.lock);
        Ok(workspace)
    }
    pub(super) fn new(board: Board) -> Self {
        Self {
            board,
            _project_lock: None,
            pointer: [0.; 2],
            hidden: false,
            grid: false,
            gray: false,
            cropping: None,
            overview: None,
            layers: Default::default(),
            gpu: false,
            gpu_available: false,
            scale: 1.,
            navigation: Default::default(),
            wheel: None,
            tool: Tool::Select,
            after_pick: Tool::Pen,
            color: CORAL.into(),
            weight: 3.,
            space: false,
            drag: None,
            editing: None,
            batch: None,
            before: Default::default(),
            toast: None,
            saving: false,
            save_error: None,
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
    fn unsaved(&mut self, error: &anyhow::Error) {
        self.toast = None;
        self.saving = false;
        self.save_error = Some(format!("Not saved: {error:#}  ·  Retry or use Save As"));
    }
    pub(super) fn poll_saves(&mut self) -> bool {
        let mut redraw = false;
        while let Some(result) = self.board.poll_save() {
            match result {
                Ok(manual) => {
                    redraw |= self.save_error.take().is_some();
                    self.saving |= manual;
                    if self.saving && !self.board.save_pending() {
                        self.saving = false;
                        self.show("Board saved");
                        redraw = true;
                    }
                }
                Err(e) => {
                    self.unsaved(&e);
                    redraw = true;
                }
            }
        }
        redraw
    }
    pub(super) fn checkpoint(&mut self) -> Result<()> {
        self.board.checkpoint().inspect_err(|e| self.unsaved(e))?;
        self.save_error = None;
        self.saving = false;
        self.dirty = None;
        Ok(())
    }
    /// A failed write to the old project must not prevent rescuing a copy.
    pub(super) fn before_save_as(&mut self) {
        self.saving = false;
        if let Err(e) = self.board.flush_saves() {
            self.unsaved(&e);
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
        let overlays = render::Overlays {
            grid: self.grid && !self.hidden,
            selection: !self.hidden && self.cropping.is_none(),
            scale: self.scale,
        };
        let pan =
            matches!(self.drag, Some(Drag::Pan(..))) && !overlays.grid && self.cropping.is_none();
        if !pan || !render::Overview::pan(&mut self.overview, c, b, s, overlays) {
            self.overview = None;
            render::canvas(c, b, s, v, overlays);
        }
        if let Some(k) = &self.cropping {
            render::cropping(c, b, s, v, overlays, k.id, k.keep);
        }
        b.images.finish_frame();
        if let Some(Drag::Move { ref guides, .. }) = self.drag {
            for &[a, b] in guides.iter().flatten() {
                render::guide(c, v.screen(a, s), v.screen(b, s));
            }
        }
        if let Some(Drag::Marquee { from, .. }) = self.drag {
            render::marquee(c, v.screen(from, s), self.pointer);
        }
        if self.blank() {
            welcome::draw(c, s);
        }
        if let Some(Drag::Note(origin)) = self.drag {
            let [x, y] = v.screen(origin, s);
            let [a, d] = self.pointer;
            if (a - x).abs() + (d - y).abs() > 6. {
                c.rectangle(x, y, a - x, d - y);
                render::ink(c, &self.color);
                c.set_line_width(2.);
                let _ = c.stroke();
            }
        }
        if let Some(message) = self.message() {
            render::notice(c, s[0], message);
        }
    }
    fn blank(&self) -> bool {
        !self.hidden
            && self.board.doc.items.is_empty()
            && self.editing.is_none()
            && matches!(self.tool, Tool::Select | Tool::Pan)
    }
    fn message(&self) -> Option<&str> {
        let toast = self.toast.as_ref().map(|(_, message)| message.as_str());
        toast
            .or(self.saving.then_some("Saving…"))
            .or(self.save_error.as_deref())
    }
    /// The same picture as `paint`, for GTK's GPU renderers. False, with nothing
    /// drawn, if this board needs Cairo.
    pub(super) fn paint_gpu(&mut self, snap: &gtk::Snapshot, s: Pt, origin: Pt) -> bool {
        use gtk::graphene::Rect as Bounds;
        use render::gpu;
        let last = [self.board.doc.items.len().saturating_sub(1)];
        let busy = match &self.drag {
            Some(Drag::Move { items, .. }) => &items[..],
            Some(Drag::Draw(_)) => &last,
            _ => &[],
        };
        let frame = gpu::Frame {
            overlays: render::Overlays {
                grid: self.grid && !self.hidden,
                selection: !self.hidden && self.cropping.is_none(),
                scale: self.scale,
            },
            origin,
            busy,
        };
        let b = &mut self.board;
        b.screen = s;
        b.images.gpu = true;
        self.overview = None;
        if !gpu::canvas(snap, &mut self.layers, b, s, &frame) {
            return false;
        }
        let v = b.doc.view;
        if let Some(k) = &self.cropping {
            gpu::cropping(snap, b, s, self.scale, k.id, k.keep);
        }
        b.images.finish_frame();
        if let Some(Drag::Move { ref guides, .. }) = self.drag {
            for &[a, b] in guides.iter().flatten() {
                let ([x, y], [r, e]) = (v.screen(a, s), v.screen(b, s));
                let (l, t) = (x.min(r) - 9., y.min(e) - 9.);
                let (w, h) = ((x - r).abs() + 18., (y - e).abs() + 18.);
                let c = snap.append_cairo(&Bounds::new(l as f32, t as f32, w as f32, h as f32));
                render::guide(&c, [x, y], [r, e]);
            }
        }
        if let Some(Drag::Marquee { from, .. }) = self.drag {
            gpu::marquee(snap, v.screen(from, s), self.pointer);
        }
        if self.blank() {
            welcome::draw(
                &snap.append_cairo(&Bounds::new(0., 0., s[0] as f32, s[1] as f32)),
                s,
            );
        }
        if let Some(Drag::Note(origin)) = self.drag {
            let [x, y] = v.screen(origin, s);
            let [a, d] = self.pointer;
            if (a - x).abs() + (d - y).abs() > 6. {
                let r = [a.min(x), d.min(y), (a - x).abs(), (d - y).abs()];
                gpu::outline(snap, r, 2., &self.color);
            }
        }
        if let Some(message) = self.message() {
            let c = snap.append_cairo(&Bounds::new(0., 0., s[0] as f32, 64.));
            render::notice(&c, s[0], message);
        }
        true
    }
    pub(super) fn action(&mut self, a: Action) -> Result<()> {
        self.wheel = None;
        self.navigation.first_click = None;
        // View changes are fine while cropping; anything else abandons the crop.
        if !matches!(a, Zoom(_) | Actual | Fit | Grid | Gray | Gpu | Crop) {
            self.cropping = None;
        }
        let b = &mut self.board;
        match a {
            Pick(t) => {
                if t == Tool::Picker && self.tool != Tool::Picker {
                    self.after_pick = match self.tool {
                        Tool::Arrow | Tool::BoxTool | Tool::Note => self.tool,
                        _ => Tool::Pen,
                    };
                }
                self.tool = t;
                b.selection.clear()
            }
            Undo | Redo => b.history(a == Redo)?,
            Fit => {
                b.focus(None)?;
                self.forget_view();
                self.dirty = Some(Instant::now());
            }
            Zoom(k) => {
                let center = b.screen.map(|n| n / 2.);
                self.zoom(center, k)
            }
            Color(i) => self.color = COLORS[i].into(),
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
            Gray => self.gray = !self.gray,
            Gpu => {
                self.gpu = !self.gpu;
                self.layers = Default::default();
                crate::settings::save(crate::settings::Settings { gpu: self.gpu })?;
            }
            Crop if self.cropping.is_some() => self.finish_crop()?,
            Crop => {
                let id = b.selected().context("Select one image to crop")?;
                let i = &b.doc.items[b.index(id)?];
                let full = i.full().context("Select one image to crop")?;
                let keep = i.bounds;
                self.tool = Tool::Select;
                self.cropping = Some(Cropping { id, full, keep });
            }
            SelectAll => {
                self.tool = Tool::Select;
                b.selection = b.doc.items.iter().map(|i| i.id).collect();
            }
            Duplicate => b.duplicate(24. / b.doc.view.zoom)?,
            Arrange(how) => {
                ensure!(b.selection.len() > 1, "Select two or more items first");
                let ids = b.selection.clone();
                b.edit(vec![Op::Arrange { ids, how }])?;
            }
            Rotate | Mirror | Front | Back | Delete => {
                let mut chosen = b.chosen();
                if matches!(a, Rotate | Mirror) {
                    chosen.retain(|&n| matches!(b.doc.items[n].shape, Shape::Image { .. }));
                    ensure!(!chosen.is_empty(), "Select an image first");
                }
                // Going back one by one would reverse the group.
                if a == Back {
                    chosen.reverse();
                }
                if chosen.is_empty() {
                    return Ok(());
                }
                let ops = chosen.into_iter().map(|n| {
                    let id = b.doc.items[n].id;
                    match a {
                        Rotate => Op::Rotate { id },
                        Mirror => Op::Mirror { id },
                        Front => Op::Front { id },
                        Back => Op::Back { id },
                        _ => Op::Delete { id },
                    }
                });
                let ops = ops.collect();
                b.edit(ops)?;
            }
            Save => {
                b.request_save()?;
                self.dirty = None;
                self.toast = None;
                self.saving = true;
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
    fn finish_crop(&mut self) -> Result<()> {
        let Some(k) = self.cropping.take() else {
            return Ok(());
        };
        let b = &mut self.board;
        if b.doc.items[b.index(k.id)?].bounds != k.keep {
            b.edit(vec![Op::Crop {
                id: k.id,
                bounds: Some(k.keep),
            }])?;
        }
        Ok(())
    }
    pub(super) fn handle(&self, p: Pt) -> Option<Handle> {
        if self.hidden || self.cropping.is_some() || self.board.selection.is_empty() {
            return None;
        }
        let b = &self.board;
        let chosen = b.chosen();
        let [l, t, w, h] = bounds(chosen.iter().map(|&n| b.doc.items[n].bounds))?;
        let single = match chosen[..] {
            [n] => Some(&b.doc.items[n].shape),
            _ => None,
        };
        let screen = |x, y| b.doc.view.screen([x, y], b.screen);
        let [a, d] = screen(l + w, t + h);
        let radius = if matches!(single, Some(Shape::Image { .. })) {
            (w.min(h) * b.doc.view.zoom * 0.18).clamp(5., 11.)
        } else {
            11.
        };
        if dist([a + 4., d + 4.], p) < radius {
            return Some(Handle::Corner);
        }
        if matches!(single, Some(Shape::Note { .. })) {
            if dist([a + 4., screen(l, t + h / 2.)[1]], p) < 11. {
                return Some(Handle::Width);
            }
            if dist([screen(l + w / 2., t)[0], d + 4.], p) < 11. {
                return Some(Handle::Height);
            }
        }
        None
    }
    pub(super) fn item_at(&self, p: Pt) -> Option<usize> {
        let b = &self.board;
        let v = b.doc.view;
        let q = v.world(p, b.screen);
        b.doc.items.iter().rposition(|i| i.hit(q, 5. / v.zoom))
    }
    /// Edges of the crop frame under the pointer, or None outside it.
    pub(super) fn crop_edges(&self, p: Pt) -> Option<[bool; 4]> {
        let k = self.cropping.as_ref()?;
        let v = self.board.doc.view;
        let [x, y] = v.world(p, self.board.screen);
        let near = 10. / v.zoom;
        let [l, t, w, h] = k.keep;
        inside(k.keep, [x, y], near).then(|| {
            let side = |p: f64, a: f64, len: f64| {
                let (near_a, near_b) = ((p - a).abs(), (p - a - len).abs());
                (
                    near_a <= near && near_a <= near_b,
                    near_b <= near && near_b < near_a,
                )
            };
            let ((left, right), (top, bottom)) = (side(x, l, w), side(y, t, h));
            [left, top, right, bottom]
        })
    }
    /// Returns a note to edit when one was double-clicked.
    pub(super) fn press(&mut self, p: Pt, pan: bool, double: bool, add: bool) -> Option<u64> {
        self.wheel = None;
        let v = self.board.doc.view;
        let q = v.world(p, self.board.screen);
        let [x, y] = q;
        if !double {
            self.navigation.first_click = None;
        }
        if pan || self.space || self.tool == Tool::Pan {
            self.drag = Some(Drag::Pan(v, p));
            return None;
        }
        if let Some(k) = &self.cropping {
            let keep = k.keep;
            match self.crop_edges(p) {
                Some(edges) => {
                    self.drag = Some(Drag::Crop {
                        edges,
                        from: q,
                        keep,
                    })
                }
                None => {
                    let r = self.finish_crop();
                    self.report(r)
                }
            }
            return None;
        }
        if self.tool == Tool::Note {
            self.pointer = p;
            self.drag = Some(Drag::Note(q));
            return None;
        }
        if self.tool == Tool::Select {
            return self.pick(p, q, double, add);
        }
        if self.tool == Tool::Picker {
            match render::sample(&mut self.board, p) {
                Ok(color) => {
                    self.show(format!("Picked {color}"));
                    self.color = color;
                    self.tool = self.after_pick;
                }
                Err(e) => self.show(e.to_string()),
            }
            return None;
        }
        let b = &mut self.board;
        self.before = b.doc.items.clone();
        b.selection.clear();
        if self.tool == Tool::Eraser {
            self.drag = Some(Drag::Erase(q));
            self.motion(p, false);
            return None;
        }
        let id = b.alloc();
        let shape = match self.tool {
            Tool::Pen => Shape::Stroke { points: vec![q] },
            Tool::Arrow => Shape::Arrow { points: [q, q] },
            Tool::BoxTool => Shape::Rect,
            _ => unreachable!("only drawing tools create marks"),
        };
        b.doc.items_mut().push(Item {
            id,
            bounds: [x, y, 0., 0.],
            shape,
            color: self.color.clone(),
            size: (self.weight / v.zoom).clamp(0.05, 1000.),
        });
        self.drag = Some(Drag::Draw(q));
        None
    }
    fn pick(&mut self, p: Pt, q: Pt, double: bool, add: bool) -> Option<u64> {
        let handle = self.handle(p);
        let hit = self.item_at(p);
        let b = &mut self.board;
        let mut click = None;
        if handle.is_none() {
            let Some(n) = hit else {
                if !add {
                    b.selection.clear();
                }
                let base = b.selection.clone();
                self.pointer = p;
                self.drag = Some(Drag::Marquee { from: q, base });
                return None;
            };
            let id = b.doc.items[n].id;
            let already = b.selection.contains(&id);
            if add {
                if already {
                    b.selection.retain(|&i| i != id)
                } else {
                    b.selection.push(id)
                }
                return None;
            }
            match b.doc.items[n].shape {
                Shape::Image { .. } if double => {
                    self.toggle_image(id);
                    return None;
                }
                Shape::Image { .. } => self.navigation.remember_click(id, &b.selection),
                Shape::Note { .. } if double => return Some(id),
                _ => {}
            }
            if !already {
                b.selection = vec![id];
            } else if b.selection.len() > 1 {
                click = Some(id);
            }
        }
        self.before = b.doc.items.clone();
        self.pointer = p;
        self.drag = Some(Drag::Move {
            items: b.chosen(),
            guides: [None; 2],
            handle: handle.unwrap_or(Handle::Body),
            from: q,
            click,
        });
        None
    }
    pub(super) fn motion(&mut self, p: Pt, free: bool) {
        self.pointer = p;
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        self.follow(&mut drag, p, free);
        self.drag = Some(drag);
    }
    fn follow(&mut self, drag: &mut Drag, p: Pt, free: bool) {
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
            Drag::Crop { edges, from, keep } => {
                let Some(k) = &mut self.cropping else { return };
                let (dx, dy) = (x - from[0], y - from[1]);
                let [fl, ft, fw, fh] = k.full;
                let [l, t, w, h] = keep;
                if !edges.contains(&true) {
                    k.keep = [
                        (l + dx).min(fl + fw - w).max(fl),
                        (t + dy).min(ft + fh - h).max(ft),
                        w,
                        h,
                    ];
                    return;
                }
                let least = 8. / v.zoom;
                let (mut r, mut e) = (l + w, t + h);
                let (mut l, mut t) = (l, t);
                if edges[0] {
                    l = (l + dx).min(r - least).max(fl)
                }
                if edges[1] {
                    t = (t + dy).min(e - least).max(ft)
                }
                if edges[2] {
                    r = (r + dx).max(l + least).min(fl + fw)
                }
                if edges[3] {
                    e = (e + dy).max(t + least).min(ft + fh)
                }
                k.keep = [l, t, r - l, e - t]
            }
            Drag::Marquee { from, ref base } => {
                let area = [
                    from[0].min(x),
                    from[1].min(y),
                    (x - from[0]).abs(),
                    (y - from[1]).abs(),
                ];
                let had: HashSet<u64> = base.iter().copied().collect();
                b.selection = base.clone();
                b.selection.extend(
                    b.doc
                        .items
                        .iter()
                        .filter(|i| !had.contains(&i.id) && i.touches(area))
                        .map(|i| i.id),
                );
            }
            Drag::Move {
                ref items,
                ref mut guides,
                handle,
                from,
                ..
            } => {
                let before = &self.before;
                // GTK sends a final motion on release. Don't copy the whole board
                // for a stationary click, including the first half of a double-click.
                if q == from && std::sync::Arc::ptr_eq(before, &b.doc.items) {
                    return;
                }
                if let ([n], true) = (
                    &items[..],
                    matches!(handle, Handle::Width | Handle::Height | Handle::Corner),
                ) && matches!(before[*n].shape, Shape::Note { .. })
                {
                    let mut i = before[*n].clone();
                    let [_, _, w, h] = i.bounds;
                    let width =
                        (handle != Handle::Height).then_some((w + x - from[0]).max(i.size * 3.5));
                    let height = (handle != Handle::Width).then_some((h + y - from[1]).max(0.));
                    if i.reflow(width, height).is_ok() {
                        b.doc.items_mut()[*n] = i
                    }
                    return;
                }
                let Some([l, t, w, h]) = bounds(items.iter().map(|&n| before[n].bounds)) else {
                    return;
                };
                let (dx, dy) = (x - from[0], y - from[1]);
                *guides = [None; 2];
                let (k, dx, dy) = if handle == Handle::Body {
                    // Always measure from the press, never from the last snapped position.
                    let mut shift = [0.; 2];
                    if !free && !self.hidden && dist(q, from) * v.zoom >= 3. {
                        (shift, *guides) = snap::align(b, items, [l + dx, t + dy, w, h]);
                    }
                    (1., dx + shift[0], dy + shift[1])
                } else {
                    let k = 1. + (dx * w + dy * h) / (w * w + h * h).max(1e-6);
                    (k.clamp(0.02, 100.), 0., 0.)
                };
                let moved: Vec<Item> = items
                    .iter()
                    .map(|&n| {
                        let mut i = before[n].clone();
                        let [ix, iy, ..] = i.bounds;
                        if handle == Handle::Body {
                            i.transform(ix + dx, iy + dy, 1.);
                        } else {
                            i.transform(l + (ix - l) * k, t + (iy - t) * k, k);
                        }
                        i
                    })
                    .collect();
                // All or nothing, so a group never comes apart at the limits.
                if moved.iter().all(|i| i.valid().is_ok()) {
                    let current = b.doc.items_mut();
                    for (&n, i) in items.iter().zip(moved) {
                        current[n] = i
                    }
                } else {
                    *guides = [None; 2];
                }
            }
            Drag::Erase(ref mut last) => {
                let radius = ERASER_RADIUS / v.zoom;
                b.doc.items_mut().retain(|i| !i.erased_by(*last, q, radius));
                *last = q;
            }
            Drag::Draw(a) => {
                let i = b.doc.items_mut().last_mut().unwrap();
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
        match &d {
            Drag::Note(_) => return Ok(()),
            Drag::Marquee { base, .. } => {
                if cancel {
                    b.selection = base.clone()
                }
                return Ok(());
            }
            Drag::Crop { keep, .. } => {
                if let (true, Some(k)) = (cancel, &mut self.cropping) {
                    k.keep = *keep
                }
                return Ok(());
            }
            _ => {}
        }
        if let Drag::Pan(old, _) = d {
            self.overview = None;
            if cancel {
                b.doc.view = old
            }
            return b.save();
        }
        let prev = std::mem::take(&mut self.before);
        if cancel {
            self.navigation.first_click = None;
        }
        if let Drag::Move { items, click, .. } = &d
            && (cancel
                || items
                    .iter()
                    .all(|&n| prev[n].bounds == b.doc.items[n].bounds))
        {
            b.doc.items = prev;
            if let (false, Some(id)) = (cancel, click) {
                b.selection = vec![*id]
            }
            return Ok(());
        }
        if cancel {
            b.doc.items = prev;
            return Ok(());
        }
        if matches!(d, Drag::Erase(_)) && prev.len() == b.doc.items.len() {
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
        self.navigation.first_click = None;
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
                    if n > 1 {
                        // Batch::finish fitted the imported board.
                        self.wheel = None;
                        self.forget_view();
                    }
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
        b.doc.items_mut().push(i);
        b.commit(prev)?;
        b.selection = vec![id];
        self.tool = Tool::Select;
        Ok(())
    }
    pub(super) fn export(&mut self, path: PathBuf) -> Result<()> {
        let bytes = render::export(&mut self.board)?;
        std::fs::write(path, bytes)?;
        self.show("PNG exported");
        Ok(())
    }
}
