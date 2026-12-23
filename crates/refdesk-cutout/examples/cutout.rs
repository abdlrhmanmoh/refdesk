//! Cuts a picture out, times it and the brush, and writes the result over green
//! so that it can be looked at:
//! `cargo run --release -p refdesk-cutout --example cutout -- photo.jpg out-folder`

use anyhow::{Context, Result};
use image::{Rgba, RgbaImage, imageops};
use refdesk_cutout::{Cancel, Mask, cut};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

fn main() -> Result<()> {
    let mut arguments = std::env::args().skip(1);
    let input = PathBuf::from(arguments.next().context("which picture?")?);
    let out = PathBuf::from(arguments.next().context("which folder for the results?")?);
    let picture = image::open(&input)?.to_rgba8();
    let name = input.file_stem().context("a file")?.to_string_lossy();
    println!(
        "{name}: {} x {}, {} MB in memory after decoding",
        picture.width(),
        picture.height(),
        peak_megabytes()
    );

    let mut result = None;
    for run in 0..4 {
        // Only one result is held at a time, as in the window.
        drop(result.take());
        let start = Instant::now();
        result = Some(cut(&picture, &Cancel::new())?);
        println!(
            "  cut {run}: {:.1} ms{}",
            start.elapsed().as_secs_f64() * 1e3,
            if run == 0 {
                " (includes loading the model)"
            } else {
                ""
            }
        );
    }
    let result = result.context("cut")?;
    println!("  {:?}, {:?}", result.method, result.rect);
    println!("  peak memory {} MB", peak_megabytes());
    write(
        &result.image,
        out.join(format!("{name}-cut.png")),
        result.rect,
    )?;

    let original = Arc::new(picture);
    let start = Instant::now();
    let mut mask = Mask::new(original.clone(), result.image)?;
    println!("  brush: opened in {:.1} ms", milliseconds(start));
    let (w, h) = (original.width() as f32, original.height() as f32);
    for radius in [w / 200.0, w / 40.0, w / 10.0] {
        let step = radius / 2.0;
        let (mut total, mut worst, segments) = (0.0, 0f64, 40);
        for n in 0..segments {
            let from = (w * 0.2 + n as f32 * step, h * 0.5 + n as f32 * step * 0.3);
            let to = (from.0 + step, from.1 + step * 0.3);
            let start = Instant::now();
            mask.erase(from, to, radius);
            let took = milliseconds(start);
            total += took;
            worst = worst.max(took);
        }
        let start = Instant::now();
        mask.end_stroke();
        let ended = milliseconds(start);
        let start = Instant::now();
        mask.undo();
        println!(
            "  brush radius {radius:.0}: {:.2} ms a segment (worst {worst:.2}), end {ended:.2} ms, undo {:.2} ms",
            total / segments as f64,
            milliseconds(start)
        );
    }
    let start = Instant::now();
    let bounds = mask.bounds();
    println!("  bounds in {:.1} ms: {bounds:?}", milliseconds(start));

    // One stroke of each kind to look at.
    mask.keep((w * 0.72, h * 0.08), (w * 0.85, h * 0.2), w / 25.0);
    mask.end_stroke();
    mask.erase((w * 0.3, h * 0.75), (w * 0.6, h * 0.85), w / 25.0);
    let rect = mask.bounds().context("something left")?;
    write(mask.picture(), out.join(format!("{name}-brush.png")), rect)?;
    println!("  peak memory with the brush {} MB", peak_megabytes());
    Ok(())
}

fn milliseconds(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

/// Over green, with the trimmed rectangle outlined, at most 1024 wide.
fn write(picture: &RgbaImage, path: PathBuf, rect: refdesk_cutout::Rect) -> Result<()> {
    let mut over =
        RgbaImage::from_pixel(picture.width(), picture.height(), Rgba([0, 200, 90, 255]));
    imageops::overlay(&mut over, picture, 0, 0);
    let thick = (picture.width() / 500).max(1);
    for (x, y, p) in over.enumerate_pixels_mut() {
        let inside = (rect.x..rect.x + rect.width).contains(&x)
            && (rect.y..rect.y + rect.height).contains(&y);
        let edge = x < rect.x + thick
            || y < rect.y + thick
            || x + thick >= rect.x + rect.width
            || y + thick >= rect.y + rect.height;
        if inside && edge {
            *p = Rgba([255, 0, 255, 255]);
        }
    }
    if over.width() > 1024 {
        let height = over.height() * 1024 / over.width();
        over = imageops::resize(&over, 1024, height, imageops::FilterType::Triangle);
    }
    over.save(path)?;
    Ok(())
}

/// The most memory this program has had resident (Linux).
fn peak_megabytes() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok())
        .map_or(0, |kb| kb / 1024)
}
