//! A note is edited in place inside the canvas overlay. TextView provides IME,
//! selection, multiline paste and text undo; only the final edit goes to Board.
use super::*;

pub(super) struct Editor {
    pub id: Option<u64>,
    frame: gtk::ScrolledWindow,
    input: gtk::TextView,
    style: gtk::CssProvider,
    bounds: Rect,
    size: f64,
    color: String,
    manual_height: Option<f64>,
    original: String,
}
impl Editor {
    pub fn input(&self) -> gtk::TextView {
        self.input.clone()
    }
    fn text(&self) -> String {
        let buf = self.input.buffer();
        buf.text(&buf.start_iter(), &buf.end_iter(), true)
            .to_string()
    }
    fn operation(&self) -> Option<Op> {
        let text = self.text();
        if text.trim().is_empty() || text == self.original {
            return None;
        }
        let [x, y, w, _] = self.bounds;
        Some(match self.id {
            Some(id) => Op::Update {
                id,
                text: Some(text),
                width: None,
                height: None,
                size: None,
                color: None,
            },
            None => Op::Note {
                x,
                y,
                width: Some(w),
                height: self.manual_height,
                text,
                color: self.color.clone(),
                size: self.size,
            },
        })
    }
    fn position(&self, view: View, screen: Pt) -> gdk::Rectangle {
        let [x, y, w, h] = self.bounds;
        let [a, b] = view.screen([x, y], screen);
        let width = (w * view.zoom)
            .round()
            .clamp(54., (screen[0] - 16.).max(54.)) as i32;
        let content = self.input.measure(gtk::Orientation::Vertical, width).1 as f64;
        let height = (h * view.zoom)
            .ceil()
            .max(content)
            .clamp(36., (screen[1] - 16.).max(36.));
        let left = a.clamp(8., (screen[0] - width as f64 - 8.).max(8.));
        let top = b.clamp(8., (screen[1] - height - 8.).max(8.));
        gdk::Rectangle::new(
            left.round() as i32,
            top.round() as i32,
            width,
            height as i32,
        )
    }
    // Keep drafts local. Other agents can still add or modify unrelated notes.
    pub fn conflicts(&self, name: &str, args: &serde_json::Value) -> bool {
        match name {
            "board_focus" | "board_history" => true,
            "board_edit" => {
                args["fit"] == true
                    || self.id.is_some_and(|id| {
                        args["ops"].as_array().is_some_and(|ops| {
                            ops.iter().any(|o| {
                                o["id"].as_u64() == Some(id)
                                    || o["ids"].as_array().is_some_and(|ids| {
                                        ids.iter().any(|v| v.as_u64() == Some(id))
                                    })
                            })
                        })
                    })
            }
            _ => false,
        }
    }
}

pub(super) fn overlay(area: &gtk::DrawingArea, state: &Shared) -> gtk::Overlay {
    let layer = gtk::Overlay::new();
    layer.set_child(Some(area));
    let weak = Rc::downgrade(state);
    layer.connect_get_child_position(move |layer, _| {
        let state = weak.upgrade()?;
        let u = state.try_borrow().ok()?;
        let e = u.editing.as_ref()?;
        Some(e.position(
            u.board.doc.view,
            [layer.width() as f64, layer.height() as f64],
        ))
    });
    layer
}

