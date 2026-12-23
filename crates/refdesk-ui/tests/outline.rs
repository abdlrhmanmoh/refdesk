//! The selection outline, read back from pixels rendered offscreen.

use egui_kittest::{Harness, wgpu::WgpuTestRenderer};
use refdesk_core::{AssetKind, Assets, Edit, Item, Picture, Pt, Rect, Shape, View, rotate};
use refdesk_ui::{BoardSource, BoardWidget, Surface};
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
    fn toggle(&mut self, _: u64) {}
    fn apply(&mut self, _: Edit) {}
    fn fit(&mut self) {}
    fn focus_item(&mut self, _: u64) {}
    fn set_screen_size(&mut self, _: Pt) {}
}

struct State {
    source: Source,
    widget: BoardWidget,
    rect: egui::Rect,
}

fn picture(id: u64, bounds: Rect, rot: f64) -> Item {
    let shape = Shape::Image(Picture {
        asset: "missing.png".into(),
        ..Picture::default()
    });
    let mut item = Item::new(id, shape, bounds, "#ffffff", 1.);
    item.rot = rot;
    item
}

/// None, with a message, on a computer without a usable adapter.
fn harness(source: Source) -> Option<Harness<'static, State>> {
    let render = std::panic::catch_unwind(|| {
        egui_kittest::wgpu::create_render_state(
            egui_kittest::wgpu::default_wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        )
    });
    let Ok(render) = render else {
        eprintln!("skipped: no GPU adapter");
        return None;
    };
    let surface = (
        render.device.clone(),
        render.queue.clone(),
        render.target_format,
    );
    let assets: Arc<dyn Assets> = Arc::new(NoFiles);
    let state = State {
        source,
        widget: BoardWidget::new(),
        rect: egui::Rect::NOTHING,
    };
    Some(
        Harness::builder()
            .with_size(egui::vec2(600., 400.))
            // As in a window: the canvas only settles once its frames are drawn.
            .with_render_every_step(true)
            .renderer(WgpuTestRenderer::from_render_state(render))
            .build_ui_state(
                move |ui, state: &mut State| {
                    state.rect = ui.available_rect_before_wrap();
                    let (device, queue, format) = surface.clone();
                    let surface = Surface {
                        device,
                        queue,
                        format,
                    };
                    state
                        .widget
                        .show(ui, &mut state.source, Some(surface), assets.clone());
                },
                state,
            ),
    )
}

fn screen(state: &State, world: Pt) -> egui::Pos2 {
    let view = state.source.view;
    let c = state.rect.center();
    egui::pos2(
        c.x + ((world[0] - view.center[0]) * view.zoom) as f32,
        c.y + ((world[1] - view.center[1]) * view.zoom) as f32,
    )
}

fn coral(image: &image::RgbaImage, x: f32, y: f32) -> bool {
    let p = image.get_pixel(x as u32, y as u32).0;
    [255u8, 133, 94]
        .iter()
        .zip(p)
        .all(|(&want, got)| want.abs_diff(got) <= 12)
}

/// Whether the outline passes within a pixel of this point.
fn lined(image: &image::RgbaImage, at: egui::Pos2) -> bool {
    (-1..=1).any(|dx| (-1..=1).any(|dy| coral(image, at.x + dx as f32, at.y + dy as f32)))
}

/// Board points in the middle of each side of the outline: 4 logical pixels out.
fn sides(item: &Item, zoom: f64) -> [Pt; 4] {
    let [x, y, w, h] = item.bounds;
    let [cx, cy] = item.center();
    let out = 4. / zoom;
    [
        [cx, y - out],
        [x + w + out, cy],
        [cx, y + h + out],
        [x - out, cy],
    ]
    .map(|p| rotate(p, item.center(), item.rot))
}

