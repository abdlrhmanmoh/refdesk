use super::*;
use refdesk_core::{Picture, Shape};

fn picture(id: u64, asset: &str) -> Item {
    Item::new(
        id,
        Shape::Image(Picture {
            asset: asset.into(),
            ..Picture::default()
        }),
        [0., 0., 10., 10.],
        "#ffffff",
        1.,
    )
}

#[test]
fn files_of_holds_a_shared_picture_once() {
    let items = [
        picture(1, "b.jpg"),
        picture(2, "a.jpg"),
        picture(3, "b.jpg"),
    ];
    let files = files_of(items.iter());
    assert_eq!(
        files.iter().collect::<Vec<_>>(),
        [
            &(AssetKind::Image, "a.jpg".to_string()),
            &(AssetKind::Image, "b.jpg".to_string()),
        ]
    );
}

/// As on a USB stick with exFAT under Windows.
#[cfg(target_os = "linux")]
#[test]
fn a_disk_that_replaces_no_open_file_can_be_saved_to() {
    use platform::stubborn::HERE;
    let dir = tempfile::tempdir().unwrap();
    // As `/proc` names what is open.
    let root = dir.path().canonicalize().unwrap().join("Study.refdesk");
    create(&root, &Board::open(dir.path().join("empty")).unwrap()).unwrap();
    let mut board = Board::open(root.clone()).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    let pixels = image::RgbImage::new(4, 4);
    pixels.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let add = |board: &mut Board| {
        let items = assets::import_bytes(&board.storage, "a.png", png.get_ref(), None).unwrap();
        let key = items[0].asset().unwrap().1.to_owned();
        board.add_new(items, None).map(|_| key)
    };
    let shown = |storage: &Storage, key: &str| storage.bytes(AssetKind::Image, key).unwrap();
    HERE.set(true);
    let first = add(&mut board).unwrap();
    // One who was reading goes on reading.
    let Storage::Packed(package) = &board.storage else {
        unreachable!()
    };
    let reading = package.index();
    let second = add(&mut board).unwrap();
    assert!(reading.bytes(AssetKind::Image, &first).is_ok());
    drop(reading);
    for key in [&first, &second] {
        assert_eq!(&shown(&board.storage, key), png.get_ref());
    }

    // Someone else has it open: the save fails, and everything is as before.
    let other = File::open(&root).unwrap();
    assert!(add(&mut board).is_err());
    assert_eq!(&shown(&board.storage, &first), png.get_ref());
    drop(other);
    add(&mut board).unwrap();
    assert_eq!(Board::open_read_only(&root).unwrap().doc.items.len(), 3);
}
