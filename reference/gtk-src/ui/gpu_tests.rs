//! Compare the GPU canvas with the Cairo one. GTK nodes need a display, but no
//! window is ever shown. Choose a renderer with GSK_RENDERER=vulkan, gl or cairo.
use super::*;
use cairo::{Context, Format, ImageSurface};
use gtk::{graphene, gsk};

fn renderer() -> (gdk::Surface, gsk::Renderer) {
    gtk::init().unwrap();
    let surface = gdk::Surface::new_toplevel(&gdk::Display::default().unwrap());
    let renderer = gsk::Renderer::for_surface(&surface).unwrap();
    println!("{}", renderer.type_().name());
    (surface, renderer)
}
fn teardown(surface: gdk::Surface, renderer: gsk::Renderer) {
    renderer.unrealize();
    // gdk_surface_destroy consumes a reference, despite taking &self in gtk-rs.
    std::mem::ManuallyDrop::new(surface).destroy();
}
/// The two ways the widget can fill its snapshot.
fn node(u: &mut Workspace, s: Pt, gpu: bool) -> gsk::RenderNode {
    let snap = gtk::Snapshot::new();
    let k = u.scale as f32;
    snap.scale(k, k);
    if gpu {
        assert!(u.paint_gpu(&snap, s, [0.; 2]), "fell back to Cairo");
    } else {
        u.board.images.gpu = false;
        let c = snap.append_cairo(&graphene::Rect::new(0., 0., s[0] as f32, s[1] as f32));
        u.paint(&c, s);
    }
    snap.to_node().unwrap()
}
fn frame(r: &gsk::Renderer, node: &gsk::RenderNode, [w, h]: Pt) -> gdk::Texture {
    r.render_texture(
        node,
        Some(&graphene::Rect::new(0., 0., w as f32, h as f32)),
    )
}
fn study(dir: &std::path::Path) -> Workspace {
    let mut b = Board::open(dir.join("Study")).unwrap();
    let photo = dir.join("photo.png");
    // Smooth, so that the filters agree, with distinct corners to catch flips.
    image::RgbaImage::from_fn(900, 600, |x, y| {
        let wave = ((x as f64 / 60.).sin() * (y as f64 / 45.).cos() * 50.) as i32;
        image::Rgba([
            (x * 200 / 900) as u8,
            (y * 200 / 600) as u8,
            (128 + wave) as u8,
            if x > 700 { 120 } else { 255 },
        ])
    })
    .save(&photo)
    .unwrap();
    let ops = json!({"ops":[
        {"op":"image","path":photo,"x":0,"y":0,"width":300},
        {"op":"note","x":180,"y":120,"text":"Under the next image, over the first","size":18},
        {"op":"image","path":photo,"x":320,"y":0,"width":240},
        {"op":"image","path":photo,"x":0,"y":230,"width":240},
        {"op":"image","path":photo,"x":260,"y":230,"width":240},
        {"op":"image","path":photo,"x":320,"y":130,"width":200},
        {"op":"stroke","points":[[20,20],[90,140],[210,60],[330,200]],"color":"#8ae0b4","size":7},
        {"op":"arrow","points":[[500,420],[300,260]],"color":"#ff855e","size":4},
        {"op":"rect","bounds":[30,250,120,80],"color":"#89bfff","size":5},
        {"op":"note","x":420,"y":330,"text":"Größe — 日本語","size":14,"color":"#393048"},
    ]});
    bridge::handle(&mut b, "board_edit", &ops).unwrap();
    let ids: Vec<u64> = b.doc.items.iter().map(|i| i.id).collect();
    let ops = json!({"ops":[
        {"op":"rotate","id":ids[2]},
        {"op":"mirror","id":ids[3]},
        {"op":"crop","id":ids[4],"bounds":[300,250,120,90]},
        {"op":"rotate","id":ids[4]},
        {"op":"mirror","id":ids[4]},
        {"op":"crop","id":ids[5],"bounds":[340,150,100,60]},
    ]});
    bridge::handle(&mut b, "board_edit", &ops).unwrap();
    Workspace::new(b)
}
/// Mean difference per channel, and the share of clearly different pixels.
fn compare(u: &mut Workspace, r: &gsk::Renderer, s: Pt, name: &str) -> (f64, f64) {
    let px = s.map(|v| (v * u.scale).round());
    let (w, h) = (px[0] as i32, px[1] as i32);
    let mut want = ImageSurface::create(Format::Rgb24, w, h).unwrap();
    want.set_device_scale(u.scale, u.scale);
    u.board.images.gpu = false;
    u.paint(&Context::new(&want).unwrap(), s);
    want.flush();
    let node = node(u, s, true);
    let texture = frame(r, &node, px);
    let mut got = vec![0; (w * h * 4) as usize];
    texture.download(&mut got, w as usize * 4);
    if std::env::var_os("REFDESK_SAVE_FRAMES").is_some() {
        texture.save_to_png(format!("target/gpu-{name}.png")).unwrap();
        let mut file = std::fs::File::create(format!("target/cairo-{name}.png")).unwrap();
        want.write_to_png(&mut file).unwrap();
    }
    let want = want.data().unwrap();
    let (mut sum, mut bad) = (0u64, 0);
    for (a, b) in want.chunks_exact(4).zip(got.chunks_exact(4)) {
        let d = (0..3).map(|n| a[n].abs_diff(b[n]) as u64);
        sum += d.clone().sum::<u64>();
        bad += (d.max().unwrap() > 48) as u64;
    }
    let n = (w * h) as f64;
    (sum as f64 / n / 3., bad as f64 / n)
}

