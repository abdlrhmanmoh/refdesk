//! Resize handles, driven through the widget without a GPU.

use egui::{Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use refdesk_core::{AssetKind, Assets, Change, Edit, Item, Picture, Pt, Shape, View};
use refdesk_ui::{BoardSource, BoardWidget, Mark};
use std::sync::Arc;

/// Pictures that cannot be read are drawn as plain slabs, which is enough here.
struct NoFiles;
impl Assets for NoFiles {
    fn bytes(&self, _: AssetKind, _: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("no files")
    }
}

struct Source {
    items: Arc<Vec<Item>>,
    view: View,
    selection: Vec<u64>,
    /// Every edit the tools applied, in order.
    applied: Vec<Edit>,
}

impl BoardSource for Source {
    fn items(&self) -> &Arc<Vec<Item>> {
        &self.items
    }
    fn view(&self) -> View {
        self.view
    }
    fn set_view(&mut self, view: View) {
        self.view = view;
    }
    fn background(&self) -> Option<String> {
        Some("#181a1f".into())
    }
    fn selection(&self) -> &[u64] {
        &self.selection
    }
    fn select(&mut self, ids: &[u64], _: bool) {
        self.selection = ids.to_vec();
    }
    fn toggle(&mut self, id: u64) {
        match self.selection.iter().position(|&i| i == id) {
            Some(n) => {
                self.selection.remove(n);
            }
            None => self.selection.push(id),
        }
    }
    fn apply(&mut self, edit: Edit) {
        self.applied.push(edit.clone());
        let mut items = (*self.items).clone();
        edit.apply(&mut items, 1000).unwrap();
        self.items = Arc::new(items);
    }
    fn fit(&mut self) {}
    fn focus_item(&mut self, _: u64) {}
    fn set_screen_size(&mut self, _: Pt) {}
}

struct State {
    source: Source,
    widget: BoardWidget,
    rect: egui::Rect,
}

fn harness(items: Vec<Item>, selection: Vec<u64>, zoom: f64) -> Harness<'static, State> {
    let state = State {
        source: Source {
            items: Arc::new(items),
            view: View {
                center: [0., 0.],
                zoom,
            },
            selection,
            applied: vec![],
        },
        widget: BoardWidget::new(),
        rect: egui::Rect::NOTHING,
    };
    let mut h = Harness::builder()
        .with_size(vec2(800., 600.))
        .build_ui_state(
            |ui, state: &mut State| {
                state.rect = ui.available_rect_before_wrap();
                state
                    .widget
                    .show(ui, &mut state.source, None, Arc::new(NoFiles));
            },
            state,
        );
    h.run();
    h
}

fn rect(id: u64, bounds: [f64; 4]) -> Item {
    Item::new(id, Shape::Rect, bounds, "#ff855e", 2.)
}

fn image(id: u64, bounds: [f64; 4]) -> Item {
    let shape = Shape::Image(Picture {
        asset: "missing.png".into(),
        ..Picture::default()
    });
    Item::new(id, shape, bounds, "#ffffff", 1.)
}

fn note(id: u64, text: &str, bounds: [f64; 4]) -> Item {
    let shape = Shape::Note {
        text: text.into(),
        min_height: None,
    };
    Item::new(id, shape, bounds, "#ffe4a1", 16.)
}

/// Where a board point is on screen.
fn screen(h: &Harness<State>, p: Pt) -> Pos2 {
    let view = h.state().source.view;
    let c = h.state().rect.center();
    pos2(
        c.x + ((p[0] - view.center[0]) * view.zoom) as f32,
        c.y + ((p[1] - view.center[1]) * view.zoom) as f32,
    )
}

fn button(h: &mut Harness<State>, at: Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
}

/// Press at `from`, drag by `by` screen pixels and release.
fn drag(h: &mut Harness<State>, from: Pos2, by: egui::Vec2) {
    h.hover_at(from);
    h.run();
    button(h, from, true);
    h.hover_at(from + by * 0.5);
    h.hover_at(from + by);
    button(h, from + by, false);
    h.run();
}

