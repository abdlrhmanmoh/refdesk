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
    u.motion(s([(from[0] + to[0]) / 2., (from[1] + to[1]) / 2.]));
    u.motion(s(to));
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
