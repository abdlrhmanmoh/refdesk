//! On-screen complement to gpu_benchmark. No application session or autosaves.
use super::*;
use std::cell::Cell;

struct Frame {
    tick: Instant,
    timing: Option<gdk::FrameTimings>,
}

fn report(label: &str, frames: &[Frame]) {
    let mut ticks = vec![];
    let mut presented = vec![];
    for pair in frames.windows(2) {
        ticks.push((pair[1].tick - pair[0].tick).as_secs_f64() * 1000.);
        // Not all backends supply presentation timestamps. Never bridge gaps
        // or treat a predicted presentation time as a measured one.
        let time = |f: &Frame| {
            f.timing
                .as_ref()
                .filter(|t| t.is_complete())
                .map_or(0, |t| t.presentation_time())
        };
        let (a, b) = (time(&pair[0]), time(&pair[1]));
        if a > 0 && b > a {
            presented.push((b - a) as f64 / 1000.);
        }
    }
    for (source, mut times) in [("tick", ticks), ("presentation", presented)] {
        times.sort_by(f64::total_cmp);
        let n = times.len();
        if n == 0 {
            println!("{label} {source}: unavailable");
            continue;
        }
        println!(
            "{label} {source} ({n}/{}): median {:.2}, p95 {:.2}, max {:.2} ms",
            frames.len() - 1,
            times[n / 2],
            times[(95 * n).div_ceil(100) - 1],
            times[n - 1]
        );
    }
}

#[test]
#[ignore = "Opens a fullscreen GTK window on REFDESK_STRESS_PROJECT"]
fn frame_pacing() -> Result<()> {
    gtk::init()?;
    let path = PathBuf::from(std::env::var_os("REFDESK_STRESS_PROJECT").expect("provide a board"));
    let mut board = crate::project::open(&path)?;
    ensure!(!board.doc.items.is_empty(), "use a populated board");
    board.images.background(&board.storage);
    let state = Rc::new(RefCell::new(Workspace::new(board)));
    let area = canvas::new(&state);
    let win = gtk::Window::builder()
        .title("Refdesk frame pacing")
        .child(&area)
        .build();
    let pending = Rc::new(Cell::new(None));
    let next = pending.clone();
    area.add_tick_callback(move |area, clock| {
        next.set(Some(Frame {
            tick: Instant::now(),
            timing: clock.current_timings(),
        }));
        area.queue_draw();
        glib::ControlFlow::Continue
    });
    win.fullscreen();
    win.present();
    // Wake the blocking event loop even if the compositor stops issuing ticks.
    let watchdog = glib::timeout_add_local(Duration::from_secs(1), || glib::ControlFlow::Continue);
    let ctx = glib::MainContext::default();
    let advance = || -> Result<Frame> {
        let start = Instant::now();
        loop {
            ctx.iteration(true);
            ensure!(win.is_visible(), "window closed");
            ensure!(start.elapsed().as_secs() < 10, "no frame for 10 seconds");
            if let Some(frame) = pending.take() {
                return Ok(frame);
            }
        }
    };
    for _ in 0..10 {
        advance()?;
    }
    let size = [area.width() as f64, area.height() as f64];
    let scale = state.borrow().scale;
    println!(
        "{} {} {:.0}×{:.0} px at {scale}×, {} items",
        area.display().type_().name(),
        win.renderer().unwrap().type_().name(),
        size[0] * scale,
        size[1] * scale,
        state.borrow().board.doc.items.len()
    );
    const WARMUP: usize = 30;
    const INTERVALS: usize = 120;
    const DRAIN: usize = 10;
    for gpu in [false, true] {
        let fit = {
            let mut u = state.borrow_mut();
            u.gpu = gpu;
            u.board.screen = size;
            u.board.focus(None)?;
            u.board.doc.view
        };
        for motion in ["pan", "zoom"] {
            let mut frames = Vec::with_capacity(INTERVALS + 1);
            let start = Instant::now();
            let mut n = 0;
            while n <= WARMUP + INTERVALS + DRAIN {
                {
                    let mut u = state.borrow_mut();
                    u.board.images.pump();
                    let t = (std::f64::consts::TAU * n as f64 / 60.).sin();
                    let mut view = fit;
                    if motion == "pan" {
                        u.drag = Some(Drag::Pan(fit, [0.; 2]));
                        view.center[0] += t * 70. / fit.zoom;
                    } else {
                        u.drag = None;
                        view.zoom *= 1. + 0.2 * t;
                    }
                    u.board.doc.view = view;
                }
                let frame = advance()?;
                let u = state.borrow();
                ensure!(u.board.screen == size && u.scale == scale, "canvas resized");
                ensure!(
                    u.board.images.gpu == gpu,
                    "GPU path unavailable or fell back to Cairo"
                );
                if n == 0 && !u.board.images.settled() {
                    ensure!(start.elapsed().as_secs() < 30, "previews did not settle");
                    continue;
                }
                // Warm up, sample two full cycles, then let feedback arrive.
                if (WARMUP..=WARMUP + INTERVALS).contains(&n) {
                    frames.push(frame);
                }
                n += 1;
            }
            let path = if gpu { "GPU" } else { "Cairo" };
            report(&format!("{path} {motion}"), &frames);
        }
    }
    watchdog.remove();
    win.close();
    Ok(())
}
