//! The small network (U2-Net p) that finds the subject of a picture.

use crate::CutError;
use anyhow::{Result, anyhow, bail};
use image::RgbaImage;
use rten::Model;
use rten_tensor::prelude::*;
use rten_tensor::{NdTensorView, Tensor};
use std::sync::OnceLock;

/// The picture the network looks at, and its answer, are this wide and high.
pub const SIDE: usize = 320;

static MODEL: &[u8] = include_bytes!("../model/subject.onnx");

fn model() -> Result<&'static Model> {
    static LOADED: OnceLock<Result<Model, String>> = OnceLock::new();
    LOADED
        .get_or_init(|| Model::load_static_slice(MODEL).map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| anyhow!("The background tool could not be loaded: {e}"))
}

/// How much each place belongs to the subject, 0 to 1, row by row. `small` is
/// the picture squeezed to `SIDE` by `SIDE`; `turns` is how it is shown.
pub fn find(small: &RgbaImage, turns: u8) -> Result<Vec<f32>> {
    const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
    const DEVIATION: [f32; 3] = [0.229, 0.224, 0.225];
    let pixels = small.as_raw();
    let top = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| &p[..3])
        .fold(1u8, |top, &v| top.max(v)) as f32;
    let mut input = vec![0f32; 3 * SIDE * SIDE];
    for (n, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let at = turned(n % SIDE, n / SIDE, turns);
        for c in 0..3 {
            input[c * SIDE * SIDE + at] = (p[c] as f32 / top - MEAN[c]) / DEVIATION[c];
        }
    }

    let model = model()?;
    let view = NdTensorView::from_data([1, 3, SIDE, SIDE], &input[..]);
    // The first output is the network's combined answer.
    let [answer] = model.run_n(
        vec![(model.input_ids()[0], view.as_dyn().into())],
        [model.output_ids()[0]],
        None,
    )?;
    let answer: Tensor<f32> = answer.try_into()?;
    let answer = answer.to_vec();
    if answer.len() != SIDE * SIDE {
        bail!("The background tool gave an answer of the wrong size");
    }
    let (low, high) = answer
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), &v| {
            (low.min(v), high.max(v))
        });
    // Also catches an answer that is the same everywhere, or not a number.
    if !matches!(high.partial_cmp(&low), Some(std::cmp::Ordering::Greater)) || high < 0.3 {
        bail!(CutError::NoSubject);
    }
    Ok((0..SIDE * SIDE)
        .map(|n| (answer[turned(n % SIDE, n / SIDE, turns)] - low) / (high - low))
        .collect())
}

/// Where the pixel at (x, y) is after `turns` quarter turns clockwise.
fn turned(x: usize, y: usize, turns: u8) -> usize {
    let last = SIDE - 1;
    let (u, v) = match turns % 4 {
        0 => (x, y),
        1 => (last - y, x),
        2 => (last - x, last - y),
        _ => (y, last - x),
    };
    v * SIDE + u
}
