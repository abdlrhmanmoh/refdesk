use super::*;
use gtk::gsk;

fn settle() {
    let ctx = glib::MainContext::default();
    for _ in 0..40 {
        while ctx.pending() {
            ctx.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "Requires a GTK display; renders only the bundled camera study"]
fn studio() {
    gtk::init().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let b = Board::open(temp.path().join("Workspace")).unwrap();
    let state = Rc::new(RefCell::new(Workspace::new(b)));
    let win = gtk::Window::builder()
        .default_width(1280)
        .default_height(800)
        .build();
    let area = gtk::DrawingArea::builder()
        .focusable(true)
        .width_request(500)
        .height_request(450)
        .build();
    let st = state.clone();
    area.set_draw_func(move |_, c, w, h| st.borrow_mut().paint(c, [w as f64, h as f64]));
    let mut controls = Controls::attach(&win, &area, &state);
    pointers(&area, &state);
    keys(&area, &state, &controls.help);
    win.present();
    area.grab_focus();
    settle();
    let renderer = gsk::CairoRenderer::new();
    renderer.realize(win.surface().as_ref()).unwrap();
    let snapshot = |file: &str, controls: &mut Controls| {
        controls.sync(&state.borrow());
        area.queue_draw();
        settle();
        let paint = gtk::WidgetPaintable::new(Some(&win));
        let snap = gtk::Snapshot::new();
        paint.snapshot(&snap, win.width() as f64, win.height() as f64);
        let node = snap.to_node().unwrap();
        renderer
            .render_texture(&node, None)
            .save_to_png(file)
            .unwrap();
    };
    snapshot("target/empty.png", &mut controls);
    {
        let mut u = state.borrow_mut();
        *u = Workspace::new(Board::open(temp.path().join("Camera study")).unwrap());
        u.board.screen = [area.width() as f64, area.height() as f64];
        let mut args: serde_json::Value =
            serde_json::from_str(include_str!("../../examples/study.json")).unwrap();
        args["ops"][0]["path"] =
            json!(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/camera.png"));
        bridge::handle(&mut u.board, "board_edit", &args).unwrap();
        u.board.focus(None).unwrap();
    }
    snapshot("preview.png", &mut controls);
    state.borrow_mut().action(Pick(Tool::Pen)).unwrap();
    snapshot("target/pencil.png", &mut controls);
    for _ in 0..4 {
        win.set_default_size(500, 450);
        settle();
        controls.sync(&state.borrow());
    }
    snapshot("target/compact.png", &mut controls);
    renderer.unrealize();
    win.close();
}
