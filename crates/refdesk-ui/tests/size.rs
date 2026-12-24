//! The size of the controls is the window's: the pictures of a board stay where
//! and as large as they are, and what is drawn does not depend on it.

mod common;

use common::*;
use egui::{Pos2, vec2};
use egui_kittest::Harness;
use refdesk_core::{Edit, Item, Pt, Shape};
use refdesk_ui::{Mark, Tool};

const SIZES: [f32; 4] = [0.8, 1., 1.25, 2.];

/// A window of 800 by 600 pixels of the system.
fn sized(items: Vec<Item>, selection: Vec<u64>, zoom: f64, size: f32) -> Harness<'static, State> {
    let mut h = harness(items, selection, zoom);
    h.ctx.set_zoom_factor(size);
    h.set_size(vec2(800., 600.) / size);
    h.run();
    h
}

/// Where a board point is, in pixels of the system.
fn pixel(h: &Harness<State>, p: Pt) -> Pos2 {
    let at = h.state().widget.area().at(h.state().source.view, p);
    at * h.ctx.zoom_factor()
}

fn drag_to(h: &mut Harness<State>, from: Pt, to: Pt) {
    let area = h.state().widget.area();
    let view = h.state().source.view;
    let (from, to) = (area.at(view, from), area.at(view, to));
    drag(h, from, to - from);
}

#[test]
fn pictures_and_the_stored_view_do_not_change_with_the_size() {
    let corners = [[-150., -80.], [150., 80.]];
    let mut before = None;
    for size in SIZES {
        let h = sized(vec![image(1, [-150., -80., 300., 160.])], vec![], 1.5, size);
        let view = h.state().source.view;
        assert_eq!((view.center, view.zoom), ([0., 0.], 1.5));
        let now = corners.map(|p| pixel(&h, p));
        let before = *before.get_or_insert(now);
        for (a, b) in before.into_iter().zip(now) {
            assert!(a.distance(b) < 0.1, "{a} and {b} at {size}");
        }
    }
}

#[test]
fn pictures_stay_put_when_the_board_is_not_in_the_middle_of_the_window() {
    let bar = 40.;
    let state = harness(vec![image(1, [0., 0., 10., 10.])], vec![], 2.).into_state();
    let mut h = Harness::builder()
        .with_size(vec2(800., 600.))
        .build_ui_state(
            move |ui, state: &mut State| {
                ui.add_space(bar);
                let assets = std::sync::Arc::new(NoFiles);
                state.widget.show(ui, &mut state.source, None, assets);
            },
            state,
        );
    h.run();
    let before = pixel(&h, [30., 20.]);
    for size in SIZES {
        h.ctx.set_zoom_factor(size);
        h.set_size(vec2(800., 600.) / size);
        h.run();
        let now = pixel(&h, [30., 20.]);
        assert!(before.distance(now) < 1., "{before} and {now} at {size}");
        assert_eq!(h.state().source.view.zoom, 2.);
    }
}

#[test]
fn what_is_drawn_is_the_same_at_any_size() {
    let mut before = None;
    for size in SIZES {
        let mut h = sized(vec![], vec![], 0.5, size);
        h.state_mut().widget.tools.set_tool(Tool::Rect);
        drag_to(&mut h, [-100., -60.], [140., 90.]);
        let [Edit::Add(drawn)] = &h.state().source.applied[..] else {
            panic!("{:?}", h.state().source.applied);
        };
        let (bounds, weight) = (drawn[0].bounds, drawn[0].size);
        let (at, line) = *before.get_or_insert((bounds, weight));
        assert_eq!(weight, line, "at {size}");
        for (a, b) in at.into_iter().zip(bounds) {
            assert!((a - b).abs() < 0.1, "{at:?} and {bounds:?} at {size}");
        }
    }
}

#[test]
fn the_handles_grow_and_are_taken_hold_of_where_they_are_seen() {
    for size in SIZES {
        let mut h = sized(vec![rect(1, [-100., -50., 200., 100.])], vec![1], 1., size);
        let handles = h.state().widget.marks().iter().filter_map(|m| match m {
            Mark::Handle { at, size } => Some((*at, *size)),
            _ => None,
        });
        let (at, points) = handles
            .max_by(|a, b| (a.0[0] + a.0[1]).total_cmp(&(b.0[0] + b.0[1])))
            .unwrap();
        assert_eq!(points, [11.; 2], "as large as the other controls");
        let area = h.state().widget.area();
        let from = area.at(h.state().source.view, at) + vec2(5., 5.);
        drag(&mut h, from, vec2(60., 30.) / size);
        assert!(h.state().source.items[0].bounds[2] > 230., "at {size}");
        assert!(matches!(h.state().source.items[0].shape, Shape::Rect));
    }
}