#[test]
fn selected_items_are_outlined_where_they_are_turned_to_at_any_zoom() {
    for zoom in [0.4, 1., 3.] {
        // Sized in screen pixels, so every zoom fits the window.
        let k = 1. / zoom;
        let turned = picture(1, [-200. * k, -40. * k, 160. * k, 80. * k], 30.);
        let other = picture(2, [60. * k, -40. * k, 160. * k, 80. * k], 0.);
        let source = Source {
            items: Arc::new(vec![turned.clone(), other.clone()]),
            view: View {
                center: [0., 0.],
                zoom,
            },
            selection: vec![],
        };
        let Some(mut h) = harness(source) else {
            return;
        };
        h.run_steps(3);
        let plain = h.render().unwrap();
        assert!(
            plain
                .enumerate_pixels()
                .all(|(x, y, _)| !coral(&plain, x as f32, y as f32)),
            "nothing is selected at zoom {zoom}"
        );

        h.state_mut().source.selection = vec![1];
        h.run_steps(3);
        let image = h.render().unwrap();
        for p in sides(&turned, zoom) {
            let at = screen(h.state(), p);
            assert!(lined(&image, at), "no outline at {at:?}, zoom {zoom}");
        }
        // The top of an outline that had not been turned.
        let [x, y, w, _] = turned.bounds;
        let upright = screen(h.state(), [x + w * 0.9, y - 4. / zoom]);
        assert!(!lined(&image, upright), "outline not turned, zoom {zoom}");
        for p in sides(&other, zoom) {
            assert!(!lined(&image, screen(h.state(), p)), "unselected item");
        }

        // As thick on screen whatever the zoom.
        h.state_mut().source.selection = vec![2];
        h.run_steps(3);
        let image = h.render().unwrap();
        let top = screen(h.state(), sides(&other, zoom)[0]);
        let thick = (-8..=8)
            .filter(|&dy| coral(&image, top.x, top.y + dy as f32))
            .count();
        assert!(
            (1..=3).contains(&thick),
            "{thick} pixels thick at zoom {zoom}"
        );
    }
}

#[test]
fn a_click_outlines_the_item_and_the_window_then_rests() {
    let item = picture(1, [-60., -40., 120., 80.], 0.);
    let source = Source {
        items: Arc::new(vec![item.clone()]),
        view: View::new(),
        selection: vec![],
    };
    let Some(mut h) = harness(source) else {
        return;
    };
    h.run_steps(3);
    let at = screen(h.state(), [0., 0.]);
    h.hover_at(at);
    h.drag_at(at);
    h.drop_at(at);
    h.run_steps(3);
    let image = h.render().unwrap();
    let zoom = h.state().source.view.zoom;
    for p in sides(&item, zoom) {
        assert!(lined(&image, screen(h.state(), p)));
    }
    // Once the loader is done, no frame asks for another one.
    std::thread::sleep(std::time::Duration::from_millis(200));
    h.try_run().expect("the board keeps repainting");
}

#[test]
fn a_crop_shows_all_of_a_turned_picture_dimmed_outside_the_frame() {
    // The left half of a picture 320 by 80, turned so that the rest is below.
    let mut item = picture(1, [-80., -120., 160., 80.], 90.);
    item.picture_mut().unwrap().crop = Some([0., 0., 0.5, 1.]);
    item.bounds = [-80., -120., 160., 80.];
    let source = Source {
        items: Arc::new(vec![item]),
        view: View::new(),
        selection: vec![1],
    };
    let Some(mut h) = harness(source) else {
        return;
    };
    h.run_steps(3);
    // Shown from y -160 to 0; the whole picture goes on to 160.
    let [shown, hidden, beside] = [[0., -60.], [0., 100.], [150., 100.]];
    let pixel = |h: &mut Harness<State>, p: Pt| {
        let at = screen(h.state(), p);
        h.render().unwrap().get_pixel(at.x as u32, at.y as u32).0
    };
    let before = pixel(&mut h, hidden);
    assert_eq!(before, pixel(&mut h, beside));

    let state = h.state_mut();
    state
        .widget
        .command(&mut state.source, refdesk_ui::Command::Crop);
    h.run_steps(3);
    let (kept, cut, around) = (
        pixel(&mut h, shown),
        pixel(&mut h, hidden),
        pixel(&mut h, beside),
    );
    assert_ne!(cut, around, "the rest of the picture is not shown");
    assert!(kept[0] > cut[0], "not dimmed: {kept:?} {cut:?}");
    assert!(around[0] < before[0], "the surroundings are not dimmed");

    let state = h.state_mut();
    state
        .widget
        .command(&mut state.source, refdesk_ui::Command::Escape);
    h.run_steps(3);
    assert_eq!(pixel(&mut h, hidden), before);
}
