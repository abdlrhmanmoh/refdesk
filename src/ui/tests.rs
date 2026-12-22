//! Pointer interaction without a display: the same calls input.rs makes.
use super::*;

/// 1:1 view with the board origin in the middle, so screen = board + 500.
fn workspace(rects: &[Rect]) -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Board::open(dir.path().join("board")).unwrap();
    let ops = rects.iter().map(|&[x, y, w, h]| Op::Note {
        x,
        y,
        text: "note".into(),
        width: Some(w),
        height: Some(h),
        color: CORAL.into(),
        size: 10.,
    });
    if !rects.is_empty() {
        b.edit(ops.collect()).unwrap();
    }
    b.screen = [1000., 1000.];
    (dir, Workspace::new(b))
}
fn drag(u: &mut Workspace, from: Pt, to: Pt, add: bool) {
    let s = |p: Pt| [p[0] + 500., p[1] + 500.];
    u.press(s(from), false, false, add);
    u.motion(s([(from[0] + to[0]) / 2., (from[1] + to[1]) / 2.]), false);
    u.motion(s(to), false);
    u.release(false).unwrap();
}
fn corners(u: &Workspace) -> Vec<Pt> {
    let items = &u.board.doc.items;
    items.iter().map(|i| [i.bounds[0], i.bounds[1]]).collect()
}
const ROW: [Rect; 3] = [
    [0., 0., 80., 60.],
    [100., 0., 80., 60.],
    [300., 0., 80., 60.],
];

#[test]
fn marquee_and_shift_click_build_a_selection() {
    let (_t, mut u) = workspace(&ROW);
    drag(&mut u, [-20., -20.], [190., 90.], false);
    assert_eq!(u.board.selection, [1, 2]);
    drag(&mut u, [310., 10.], [310., 10.], true);
    assert_eq!(u.board.selection, [1, 2, 3]);
    drag(&mut u, [110., 10.], [110., 10.], true);
    assert_eq!(u.board.selection, [1, 3]);
    // A plain click inside a group picks that one item.
    drag(&mut u, [10., 10.], [10., 10.], false);
    assert_eq!(u.board.selection, [1]);
    drag(&mut u, [200., 200.], [200., 200.], false);
    assert!(u.board.selection.is_empty());
    assert_eq!(u.board.doc.revision, 1, "selecting is not an edit");
}
#[test]
fn a_group_moves_and_scales_as_one_undo_step() {
    let (_t, mut u) = workspace(&ROW);
    u.board.selection = vec![1, 2];
    drag(&mut u, [10., 10.], [40., 60.], false);
    assert_eq!(corners(&u), [[30., 50.], [130., 50.], [300., 0.]]);
    assert_eq!(u.board.selection, [1, 2]);
    u.board.history(false).unwrap();
    assert_eq!(corners(&u), [[0., 0.], [100., 0.], [300., 0.]]);
    assert_eq!(u.board.selection, [1, 2]);
    // The group is 180×60; pulling the corner by its own size doubles it.
    drag(&mut u, [184., 64.], [364., 124.], false);
    let items = &u.board.doc.items;
    assert_eq!(items[1].bounds, [200., 0., 160., 120.]);
    assert_eq!(items[2].bounds, ROW[2]);
}
fn guides(u: &Workspace) -> snap::Guides {
    let Some(Drag::Move { guides, .. }) = u.drag else {
        panic!("not moving a selection");
    };
    guides
}
#[test]
fn moving_a_group_snaps_its_outer_edges_as_one_edit() {
    let (_t, mut u) = workspace(&ROW);
    u.board.selection = vec![1, 2];
    u.press([510., 510.], false, false, false);
    u.motion([628., 568.], false);
    assert_eq!(corners(&u), [[120., 60.], [220., 60.], [300., 0.]]);
    assert_eq!(
        guides(&u),
        [
            Some([[300., 0.], [300., 120.]]),
            Some([[120., 60.], [380., 60.]])
        ]
    );
    // Releasing the modifier without moving the pointer restores both snaps.
    u.motion([628., 568.], true);
    assert_eq!(guides(&u), [None; 2]);
    assert_eq!(corners(&u)[0], [118., 58.]);
    u.motion([628., 568.], false);
    u.release(false).unwrap();
    assert!(u.drag.is_none());
    assert_eq!(corners(&u)[0], [120., 60.]);
    u.board.history(false).unwrap();
    assert_eq!(corners(&u), [[0., 0.], [100., 0.], [300., 0.]]);
}
#[test]
fn centers_snap_independently_with_a_screen_pixel_tolerance() {
    let (_t, mut u) = workspace(&[ROW[0], [150., 100., 120., 100.]]);
    u.board.doc.view.zoom = 2.;
    u.press([520., 520.], false, false, false);
    // Center is four screen pixels from the target on both axes.
    u.motion([864., 756.], false);
    assert_eq!(corners(&u)[0], [170., 120.]);
    // Six pixels away on x: only the horizontal guide remains.
    u.motion([866., 756.], false);
    assert_eq!(corners(&u)[0], [173., 120.]);
    assert_eq!(guides(&u), [None, Some([[150., 150.], [270., 150.]])]);
    u.release(true).unwrap();
    assert_eq!(corners(&u)[0], [0., 0.]);
    assert_eq!(u.board.doc.revision, 1);
}
#[test]
fn snapping_ignores_clicks_selected_items_and_offscreen_targets() {
    let (_t, mut u) = workspace(&[ROW[0], [83., 3., 80., 60.], [42., 600., 80., 60.]]);
    drag(&mut u, [10., 10.], [10., 10.], false);
    assert_eq!(u.board.doc.revision, 1);
    u.board.selection = vec![1, 2];
    u.press([510., 510.], false, false, false);
    // The group's left edge is near an offscreen item, its top near its old top.
    u.motion([550., 512.], false);
    assert_eq!(guides(&u), [None; 2]);
    assert_eq!(corners(&u)[0], [40., 2.]);
}
#[test]
fn selected_items_keep_their_order_when_sent_back() {
    let (_t, mut u) = workspace(&ROW);
    u.board.selection = vec![2, 3];
    u.action(Back).unwrap();
    let ids = |u: &Workspace| u.board.doc.items.iter().map(|i| i.id).collect::<Vec<_>>();
    assert_eq!(ids(&u), [2, 3, 1]);
    u.action(Front).unwrap();
    assert_eq!(ids(&u), [1, 2, 3]);
    u.action(Duplicate).unwrap();
    assert_eq!(ids(&u), [1, 2, 3, 4, 5]);
    assert_eq!(u.board.selection, [4, 5]);
    u.action(Delete).unwrap();
    assert_eq!(ids(&u), [1, 2, 3]);
    assert!(u.board.selection.is_empty());
}
fn double_click(u: &mut Workspace, p: Pt) -> Option<u64> {
    for double in [false, true] {
        let note = u.press(p, false, double, false);
        u.motion(p, false);
        u.release(false).unwrap();
        if note.is_some() {
            return note;
        }
    }
    None
}

