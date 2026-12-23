use anyhow::Result;
use image::{DynamicImage, ImageFormat};
use refdesk_core::{PackedBoard, Shape, decode};
use serde_json::{Value, json};
use std::io::{Cursor, Write};
use tempfile::NamedTempFile;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn document() -> Value {
    json!({
        "format": "refdesk/1", "next": 2, "revision": 17,
        "view": {"center": [-2, 3], "zoom": 1.5},
        "items": [{"id": 1, "kind": "image", "asset": "ref.png", "name": "Ref",
                   "bounds": [0, 0, 32, 24], "color": "#ffe4a1", "size": 1,
                   "turns": 0, "mirror": false}]
    })
}

fn pack(version: &str, doc: &Value, assets: &[(&str, &[u8])]) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new()?;
    let mut zip = ZipWriter::new(file.as_file_mut());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut put = |name: &str, bytes: &[u8]| -> Result<()> {
        zip.start_file(name, options)?;
        zip.write_all(bytes)?;
        Ok(())
    };
    put("mimetype", b"application/x-refdesk")?;
    for &(name, bytes) in assets {
        put(name, bytes)?;
    }
    put(
        "manifest.json",
        &serde_json::to_vec(&json!({"format": version}))?,
    )?;
    put("board.json", &serde_json::to_vec(doc)?)?;
    put("sketches/paths.json", b"[]")?;
    put("preview.png", b"")?;
    zip.finish()?;
    Ok(file)
}

#[test]
fn loads_original_and_optional_thumbnail_from_workers() -> Result<()> {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<PackedBoard>();
    let file = pack(
        "refdesk-zip/1",
        &document(),
        &[
            ("images/ref.png", b"original"),
            ("thumbnails/ref.png.png", b"thumbnail"),
            ("images/undo.png", b"unused"),
        ],
    )?;
    let board = PackedBoard::open(file.path())?;
    assert_eq!(board.revision, 17);
    assert_eq!(board.view.center, [-2., 3.]);
    assert_eq!(board.view.zoom, 1.5);
    assert!(matches!(&board.items[0].shape, Shape::Image { asset, .. } if asset == "ref.png"));
    std::thread::scope(|scope| {
        scope.spawn(|| assert_eq!(board.image("ref.png").unwrap(), b"original"));
        scope.spawn(|| assert_eq!(board.thumb("ref.png").unwrap(), b"thumbnail"));
    });
    assert!(board.thumb("undo.png").is_none());
    assert!(board.image("../board.json").is_err());
    Ok(())
}

#[test]
fn rejects_bad_versions_references_ids_and_geometry() -> Result<()> {
    let assets = [("images/ref.png", b"original".as_slice())];
    let file = pack("refdesk-zip/2", &document(), &assets)?;
    assert!(PackedBoard::open(file.path()).is_err());
    for (pointer, value) in [
        ("/format", json!("refdesk/2")),
        ("/items/0/asset", json!("missing.png")),
        ("/items/0/id", json!(0)),
        ("/next", json!(1)),
        ("/items/0/bounds/2", json!(1000001)),
        ("/view/zoom", json!(0)),
    ] {
        let mut doc = document();
        *doc.pointer_mut(pointer).unwrap() = value;
        let file = pack("refdesk-zip/1", &doc, &assets)?;
        assert!(PackedBoard::open(file.path()).is_err(), "{pointer}");
    }
    let mut doc = document();
    let duplicate = doc["items"][0].clone();
    doc["items"].as_array_mut().unwrap().push(duplicate);
    let file = pack("refdesk-zip/1", &doc, &assets)?;
    assert!(PackedBoard::open(file.path()).is_err());
    Ok(())
}

#[test]
fn checks_member_sizes_even_for_unused_thumbnails() -> Result<()> {
    let file = pack(
        "refdesk-zip/1",
        &document(),
        &[
            ("images/ref.png", b"original"),
            ("thumbnails/unused.png.png", &vec![0; (2 << 20) + 1]),
        ],
    )?;
    assert!(PackedBoard::open(file.path()).is_err());
    Ok(())
}

#[test]
fn decode_limits_image_dimensions() -> Result<()> {
    for width in [20000, 20001] {
        let mut png = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(width, 1).write_to(&mut png, ImageFormat::Png)?;
        assert_eq!(decode(png.get_ref()).is_ok(), width == 20000);
    }
    Ok(())
}