#[test]
#[ignore = "Requires a GTK display; shows no window"]
fn gpu_and_cairo_draw_the_same_board() {
    let (surface, r) = renderer();
    let dir = tempfile::tempdir().unwrap();
    let mut u = study(dir.path());
    let s = [700., 520.];
    let mut worst: Vec<String> = vec![];
    for scale in [1., 1.25, 2.] {
        for zoom in [0.23, 1., 1.7] {
            for mode in ["plain", "grid", "selected", "crop"] {
                u.scale = scale;
                u.board.doc.view = View {
                    center: [270.3, 215.7],
                    zoom,
                };
                u.grid = mode == "grid";
                u.board.selection.clear();
                u.cropping = None;
                match mode {
                    "selected" => u.action(SelectAll).unwrap(),
                    "crop" => {
                        u.board.selection = vec![u.board.doc.items[4].id];
                        u.action(Crop).unwrap();
                    }
                    _ => {}
                }
                let name = format!("{mode}-{zoom}x-at-{scale}");
                let (mean, bad) = compare(&mut u, &r, s, &name);
                println!("{name}: mean {mean:.2}, different {:.2}%", bad * 100.);
                if mean > 1.5 || bad > 0.01 {
                    worst.push(name);
                }
            }
        }
    }
    // Enough images to be drawn as a single picture.
    let mut item = u.board.doc.items[0].clone();
    for n in 0..1200 {
        item.id = u.board.alloc();
        item.bounds = [(n % 40) as f64 * 70., (n / 40) as f64 * 50., 60., 40.];
        u.board.doc.items_mut().insert(n, item.clone());
    }
    for (scale, center) in [(1., [1400., 750.]), (1.25, [1300.3, 650.7])] {
        u.scale = scale;
        (u.grid, u.cropping) = (false, None);
        u.board.selection.clear();
        u.board.doc.view = View { center, zoom: 0.25 };
        // The zoom has to settle first.
        for n in 0..2 {
            let (mean, bad) = compare(&mut u, &r, s, &format!("crowd-{n}-at-{scale}"));
            println!("crowd {n} at {scale}: mean {mean:.2}, different {:.2}%", bad * 100.);
            if mean > 1.5 || bad > 0.01 {
                worst.push(format!("crowd {n} at {scale}"));
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        assert!(u.layers.crowded());
    }
    teardown(surface, r);
    assert!(worst.is_empty(), "{worst:?}");
}

/// Frame cost including what GTK does with it: replaying or uploading, and
/// drawing. Unlike `stress_render`, which stops when Cairo is done.
#[test]
#[ignore = "Set REFDESK_STRESS_PROJECT to a generated .refdesk board; needs a GTK display"]
fn gpu_benchmark() {
    let root = PathBuf::from(std::env::var_os("REFDESK_STRESS_PROJECT").unwrap());
    let (surface, r) = renderer();
    for (s, scale) in [([1920., 1080.], 1.), ([1920., 1080.], 2.)] {
        for gpu in [false, true] {
            let mut u = Workspace::new(Board::open(root.clone()).unwrap());
            u.board.doc.items_mut().truncate(limit());
            u.scale = scale;
            u.board.screen = s;
            u.board.images.gpu = gpu;
            u.board.images.background(&u.board.storage);
            u.board.focus(None).unwrap();
            let fit = u.board.doc.view;
            for (label, zoom, notes, pan) in [
                ("whole board, pan", 1., false, true),
                ("whole board, zoom", 1., false, false),
                ("whole board + ink, pan", 1., true, true),
                ("medium, pan", 5., false, true),
                ("detail, pan", 1. / fit.zoom, false, true),
                ("detail + ink, pan", 1. / fit.zoom, true, true),
            ] {
                let before = u.board.doc.items.clone();
                if notes {
                    ink(&mut u, fit);
                }
                u.board.doc.view = fit;
                u.board.doc.view.zoom *= zoom;
                let view = u.board.doc.view;
                let px = s.map(|v| v * scale);
                // Let every visible image arrive at full detail first.
                for _ in 0..3000 {
                    let n = node(&mut u, s, gpu);
                    drop(n);
                    if u.board.images.settled() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                    u.board.images.pump();
                }
                if pan {
                    u.drag = Some(Drag::Pan(view, [0.; 2]));
                }
                let mut times = vec![];
                let mut last = None;
                for n in 0..100 {
                    let t = (n as f64 * 0.1).sin();
                    if pan {
                        u.board.doc.view.center[0] = view.center[0] + t * 70. / view.zoom;
                    } else {
                        u.board.doc.view.zoom = view.zoom * (1. + 0.2 * t);
                    }
                    let start = Instant::now();
                    let node = node(&mut u, s, gpu);
                    last = Some(frame(&r, &node, px));
                    if n >= 20 {
                        times.push(start.elapsed().as_secs_f64() * 1000.);
                    }
                }
                drop(last);
                u.drag = None;
                u.board.doc.items = before;
                times.sort_by(f64::total_cmp);
                println!(
                    "{:>4}p {:5} {label:24} median {:6.2} ms, p95 {:6.2} ms",
                    px[1],
                    if gpu { "GPU" } else { "Cairo" },
                    times[40],
                    times[75]
                );
            }
        }
    }
    teardown(surface, r);
}
fn limit() -> usize {
    std::env::var("REFDESK_STRESS_ITEMS").map_or(usize::MAX, |n| n.parse().unwrap())
}
/// A few marks and notes across what the window shows.
fn ink(u: &mut Workspace, fit: View) {
    let [x, y, w, h] = fit.region(u.board.screen);
    let size = w / 300.;
    for n in 0..12 {
        let (a, b) = (x + w * (n as f64 + 0.5) / 13., y + h * (n as f64 % 4. + 0.5) / 5.);
        let id = u.board.alloc();
        let points = vec![[a, b], [a + w * 0.1, b + h * 0.1], [a, b + h * 0.15]];
        let items = u.board.doc.items_mut();
        let stroke = Shape::Stroke { points };
        items.push(Item::path(id, stroke, CORAL.into(), size));
        items.push(Item {
            id: id + 1_000_000,
            bounds: render::note_bounds([a, b], "Check silhouette", size * 3., None, None),
            shape: Shape::Note {
                text: "Check silhouette".into(),
                min_height: None,
            },
            color: "#ffe4a1".into(),
            size: size * 3.,
        });
    }
}
