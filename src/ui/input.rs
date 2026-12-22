//! Keyboard, pointer, wheel and drop events.
use super::*;

pub(super) fn keys(area: &gtk::DrawingArea, state: &Shared, help: &gtk::MenuButton) {
    let help = help.clone();
    use gdk::Key as K;
    let ctl = gtk::EventControllerKey::new();
    let st = state.clone();
    let weak = area.downgrade();
    ctl.connect_modifiers(move |_, mods| {
        // Toggle snapping even when the pointer is stationary.
        let mut u = st.borrow_mut();
        if matches!(
            u.drag,
            Some(Drag::Move {
                handle: Handle::Body,
                ..
            })
        ) {
            let p = u.pointer;
            u.motion(p, platform::command(mods));
            weak.upgrade().unwrap().queue_draw();
        }
        glib::Propagation::Proceed
    });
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
            // The first Esc only leaves the crop and keeps the image selected.
            if u.cropping.take().is_none() {
                u.board.selection.clear();
            }
            area.queue_draw();
            return glib::Propagation::Stop;
        }
        if u.drag.is_some() {
            return glib::Propagation::Stop;
        }
        if ctrl && k == K::f {
            drop(u);
            navigator::open(&area, &st);
            return glib::Propagation::Stop;
        }
        if !ctrl
            && (k == K::Page_Up
                || k == K::Page_Down
                || (k == K::Left && mods.contains(gdk::ModifierType::ALT_MASK)))
        {
            if u.cropping.is_none() {
                if k == K::Left {
                    u.return_view();
                } else {
                    u.step_image(k == K::Page_Down);
                }
                area.queue_draw();
            }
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
                K::a => Some(SelectAll),
                K::d => Some(Duplicate),
                K::p => Some(Arrange(How::Tidy)),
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
                K::g if shift => Some(Gray),
                K::g => Some(Grid),
                K::c => Some(Crop),
                K::Return | K::KP_Enter if u.cropping.is_some() => Some(Crop),
                K::_1 | K::KP_1 => Some(Actual),
                K::p => Some(Pick(Tool::Pen)),
                K::e => Some(Pick(Tool::Eraser)),
                K::i => Some(Pick(Tool::Picker)),
                K::v => Some(Pick(Tool::Select)),
                K::h => Some(Pick(Tool::Pan)),
                K::a => Some(Pick(Tool::Arrow)),
                K::r => Some(Pick(Tool::BoxTool)),
                K::n => Some(Pick(Tool::Note)),
                K::f if shift => {
                    u.forget_view();
                    u.board.focus_selection();
                    u.dirty = Some(Instant::now());
                    None
                }
                K::f => Some(Fit),
                K::plus | K::equal => Some(Zoom(1.)),
                K::minus => Some(Zoom(-1.)),
                K::Delete | K::BackSpace => Some(Delete),
                K::t => Some(Rotate),
                K::m => Some(Mirror),
                K::bracketleft => Some(Back),
                K::bracketright => Some(Front),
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
/// Show the exact brush footprint without repainting the board on every hover.
fn eraser_cursor() -> gdk::Cursor {
    let center = ERASER_RADIUS as i32 + 2;
    let side = 2 * center + 1;
    let ring = image::RgbaImage::from_fn(side as u32, side as u32, |x, y| {
        let d = dist([x as f64, y as f64], [center as f64; 2]);
        let edge = (d - ERASER_RADIUS).abs();
        let white = ((1. - edge) * 255.) as u8;
        let alpha = ((2. - edge) * 255.) as u8;
        image::Rgba([white, white, white, alpha])
    });
    let texture = gdk::MemoryTexture::new(
        side,
        side,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(ring.into_raw()),
        side as usize * 4,
    );
    gdk::Cursor::from_texture(&texture, center, center, None)
}
pub(super) fn pointers(area: &gtk::DrawingArea, state: &Shared) {
    let eraser = eraser_cursor();
    let motion = gtk::EventControllerMotion::new();
    let st = state.clone();
    let weak = area.downgrade();
    motion.connect_motion(move |ctl, x, y| {
        let area = weak.upgrade().unwrap();
        let mut u = st.borrow_mut();
        let redraw = u.drag.is_some();
        u.motion([x, y], platform::command(ctl.current_event_state()));
        let cursor = if u.space || u.tool == Tool::Pan {
            "grab"
        } else if u.cropping.is_some() {
            match u.crop_edges([x, y]) {
                None => "default",
                Some([true, true, ..] | [_, _, true, true]) => "nwse-resize",
                Some([true, _, _, true] | [_, true, true, _]) => "nesw-resize",
                Some([true, ..] | [_, _, true, _]) => "ew-resize",
                Some([_, true, ..] | [.., true]) => "ns-resize",
                _ => "move",
            }
        } else if u.tool == Tool::Select {
            match u.handle([x, y]) {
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
        if u.tool == Tool::Eraser && !u.space {
            if area.cursor().as_ref() != Some(&eraser) {
                area.set_cursor(Some(&eraser));
            }
        } else if area.cursor().and_then(|c| c.name()).as_deref() != Some(cursor) {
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
        let add = ctl
            .current_event_state()
            .contains(gdk::ModifierType::SHIFT_MASK);
        let note = u.press(p, ctl.current_button() != 1, n == 2, add);
        drop(u);
        if let Some(note) = note {
            notes::begin(&area, &st, Some(note), [0.; 4])
        }
        area.queue_draw()
    });
    let weak = area.downgrade();
    let st = state.clone();
    click.connect_released(move |ctl, _, x, y| {
        let mut u = st.borrow_mut();
        u.motion([x, y], platform::command(ctl.current_event_state()));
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
    let weak = area.downgrade();
    click.connect_cancel(move |_, _| {
        let _ = st.borrow_mut().release(true);
        if let Some(area) = weak.upgrade() {
            area.queue_draw();
        }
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
        let Some(area) = weak.upgrade() else { return false };
        let paths = list.files().iter().filter_map(|f| f.path()).collect::<Vec<_>>();
        let result = match dropped_board(&paths) {
            Ok(Some(path)) => {
                if !notes::finish(&area, &st, false) {
                    return false;
                }
                switch_project(&area, &mut st.borrow_mut(), Open, path)
            }
            Ok(None) => st.borrow_mut().add(paths, [x, y]),
            Err(e) => Err(e),
        };
        let ok = result.is_ok();
        st.borrow_mut().report(result);
        area.queue_draw();
        ok
    });
    area.add_controller(dropper);
}

/// An explicit board is an open request, never an image to decode. Leave
/// ordinary folder traversal and large image batches to the import worker.
fn dropped_board(paths: &[PathBuf]) -> Result<Option<&std::path::Path>> {
    ensure!(!paths.is_empty(), "Drop a local board, image or folder");
    if paths.iter().any(|p| {
        p.extension().is_some_and(|s| s.eq_ignore_ascii_case("refdesk"))
            || p.ends_with("board.json")
    }) {
        ensure!(paths.len() == 1, "Drop one board on its own to open it");
        return Ok(Some(&paths[0]));
    }
    if let [path] = paths && path.is_dir() && path.join("board.json").is_file() {
        return Ok(Some(path));
    }
    Ok(None)
}

#[cfg(test)]
mod drop_tests {
    use super::*;

    #[test]
    fn board_drops_open_while_images_and_folders_import() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let folder = dir.path().to_owned();
        let image = folder.join("study.jpg");
        let board = folder.join("Study board.REFDESK");
        let manifest = folder.join("board.json");
        for path in [&board, &manifest] {
            assert_eq!(dropped_board(std::slice::from_ref(path))?, Some(path.as_path()));
        }
        assert!(dropped_board(&[image.clone(), folder.clone()])?.is_none());
        assert!(dropped_board(std::slice::from_ref(&folder))?.is_none());
        assert!(dropped_board(&[image, board.clone()]).is_err());
        assert!(dropped_board(&[board, manifest.clone()]).is_err());
        std::fs::write(manifest, "{}")?;
        assert_eq!(dropped_board(std::slice::from_ref(&folder))?, Some(folder.as_path()));
        Ok(())
    }
}