#[test]
fn double_click_restores_the_camera_and_selection_before_the_first_press() {
    let (_t, mut u) = image();
    u.board.duplicate(250.).unwrap();
    let revision = u.board.doc.revision;
    let start = View {
        center: [30., 10.],
        zoom: 0.75,
    };
    u.board.doc.view = start;
    for selection in [vec![], vec![2], vec![2, 1]] {
        u.board.selection = selection.clone();
        let p = start.screen([50., 20.], u.board.screen);
        assert_eq!(double_click(&mut u, p), None);
        assert_eq!(u.board.selection, [1]);
        assert_eq!(u.board.doc.view.center[0], 100.);
        assert!(u.board.doc.view.zoom > start.zoom);
        assert!(u.dirty.take().is_some());
        double_click(&mut u, [500., 500.]);
        assert_eq!(u.board.doc.view.center, start.center);
        assert_eq!(u.board.doc.view.zoom, start.zoom);
        assert_eq!(u.board.selection, selection);
        assert!(u.dirty.take().is_some());
        assert!(!u.return_view());
    }
    assert_eq!(u.board.doc.revision, revision);
    u.action(Undo).unwrap();
    assert_eq!(u.board.doc.items.len(), 1, "undo still targets the duplicate");
}

#[test]
fn stepping_wraps_in_stacking_order_and_shares_one_return_point_with_search() {
    let (_t, mut u) = image();
    u.board
        .edit(vec![Op::Note {
            x: -200.,
            y: 0.,
            text: "note".into(),
            width: Some(100.),
            height: Some(60.),
            color: CORAL.into(),
            size: 10.,
        }])
        .unwrap();
    u.board.duplicate(250.).unwrap();
    u.board.duplicate(250.).unwrap();
    u.action(Back).unwrap(); // 4, 1, note 2, 3
    u.board.selection.clear();
    let start = u.board.doc.view;
    let revision = u.board.doc.revision;
    let wheel = || WheelZoom {
        anchor: [10.; 2],
        from: 1.,
        to: 2.,
        started: Instant::now(),
    };
    u.wheel = Some(wheel());
    for (forward, id) in [(false, 3), (true, 4), (true, 1), (true, 3), (false, 1)] {
        u.step_image(forward);
        assert_eq!(u.board.selection, [id]);
        let bounds = u.board.doc.items[u.board.index(id).unwrap()].bounds;
        let expected = View::fit(bounds, u.board.screen, 48.);
        assert_eq!(u.board.doc.view.center, expected.center);
        assert_eq!(u.board.doc.view.zoom, expected.zoom);
        assert!(u.wheel.is_none());
        assert!(u.dirty.take().is_some());
    }
    u.visit_image(2).unwrap();
    assert_eq!(u.board.selection, [2]);
    assert_eq!(double_click(&mut u, [500., 500.]), Some(2));
    assert!(u.visit_image(99).is_err());
    assert_eq!(u.board.selection, [2]);
    u.wheel = Some(wheel());
    assert!(u.return_view());
    assert!(u.wheel.is_none());
    assert!(u.board.selection.is_empty());
    assert_eq!(u.board.doc.view.center, start.center);
    assert_eq!(u.board.doc.view.zoom, start.zoom);
    assert_eq!(u.board.doc.revision, revision);
    assert!(!u.return_view());
}

