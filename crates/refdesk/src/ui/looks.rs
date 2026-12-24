//! How the person has the window look: chosen in the settings, kept for the next
//! start, the same in every window, and never part of a board.

use super::tests::{SETTLES, app, board};
use super::toolbar::Help;
use super::*;
use crate::theme::{SETS, colors};
use egui::{Color32, Theme, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;
use std::{
    fs, thread,
    time::{Duration, Instant},
};

type Window = Harness<'static, BoardApp>;

/// The folder comes first, so that it goes last: the server waits for its
/// socket when the window closes.
fn window() -> (tempfile::TempDir, Window) {
    let (board, dir) = board();
    let mut h = app(board, &dir.path().join("live.sock"));
    h.set_size(vec2(1280., 760.));
    h.run();
    (dir, h)
}

/// One of several windows of the same person; `home` is what they share.
fn window_of(home: &Path) -> (tempfile::TempDir, Window) {
    let (board, dir) = board();
    let mut h = Harness::builder()
        .with_size(vec2(1280., 760.))
        .with_max_steps(SETTLES)
        .build_eframe(|_| {
            let mut app = BoardApp::build(board, home.join("ipc/live.sock"), false);
            app.look = settings::look(home);
            app.kept = app.look;
            app.files.home = Some(home.to_owned());
            app.meet_others();
            app
        });
    h.run();
    (dir, h)
}

fn until(windows: &mut [&mut Window], what: &str, done: impl Fn(&[&mut Window]) -> bool) {
    let limit = Instant::now() + Duration::from_secs(20);
    while !done(windows) {
        assert!(Instant::now() < limit, "never happened: {what}");
        thread::sleep(Duration::from_millis(1));
        windows.iter_mut().for_each(|h| h.step());
    }
}

fn click(h: &mut Window, name: &str) {
    h.get_by_label(name).click();
    h.run();
}

fn rgb(color: Color32) -> [u8; 3] {
    let [r, g, b, _] = color.to_array();
    [r, g, b]
}

#[test]
fn a_choice_is_seen_at_once_kept_and_followed_by_the_other_windows() {
    let home = tempfile::tempdir().unwrap();
    settings::set_ai(home.path(), false).unwrap();
    let (_a, mut a) = window_of(home.path());
    let (_b, mut b) = window_of(home.path());
    assert_eq!(colors(&a.ctx).name, "Dark");
    a.state_mut().help = Some(Help::Settings);
    a.run();
    click(&mut a, "Colors");
    // The list stays open, to try one after the other.
    for name in ["Nord", "Catppuccin Latte"] {
        click(&mut a, name);
        assert_eq!(colors(&a.ctx).name, name);
        let panel = a.ctx.global_style().visuals.panel_fill;
        assert_eq!(panel, colors(&a.ctx).panel);
    }
    until(&mut [&mut a, &mut b], "followed", |w| {
        colors(&w[1].ctx).name == "Catppuccin Latte"
    });
    let kept = fs::read_to_string(home.path().join("settings.json")).unwrap();
    let kept: serde_json::Value = serde_json::from_str(&kept).unwrap();
    assert_eq!(kept, json!({"ai": false, "colors": "Catppuccin Latte"}));
    let (_c, c) = window_of(home.path());
    assert_eq!(colors(&c.ctx).name, "Catppuccin Latte");
}

#[test]
fn without_a_choice_it_is_light_or_dark_as_the_system_is() {
    let (_dir, mut h) = window();
    for (system, name) in [
        (Some(Theme::Light), "Light"),
        (Some(Theme::Dark), "Dark"),
        (None, "Dark"),
    ] {
        h.input_mut().system_theme = system;
        h.run();
        assert_eq!(colors(&h.ctx).name, name);
    }
    h.input_mut().system_theme = Some(Theme::Light);
    h.state_mut().look = Look::named("Gruvbox");
    h.run();
    assert_eq!(colors(&h.ctx).name, "Gruvbox");
}

/// On screen, in an export and under the color picker.
#[test]
fn the_board_has_one_color_wherever_it_is_seen() {
    let render = std::panic::catch_unwind(|| Harness::<BoardApp>::builder().wgpu());
    let Ok(_) = render else {
        eprintln!("skipped: no GPU adapter");
        return;
    };
    for (set, own) in [
        (Some("Nord"), None),
        (Some("Light"), None),
        (Some("Light"), Some("#204060")),
        (None, None),
    ] {
        let (mut board, dir) = board();
        board.doc.background = own.map(str::to_owned);
        let mut h = Harness::builder()
            .with_size(vec2(1280., 760.))
            .wgpu()
            // As in a window: the canvas only settles once its frames are drawn.
            .with_render_every_step(true)
            .build_eframe(|_| BoardApp::with_socket(board, &dir.path().join("live.sock")));
        h.state_mut().look = Look::named(set.unwrap_or_default());
        h.run_steps(4);
        let shown = colors(&h.ctx);
        let expected = match own {
            Some(own) => Color32::from_hex(own).unwrap(),
            None => shown.board,
        };
        let expected = rgb(expected);

        let picture = h.render().unwrap();
        let at = h.state().widget.rect().left_top() + vec2(40., 200.);
        let [r, g, b, _] = picture.get_pixel(at.x as u32, at.y as u32).0;
        assert_eq!([r, g, b], expected, "{set:?} on screen");

        let out = dir.path().join("out.png");
        let storage = lock(&h.state().board).storage.clone();
        h.state_mut().export(storage, out.clone(), None);
        until(&mut [&mut h], "exported", |w| {
            !w[0].state().files.exporting()
        });
        let picture = image::open(&out).unwrap().into_rgb8();
        assert_eq!(picture.get_pixel(2, 2).0, expected, "{set:?} exported");

        h.state_mut().widget.tools.set_tool(Tool::Picker);
        for pressed in [true, false] {
            h.hover_at(at);
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        h.step();
        until(&mut [&mut h], "picked", |w| !w[0].state().eyedropper.busy());
        let [r, g, b] = expected;
        let picked = &h.state().widget.tools.color;
        assert_eq!(*picked, format!("#{r:02x}{g:02x}{b:02x}"), "{set:?} picked");
        // And none of it is the board's.
        assert_eq!(lock(&h.state().board).doc.background.as_deref(), own);
    }
}

#[test]
fn the_board_and_the_pens_stay_as_they_are_in_every_set() {
    let (_dir, mut h) = window();
    let before = lock(&h.state().board).snapshot();
    let pen = h.state().widget.tools.color.clone();
    for set in &SETS {
        h.state_mut().look = Look::named(set.name);
        h.run();
        assert_eq!(h.state().widget.tools.color, pen);
        let now = lock(&h.state().board).snapshot();
        assert!(Arc::ptr_eq(&now.items, &before.items));
        assert_eq!((now.revision, now.background), (before.revision, None));
    }
}
