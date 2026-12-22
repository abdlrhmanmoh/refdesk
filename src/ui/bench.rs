//! Opt-in canvas benchmarks; see README.
use super::*;

#[test]
#[ignore = "Measure steady-state canvas CPU rendering; run with --release --ignored --nocapture"]
fn pan_benchmark() {
    let root = std::env::temp_dir().join(format!("refdesk-perf-{}", std::process::id()));
    let mut u = Workspace::new(Board::open(root.clone()).unwrap());
    let path = root.join("images/1.png");
    image::load_from_memory(include_bytes!("../../examples/camera.png"))
        .unwrap()
        .resize_exact(2040, 3154, image::imageops::FilterType::Nearest)
        .save(&path)
        .unwrap();
    u.board.doc.items.push(Item {
        id: 1,
        bounds: [-275., -425., 550., 850.],
        size: 1.,
        color: CORAL.into(),
        shape: Shape::Image {
            asset: "1.png".into(),
            name: "camera".into(),
            source: None,
            pixels: None,
            turns: 0,
            mirror: false,
            crop: None,
        },
    });
    let surface = cairo::ImageSurface::create(cairo::Format::Rgb24, 1140, 1030).unwrap();
    let c = cairo::Context::new(&surface).unwrap();
    for (z, gray) in [(0.9, false), (0.3, false), (1.8, false), (0.9, true)] {
        u.gray = gray;
        u.board.doc.view.zoom = z;
        let mut times = Vec::new();
        for n in 0..45 {
            u.board.doc.view.center = [n as f64 * 1.25, n as f64 * 0.68];
            let t = Instant::now();
            u.paint(&c, [1140., 1030.]);
            surface.flush();
            if n >= 5 {
                times.push(t.elapsed().as_secs_f64() * 1000.)
            }
        }
        times.sort_by(f64::total_cmp);
        println!(
            "zoom {z} gray {gray} — median {:.2} ms, p95 {:.2} ms",
            times[20], times[37]
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
#[ignore = "Set REFDESK_STRESS_PROJECT to a generated .refdesk board"]
fn stress_render() {
    let root =
        PathBuf::from(std::env::var_os("REFDESK_STRESS_PROJECT").expect("provide test project"));
    let start = Instant::now();
    let mut u = Workspace::new(Board::open(root).unwrap());
    // Notes, strokes and repeated placements of one asset are not cache entries.
    let total = u
        .board
        .doc
        .items
        .iter()
        .filter_map(|i| match &i.shape {
            Shape::Image { asset, .. } => Some(asset.as_str()),
            _ => None,
        })
        .collect::<std::collections::HashSet<_>>()
        .len();
    let screen = [1140., 1030.];
    u.board.screen = screen;
    u.board.focus(None).unwrap();
    println!(
        "{total} distinct assets, manifest open {:.2}ms",
        start.elapsed().as_secs_f64() * 1000.
    );
    let surface = cairo::ImageSurface::create(cairo::Format::Rgb24, 1140, 1030).unwrap();
    let c = cairo::Context::new(&surface).unwrap();
    u.board.images.background(&u.board.storage);
    let start = Instant::now();
    u.paint(&c, screen);
    while u.board.images.len() < total {
        assert!(
            start.elapsed().as_secs() < 30,
            "previews did not settle: {} of {}",
            u.board.images.len(),
            total
        );
        if u.board.images.pump() {
            u.paint(&c, screen)
        } else {
            std::thread::sleep(Duration::from_millis(1))
        }
    }
    println!(
        "All {total} previews resident {:.2}s",
        start.elapsed().as_secs_f64()
    );
    let fit = u.board.doc.view;
    for (label, z) in [
        ("overview", fit.zoom),
        ("medium", fit.zoom * 5.),
        ("detail", 1.),
    ] {
        u.board.doc.view = fit;
        u.board.doc.view.zoom = z;
        let mut times = vec![];
        for n in 0..90 {
            u.board.doc.view.center[0] = fit.center[0] + ((n as f64) * 0.1).sin() * 70. / z;
            let t = Instant::now();
            u.board.images.pump();
            u.paint(&c, screen);
            surface.flush();
            if n >= 10 {
                times.push(t.elapsed().as_secs_f64() * 1000.)
            }
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{label} median {:.2} ms, p95 {:.2} ms",
            times[40], times[75]
        );
    }
}