#[test]
fn double_click_after_stepping_returns_to_a_large_original_selection() {
    let (_t, mut u) = image();
    let original = u.board.doc.items[0].clone();
    for _ in 1..5000 {
        let mut copy = original.clone();
        copy.id = u.board.alloc();
        copy.bounds[0] = copy.id as f64 * 250.;
        u.board.doc.items_mut().push(copy);
    }
    u.action(SelectAll).unwrap();
    let items = u.board.doc.items.clone();
    let selection = u.board.selection.clone();
    u.step_image(true);
    assert_eq!(u.board.selection, [1]);
    u.step_image(false);
    assert_eq!(u.board.selection, [5000]);
    double_click(&mut u, [500., 500.]);
    assert_eq!(u.board.selection, selection);
    assert_eq!(u.board.doc.view.center, [0., 0.]);
    assert!(std::sync::Arc::ptr_eq(&items, &u.board.doc.items));
    assert!(!u.return_view());
}

#[test]
fn return_skips_deleted_ids_and_fit_ends_browsing() {
    let (_t, mut u) = workspace(&ROW);
    u.board.selection = vec![3, 1, 2];
    u.step_image(true);
    assert!(!u.return_view(), "no images to step to");
    assert!(u.visit_image(99).is_err());
    assert!(!u.return_view());
    u.visit_image(2).unwrap();
    u.action(Delete).unwrap();
    assert!(u.return_view());
    assert_eq!(u.board.selection, [3, 1]);
    u.visit_image(1).unwrap();
    u.action(Fit).unwrap();
    assert!(!u.return_view());
}

#[test]
fn navigation_does_not_interrupt_a_drag_or_crop() {
    let (_t, mut u) = image();
    u.visit_image(1).unwrap();
    u.press([500., 500.], false, false, false);
    assert!(u.drag.is_some());
    assert!(!u.return_view());
    assert!(u.visit_image(1).is_err());
    u.release(true).unwrap();
    u.action(Crop).unwrap();
    assert!(!u.return_view());
    assert!(u.visit_image(1).is_err());
    double_click(&mut u, [500., 500.]);
    assert!(u.cropping.is_some());
    u.action(Crop).unwrap();
    assert!(u.return_view());
}

