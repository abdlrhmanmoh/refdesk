//! A board widget over an in-memory source, for the integration tests.

// Each test uses a part of these.
#![allow(dead_code)]

use egui::{Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use refdesk_core::{AssetKind, Assets, Edit, Item, Picture, Pt, Shape, View};
use refdesk_ui::{BoardSource, BoardWidget};
use std::sync::Arc;

/// Pictures that cannot be read are drawn as plain slabs, which is enough here.
pub struct NoFiles;
impl Assets for NoFiles {
    fn bytes(&self, _: AssetKind, _: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("no files")
    }
}

pub struct Source {
    pub items: Arc<Vec<Item>>,
    pub view: View,
    pub selection: Vec<u64>,
    /// Every edit the tools applied, in order.
    pub applied: Vec<Edit>,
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

pub struct State {
    pub source: Source,
    pub widget: BoardWidget,
    pub rect: egui::Rect,
}

pub fn harness(items: Vec<Item>, selection: Vec<u64>, zoom: f64) -> Harness<'static, State> {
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

pub fn rect(id: u64, bounds: [f64; 4]) -> Item {
    Item::new(id, Shape::Rect, bounds, "#ff855e", 2.)
}

pub fn image(id: u64, bounds: [f64; 4]) -> Item {
    let shape = Shape::Image(Picture {
        asset: "missing.png".into(),
        ..Picture::default()
    });
    Item::new(id, shape, bounds, "#ffffff", 1.)
}

pub fn note(id: u64, text: &str, bounds: [f64; 4]) -> Item {
    let shape = Shape::Note {
        text: text.into(),
        min_height: None,
    };
    Item::new(id, shape, bounds, "#ffe4a1", 16.)
}

/// Where a board point is on screen.
pub fn screen(h: &Harness<State>, p: Pt) -> Pos2 {
    let view = h.state().source.view;
    let c = h.state().rect.center();
    pos2(
        c.x + ((p[0] - view.center[0]) * view.zoom) as f32,
        c.y + ((p[1] - view.center[1]) * view.zoom) as f32,
    )
}

pub fn button(h: &mut Harness<State>, at: Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
}

/// Press at `from`, drag by `by` screen pixels and release.
pub fn drag(h: &mut Harness<State>, from: Pos2, by: egui::Vec2) {
    h.hover_at(from);
    h.run();
    button(h, from, true);
    h.hover_at(from + by * 0.5);
    h.hover_at(from + by);
    button(h, from + by, false);
    h.run();
}

/// The bottom-right handle of the whole selection, on screen.
pub fn corner(h: &Harness<State>) -> Pos2 {
    let [x, y, w, e] = refdesk_core::bounds(h.state().source.items.iter().map(|i| i.outline()))
        .unwrap_or_default();
    screen(h, [x + w, y + e]) + vec2(4., 4.)
}
