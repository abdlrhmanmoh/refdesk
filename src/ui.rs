use crate::{arrange::How, board::*, bridge, platform, render};
#[cfg(test)]
mod bench;
mod controls;
mod dialogs;
mod icons;
mod input;
mod snap;
mod welcome;
mod workspace;
use Action::*;
use anyhow::{Result, ensure};
use controls::*;
use dialogs::*;
use gtk::{gdk, gio, glib, prelude::*};
use input::*;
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
/// Radius in logical screen pixels at every zoom level.
const ERASER_RADIUS: f64 = 7.;
enum Drag {
    Pan(View, Pt),
    Move {
        items: Vec<usize>,
        handle: Handle,
        guides: snap::Guides,
        from: Pt,
        /// Pressed inside a larger selection: without a drag, select just this.
        click: Option<u64>,
    },
    Marquee {
        from: Pt,
        base: Vec<u64>,
    },
    /// Which of left, top, right and bottom move; none of them moves the frame.
    Crop {
        edges: [bool; 4],
        from: Pt,
        keep: Rect,
    },
    Note(Pt),
    Draw(Pt),
    Erase(Pt),
}
/// Crop in progress, in board coordinates. The document changes on finish.
struct Cropping {
    id: u64,
    full: Rect,
    keep: Rect,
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
    _project_lock: Option<std::fs::File>,
    pointer: Pt,
    hidden: bool,
    grid: bool,
    gray: bool,
    cropping: Option<Cropping>,
    tool: Tool,
    after_pick: Tool,
    color: String,
    weight: f64,
    space: bool,
    drag: Option<Drag>,
    editing: Option<notes::Editor>,
    batch: Option<crate::project::Batch>,
    before: std::sync::Arc<Vec<Item>>,
    toast: Option<(Instant, String)>,
    saving: bool,
    save_error: Option<String>,
    dirty: Option<Instant>,
}
type Shared = Rc<RefCell<Workspace>>;

#[cfg(test)]
mod preview;
#[cfg(test)]
mod tests;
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
    let board = if let Some(path) = project {
        let b = crate::project::Session::open(&path, false)?;
        crate::project::remember(&b.board.root)?;
        b
    } else {
        crate::project::resume()?
    };
    let state = Rc::new(RefCell::new(Workspace::start(board)?));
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
            if let Err(e) = u.release(false).and_then(|_| u.checkpoint()) {
                u.show(format!("Save failed: {e}"));
                if let Some(a) = weak.upgrade() { a.queue_draw() }
                return glib::Propagation::Stop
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
            if u.board.images.pump() | u.poll_import() | u.poll_saves() { area.queue_draw() }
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
                u.board.idle();
                idle=Instant::now()
            }
            if let Ok(req) = rx.try_recv() {
                if req.name=="open_project" {
                    let mut run=||->Result<()>{
                        ensure!(u.batch.is_none() && u.drag.is_none() && u.editing.is_none(),"Finish the current edit or import first");
                        let path:PathBuf=serde_json::from_value(req.args["path"].clone())?;
                        if crate::project::root(&path)? != u.board.root {
                            u.checkpoint()?;
                            let mut next = Workspace::start(crate::project::Session::open(&path, false)?)?;
                            crate::project::remember(&next.board.root)?;
                            next.board.screen = u.board.screen;
                            *u = next;
                            area.queue_draw();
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
                } else if u.cropping.is_some() && req.name != "board_read" {
                    json!({"error":"User is cropping an image; retry shortly"})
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
                if !matches!(req.name.as_str(), "board_read" | "board_view") { area.queue_draw() }
                req.respond(&u.board, value);
            }
            glib::ControlFlow::Continue
        });
        win.present();
        area.grab_focus();
    });
    app.run_with_args::<&str>(&[]);
    Ok(())
}
