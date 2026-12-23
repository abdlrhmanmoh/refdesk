//! Real GPU readback through the same pipeline used for interactive viewing.
use anyhow::Result;
use image::{ImageFormat, Rgb, RgbImage};
use serde_json::json;
use std::{
    fs,
    io::{Cursor, Write},
    process::Command,
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

#[test]
#[ignore = "Opens a native GPU window for a single capture"]
fn mixed_board_capture() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("Study.refdesk");
    let capture = tmp.path().join("frame.png");
    let mut original = Cursor::new(Vec::new());
    // The left half is discarded by the crop. The right half has four quadrants.
    let colors = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]];
    RgbImage::from_fn(128, 64, |x, y| {
        if x < 64 {
            return Rgb([0, 0, 0]);
        }
        Rgb(colors[usize::from(x >= 96) + 2 * usize::from(y >= 32)])
    })
    .write_to(&mut original, ImageFormat::Png)?;
    let doc = json!({"format":"refdesk/1", "next":4, "revision":1,
    "view":{"center":[0,0],"zoom":1},"items":[
        {"id":1,"kind":"image","asset":"colors.png","name":"Base", "bounds":[0,0,100,100],
         "turns":1,"mirror":true,"crop":[0.5,0,0.5,1],"color":"#ffffff","size":1},
        {"id":2,"kind":"note","text":"under","bounds":[32,32,36,36],"size":4,"color":"#ff00ff"},
        {"id":3,"kind":"image","asset":"colors.png","name":"Top", "bounds":[42,42,16,16],
         "turns":0,"mirror":false,"crop":[0.51,0.02,0.2,0.4],"color":"#ffffff","size":1}
    ]});
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut put = |key: &str, bytes: &[u8]| -> Result<()> {
        zip.start_file(
            key,
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )?;
        zip.write_all(bytes)?;
        Ok(())
    };
    put("mimetype", b"application/x-refdesk")?;
    put("images/colors.png", original.get_ref())?;
    put("manifest.json", br#"{"format":"refdesk-zip/1"}"#)?;
    put("board.json", &serde_json::to_vec(&doc)?)?;
    put("sketches/paths.json", b"[]")?;
    put("preview.png", b"")?;
    let bytes = zip.finish()?.into_inner();
    fs::write(&path, &bytes)?;
    let status = Command::new(env!("CARGO_BIN_EXE_refdesk-native"))
        .arg(&path)
        .arg("--capture")
        .arg(&capture)
        .status()?;
    assert!(status.success());
    assert_eq!(fs::read(path)?, bytes);
    let image = image::open(capture)?.to_rgb8();
    let (x, y) = (image.width() / 2, image.height() / 2);
    let d = x.min(y) / 2;
    // Clockwise then mirror is a transpose. The centered image must also
    // occlude the intervening note instead of being drawn behind it.
    for (x, y, expected) in [
        (x - d, y - d, 0),
        (x + d, y - d, 2),
        (x - d, y + d, 1),
        (x + d, y + d, 3),
        (x, y, 0),
    ] {
        assert_eq!(
            image.get_pixel(x, y).0,
            colors[expected],
            "sample ({x},{y})"
        );
    }
    Ok(())
}
