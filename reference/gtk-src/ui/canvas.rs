//! The board widget. It draws with the GPU when GTK has one to offer and the
//! setting is on; otherwise it is an ordinary DrawingArea painted by Cairo.
use super::*;
use gtk::{graphene, subclass::prelude::*};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Canvas {
        pub(in crate::ui) state: RefCell<std::rc::Weak<RefCell<Workspace>>>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "RefdeskCanvas";
        type Type = super::Canvas;
        type ParentType = gtk::DrawingArea;
    }
    impl ObjectImpl for Canvas {}
    impl DrawingAreaImpl for Canvas {}
    impl WidgetImpl for Canvas {
        fn snapshot(&self, snap: &gtk::Snapshot) {
            let area = self.obj();
            let size = [area.width() as f64, area.height() as f64];
            if let Some(state) = self.state.borrow().upgrade() {
                let mut u = state.borrow_mut();
                let (scale, origin) = placement(area.upcast_ref());
                u.scale = scale;
                u.gpu_available = accelerated(area.upcast_ref());
                if u.gpu && u.gpu_available && u.paint_gpu(snap, size, origin) {
                    return;
                }
                u.board.images.gpu = false;
            }
            self.parent_snapshot(snap)
        }
    }
}
glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>)
        @extends gtk::DrawingArea, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// GTK falls back to its Cairo renderer without a usable driver.
fn accelerated(area: &gtk::Widget) -> bool {
    area.native()
        .and_then(|n| n.renderer())
        .is_some_and(|r| r.type_().name() != "GskCairoRenderer")
}
/// Device pixels per logical pixel, and where the canvas starts in the window.
fn placement(area: &gtk::Widget) -> (f64, Pt) {
    let Some(native) = area.native() else {
        return (area.scale_factor() as f64, [0.; 2]);
    };
    // GTK 4.12 added fractional scales; scale_factor rounds them up.
    let scale = native
        .surface()
        .filter(|s| s.find_property("scale").is_some())
        .map_or(area.scale_factor() as f64, |s| s.property("scale"));
    let (dx, dy) = native.surface_transform();
    let at = area
        .compute_point(&native, &graphene::Point::new(0., 0.))
        .map_or([0.; 2], |p| [p.x() as f64, p.y() as f64]);
    (scale, [(at[0] + dx) * scale, (at[1] + dy) * scale])
}
pub(super) fn new(state: &Shared) -> gtk::DrawingArea {
    let area: Canvas = glib::Object::builder()
        .property("focusable", true)
        .property("width-request", 500)
        .property("height-request", 450)
        .build();
    *area.imp().state.borrow_mut() = Rc::downgrade(state);
    let st = state.clone();
    area.set_draw_func(move |_, c, w, h| st.borrow_mut().paint(c, [w as f64, h as f64]));
    area.upcast()
}