#[test]
fn cropping_by_dragging_an_edge_can_be_cancelled_or_applied() {
    let (dir, mut u) = image();
    u.action(Crop).unwrap();
    drag(&mut u, [200., 50.], [150., 50.], false);
    u.cropping = None;
    assert_eq!(u.board.doc.items[0].bounds[2], 200.);
    u.action(Crop).unwrap();
    drag(&mut u, [200., 50.], [150., 50.], false);
    assert_eq!(u.board.doc.items[0].bounds[2], 200., "not applied yet");
    u.action(Crop).unwrap();
    assert_eq!(u.board.doc.items[0].bounds[2], 150.);
    // Reopening offers the hidden part again.
    u.action(Crop).unwrap();
    assert_eq!(u.cropping.as_ref().unwrap().full[2], 200.);
    drop(dir);
}
#[test]
fn eraser_sweeps_are_atomic_and_spare_notes_and_images() {
    let (_t, mut u) = image();
    u.board
        .edit(vec![
            Op::Note {
                x: 0.,
                y: 0.,
                text: "Keep".into(),
                width: Some(100.),
                height: Some(60.),
                color: CORAL.into(),
                size: 10.,
            },
            Op::Stroke {
                points: vec![[20., 5.], [20., 55.]],
                color: CORAL.into(),
                size: 2.,
            },
            Op::Arrow {
                points: [[60., 5.], [60., 55.]],
                color: CORAL.into(),
                size: 2.,
            },
            Op::Rect {
                bounds: [110., 5., 60., 50.],
                color: CORAL.into(),
                size: 2.,
            },
        ])
        .unwrap();
    let original = u.board.doc.items.clone();
    let revision = u.board.doc.revision;
    u.action(Pick(Tool::Eraser)).unwrap();
    // A single motion crosses three annotations without landing on any.
    u.press([500., 530.], false, false, false);
    u.motion([690., 530.], false);
    assert_eq!(u.board.doc.items[..], original[..2]);
    u.release(false).unwrap();
    assert_eq!(u.board.doc.revision, revision + 1);
    drag(&mut u, [0., 30.], [190., 30.], false);
    assert_eq!(
        u.board.doc.revision,
        revision + 1,
        "empty sweep is not an edit"
    );
    u.action(Undo).unwrap();
    assert_eq!(u.board.doc.items, original);
    u.press([520., 530.], false, false, false);
    assert_eq!(u.board.doc.items.len(), 4, "a tap erases immediately");
    u.release(true).unwrap();
    assert_eq!(u.board.doc.items, original);
    u.action(Redo).unwrap();
    assert_eq!(u.board.doc.items[..], original[..2]);
}
#[test]
fn eraser_radius_stays_in_screen_pixels() {
    let (_t, mut u) = workspace(&[]);
    u.board
        .edit(vec![Op::Stroke {
            points: vec![[0., 0.]],
            color: CORAL.into(),
            size: 1.,
        }])
        .unwrap();
    u.action(Pick(Tool::Eraser)).unwrap();
    for zoom in [0.5, 2.] {
        u.board.doc.view.zoom = zoom;
        u.press([500. + ERASER_RADIUS + 2., 500.], false, false, false);
        u.release(false).unwrap();
        assert_eq!(u.board.doc.items.len(), 1);
        u.press([500. + ERASER_RADIUS - 1., 500.], false, false, false);
        assert!(u.board.doc.items.is_empty());
        u.release(true).unwrap();
    }
}
#[test]
fn picker_resumes_drawing_in_sampled_color_without_a_history_step() {
    let (_t, mut u) = workspace(&[]);
    u.board
        .edit(vec![Op::Stroke {
            points: vec![[0., 0.], [100., 0.]],
            color: "#1267da".into(),
            size: 10.,
        }])
        .unwrap();
    u.action(Pick(Tool::Arrow)).unwrap();
    u.action(Pick(Tool::Picker)).unwrap();
    u.action(Gray).unwrap();
    u.action(Grid).unwrap();
    drag(&mut u, [40., 0.], [40., 0.], false);
    assert_eq!(u.color, "#1267da");
    assert_eq!(u.tool, Tool::Arrow);
    assert_eq!(u.board.doc.revision, 1);
    drag(&mut u, [30., 30.], [70., 80.], false);
    assert_eq!(u.board.doc.items[1].color, "#1267da");
    assert!(matches!(u.board.doc.items[1].shape, Shape::Arrow { .. }));
    u.action(Color(1)).unwrap();
    assert_eq!(u.color, COLORS[1]);
    u.action(Undo).unwrap();
    assert_eq!(u.board.doc.items.len(), 1);
}
#[test]
fn picker_defaults_to_pencil_and_pan_does_not_sample() {
    let (_t, mut u) = workspace(&[]);
    u.action(Pick(Tool::Picker)).unwrap();
    u.press([500., 500.], true, false, false);
    u.motion([530., 530.], false);
    u.release(false).unwrap();
    assert_eq!(u.tool, Tool::Picker);
    assert_eq!(u.color, CORAL);
    drag(&mut u, [10., 10.], [10., 10.], false);
    assert_eq!(u.color, BG);
    assert_eq!(u.tool, Tool::Pen);
    assert!(u.board.doc.items.is_empty());
}
#[test]
fn manual_save_confirmation_waits_for_the_latest_write() {
    let (_dir, mut u) = workspace(&ROW);
    u.board.background_saves().unwrap();
    u.action(Save).unwrap();
    let (release, wait) = std::sync::mpsc::channel();
    let (started, ready) = std::sync::mpsc::channel();
    u.board.after_save(move |_| {
        started.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(10)).unwrap();
    });
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    u.board.doc.view.zoom = 2.;
    u.action(Save).unwrap();
    u.poll_saves();
    assert!(u.saving);
    assert!(
        u.toast.is_none(),
        "the previous completion arrived too soon"
    );
    release.send(()).unwrap();
    let (done, ready) = std::sync::mpsc::channel();
    u.board.after_save(move |_| done.send(()).unwrap());
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(u.poll_saves());
    assert!(!u.saving);
    assert_eq!(u.toast.unwrap().1, "Board saved");
    assert_eq!(Board::open(u.board.root).unwrap().doc.view.zoom, 2.);
}
fn image() -> (tempfile::TempDir, Workspace) {
    let (dir, mut u) = workspace(&[]);
    let path = platform::canonical(std::path::Path::new("examples/camera.png")).unwrap();
    let op = Op::Image {
        path,
        x: 0.,
        y: 0.,
        width: Some(200.),
    };
    u.board.selection = u.board.edit(vec![op]).unwrap();
    (dir, u)
}