pub(super) fn begin(area: &gtk::DrawingArea, state: &Shared, id: Option<u64>, rect: Rect) {
    let overlay = area.parent().unwrap().downcast::<gtk::Overlay>().unwrap();
    let (bounds, color, size, manual_height, original, z) = {
        let mut u = state.borrow_mut();
        let z = u.board.doc.view.zoom;
        u.tool = Tool::Select;
        u.board.selection.clear();
        if let Some(id) = id {
            let Ok(n) = u.board.index(id) else { return };
            let i = &u.board.doc.items[n];
            let Shape::Note { text, min_height } = &i.shape else {
                return;
            };
            (
                i.bounds,
                i.color.clone(),
                i.size,
                *min_height,
                text.clone(),
                z,
            )
        } else {
            let size = ((12. + u.weight * 2.) / z).clamp(1., 300.);
            let [x, y, w, h] = rect;
            let width = if w * z >= 8. {
                w.max(3.5 * size)
            } else {
                15. * size
            };
            let manual = (h * z >= 8.).then_some(h);
            (
                [x, y, width, h.max(size * 3.)],
                COLORS[u.color].to_string(),
                size,
                manual,
                String::new(),
                z,
            )
        }
    };
    let font = (z * size).clamp(9., 120.);
    let pad = font.round() as i32;
    let vpad = (font * 0.8).round() as i32;
    let input = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .left_margin(pad)
        .right_margin(pad)
        .top_margin(vpad)
        .bottom_margin(vpad)
        .pixels_inside_wrap((0.12 * font).round() as i32)
        .accepts_tab(false)
        .build();
    input.add_css_class("refdesk-editor");
    input.set_tooltip_text(Some(&platform::keys(
        "Ctrl+Enter to save  ·  Esc to cancel",
    )));
    let buf = input.buffer();
    buf.set_enable_undo(false);
    buf.set_text(&original);
    buf.set_enable_undo(true);
    buf.place_cursor(&buf.end_iter());
    let frame = gtk::ScrolledWindow::builder()
        .child(&input)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .build();
    frame.add_css_class("refdesk-card");
    frame.set_overflow(gtk::Overflow::Hidden);
    let ink = render::note_ink(&color);
    let style = gtk::CssProvider::new();
    style.load_from_data(&format!(".refdesk-card {{background:{color}; border-radius:6px; outline:2px solid {CORAL}; outline-offset:3px;}}\n.refdesk-editor, .refdesk-editor text {{background:transparent; color:{ink}; caret-color:{ink}; font: {font}px Sans; padding:0; border:0;}}\n.refdesk-editor text selection {{background:#395ea0;color:white;}}"));
    gtk::style_context_add_provider_for_display(
        &area.display(),
        &style,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
    );
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = area.downgrade();
    let st = Rc::downgrade(state);
    keys.connect_key_pressed(move |_, key, _, mods| {
        use gdk::Key as K;
        let cancel = key == K::Escape;
        let commit = matches!(key, K::Return | K::KP_Enter) && platform::command(mods);
        if !cancel && !commit {
            return glib::Propagation::Proceed;
        }
        if let (Some(area), Some(st)) = (weak.upgrade(), st.upgrade()) {
            finish(&area, &st, cancel);
        }
        glib::Propagation::Stop
    });
    input.add_controller(keys);
    let weak = overlay.downgrade();
    buf.connect_changed(move |_| {
        if let Some(layer) = weak.upgrade() {
            layer.queue_allocate()
        }
    });
    state.borrow_mut().editing = Some(Editor {
        id,
        frame: frame.clone(),
        input: input.clone(),
        style,
        bounds,
        size,
        color,
        manual_height,
        original,
    });
    overlay.add_overlay(&frame);
    overlay.set_clip_overlay(&frame, true);
    area.queue_draw();
    input.grab_focus();
}

pub(super) fn finish(area: &gtk::DrawingArea, state: &Shared, cancel: bool) -> bool {
    let mut u = state.borrow_mut();
    let Some(e) = u.editing.take() else {
        return true;
    };
    let mut selected = e.id;
    if !cancel {
        if let Some(op) = e.operation() {
            match u.board.edit(vec![op]) {
                Ok(ids) => selected = Some(ids[0]),
                Err(err) => {
                    u.show(err.to_string());
                    u.editing = Some(e);
                    drop(u);
                    area.queue_draw();
                    return false;
                }
            }
        }
    }
    u.board.selection = selected.into_iter().collect();
    drop(u);
    let layer = area.parent().unwrap().downcast::<gtk::Overlay>().unwrap();
    layer.remove_overlay(&e.frame);
    gtk::style_context_remove_provider_for_display(&area.display(), &e.style);
    area.grab_focus();
    area.queue_draw();
    true
}
