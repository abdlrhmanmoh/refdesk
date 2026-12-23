//! Times every build and, given a folder, writes the GLB files there.
use refdesk_figure::{Build, glb};
use std::time::Instant;

fn main() {
    let out = std::env::args().nth(1);
    for build in Build::ALL {
        let mut best = f64::INFINITY;
        let mut bytes = Vec::new();
        for _ in 0..9 {
            let t = Instant::now();
            bytes = glb(build);
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        }
        println!("{:7} {best:6.1} ms  {} bytes", build.name(), bytes.len());
        if let Some(dir) = &out {
            let path = std::path::Path::new(dir).join(format!("{}.glb", build.name()));
            std::fs::write(path, bytes).expect("writing the GLB");
        }
    }
}
