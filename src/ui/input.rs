//! Keyboard, pointer, wheel and drop events.
use super::*;

pub(super) fn keys(area: &gtk::DrawingArea, state: &Shared, help: &gtk::MenuButton) {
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
pub(super) fn pointers(area: &gtk::DrawingArea, state: &Shared) {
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