/// The bottom-right handle of the whole selection, on screen.
fn corner(h: &Harness<State>) -> Pos2 {
    let [x, y, w, e] = refdesk_core::bounds(h.state().source.items.iter().map(|i| i.outline()))
        .unwrap_or_default();
    screen(h, [x + w, y + e]) + vec2(4., 4.)
}

#[test]
fn a_group_scales_from_a_corner_as_one_edit() {
    let items = vec![
        rect(1, [0., 0., 100., 100.]),
        rect(2, [200., 50., 50., 50.]),
    ];
    let mut h = harness(items, vec![1, 2], 1.);
    let at = corner(&h);
    drag(&mut h, at, vec2(25., 10.));
    let source = &h.state().source;
    assert_eq!(source.applied.len(), 1, "one undo step");
    let Edit::Change(changes) = &source.applied[0] else {
        panic!("not a change: {:?}", source.applied)
    };
    assert_eq!(changes.len(), 2);
    let [x, y, w, e] = source.items[0].bounds;
    assert!((x, y) == (0., 0.), "the anchor corner stays: {x} {y}");
    assert!(
        (w - 110.).abs() < 0.01 && (e - 110.).abs() < 0.01,
        "{w} {e}"
    );
}

#[test]
fn a_handle_is_hit_at_any_zoom() {
    for zoom in [0.1, 1., 8.] {
        let mut h = harness(vec![rect(1, [0., 0., 20., 20.])], vec![1], zoom);
        let at = corner(&h);
        drag(&mut h, at, vec2(10., 10.));
        assert_eq!(h.state().source.applied.len(), 1, "zoom {zoom}");
        let w = h.state().source.items[0].bounds[2];
        assert!(w > 20., "zoom {zoom}: {w}");

        // Well outside the handle, a drag on empty board starts a marquee.
        let mut h = harness(vec![rect(1, [0., 0., 20., 20.])], vec![1], zoom);
        let far = corner(&h) + vec2(40., 40.);
        drag(&mut h, far, vec2(10., 10.));
        assert!(h.state().source.applied.is_empty(), "zoom {zoom}");
        assert!(h.state().source.selection.is_empty(), "zoom {zoom}");
    }
}

#[test]
fn a_small_image_stays_draggable() {
    // At this zoom its corner handle is only 5 px across, so its middle moves it.
    let mut h = harness(vec![image(1, [0., 0., 20., 20.])], vec![1], 0.5);
    let middle = screen(&h, [10., 10.]);
    drag(&mut h, middle, vec2(10., 0.));
    let applied = &h.state().source.applied;
    assert_eq!(applied.len(), 1);
    assert!(
        matches!(applied[0], Edit::Change(ref c) if matches!(c[0].1, Change::Move(_))),
        "{applied:?}"
    );

    let mut h = harness(vec![image(1, [0., 0., 20., 20.])], vec![1], 0.5);
    let at = corner(&h);
    drag(&mut h, at, vec2(10., 10.));
    let applied = &h.state().source.applied;
    assert!(
        matches!(applied[0], Edit::Change(ref c) if matches!(c[0].1, Change::Scale { .. })),
        "{applied:?}"
    );
}

#[test]
fn a_note_reflows_with_a_minimum_width_and_height() {
    let text = "some words that wrap over several lines when the note is narrow";
    let mut h = harness(vec![note(1, text, [0., 0., 300., 40.])], vec![1], 1.);
    // The width handle is at the middle of the right edge.
    let at = screen(&h, [300., 20.]) + vec2(4., 0.);
    drag(&mut h, at, vec2(-1000., 0.));
    let [_, _, w, e] = h.state().source.items[0].bounds;
    assert!((w - 56.).abs() < 0.01, "the least width is 3.5 × 16: {w}");
    assert!(e > 40., "the text wraps to more lines: {e}");

    // The height handle makes the box at least as tall as dragged.
    h.state_mut().source.view.center = [w / 2., e / 2.];
    h.run();
    let at = screen(&h, [w / 2., e]) + vec2(0., 4.);
    drag(&mut h, at, vec2(0., 50.));
    let [_, _, w2, e2] = h.state().source.items[0].bounds;
    assert!((w2 - w).abs() < 0.01);
    assert!(e2 >= e + 49., "{e} then {e2}");
}

#[test]
fn a_drag_is_clamped_and_all_or_nothing() {
    let mut h = harness(vec![rect(1, [0., 0., 10., 10.])], vec![1], 1.);
    let at = corner(&h);
    drag(&mut h, at, vec2(100000., 100000.));
    let w = h.state().source.items[0].bounds[2];
    assert!((w - 1000.).abs() < 0.01, "scaled by at most 100: {w}");

    // Shrinking about the far corner would push this item's left past the
    // board's limit, so nothing moves at all.
    let near_limit = rect(2, [1e7 - 50., 0., 100., 100.]);
    let mut h = harness(vec![near_limit], vec![2], 1.);
    h.state_mut().source.view.center = [1e7, 50.];
    h.run();
    let at = screen(&h, [1e7 - 50., 0.]) + vec2(-4., -4.);
    drag(&mut h, at, vec2(1000., 1000.));
    assert!(h.state().source.applied.is_empty());
    assert_eq!(
        h.state().source.items[0].bounds,
        [1e7 - 50., 0., 100., 100.]
    );
}

#[test]
fn a_rotated_item_keeps_its_angle_and_anchor() {
    let mut item = rect(1, [0., 0., 100., 50.]);
    item.rot = 30.;
    let mut h = harness(vec![item], vec![1], 1.);
    let [x, y, w, e] = h.state().source.items[0].outline();
    let at = screen(&h, [x + w, y + e]) + vec2(4., 4.);
    drag(&mut h, at, vec2(30., 20.));
    let item = &h.state().source.items[0];
    assert_eq!(item.rot, 30.);
    let [nx, ny, ..] = item.outline();
    assert!((nx - x).abs() < 0.01 && (ny - y).abs() < 0.01, "{nx} {ny}");
    assert!(item.bounds[2] > 100.);
}

#[test]
fn escape_cancels_a_resize() {
    let mut h = harness(vec![rect(1, [0., 0., 100., 100.])], vec![1], 1.);
    let at = corner(&h);
    h.hover_at(at);
    h.run();
    button(&mut h, at, true);
    h.hover_at(at + vec2(20., 20.));
    h.run();
    h.state_mut().widget.tools.cancel();
    button(&mut h, at + vec2(20., 20.), false);
    h.run();
    assert!(h.state().source.applied.is_empty());
    assert_eq!(h.state().source.items[0].bounds, [0., 0., 100., 100.]);
}

#[test]
fn handles_show_only_for_open_items() {
    let handles = |h: &Harness<State>| {
        h.state()
            .widget
            .marks()
            .iter()
            .filter(|m| matches!(m, Mark::Handle { .. }))
            .count()
    };
    let mut h = harness(vec![rect(1, [0., 0., 100., 100.])], vec![1], 1.);
    h.run();
    assert_eq!(handles(&h), 4);
    // A single note adds its width and height handles.
    let mut h = harness(vec![note(1, "a note", [0., 0., 100., 40.])], vec![1], 1.);
    h.run();
    assert_eq!(handles(&h), 6);
    // Locked items have none, and a dragged handle shows no handles while it moves.
    let mut locked = rect(1, [0., 0., 100., 100.]);
    locked.locked = true;
    let mut h = harness(vec![locked], vec![1], 1.);
    h.run();
    assert_eq!(handles(&h), 0);
}
