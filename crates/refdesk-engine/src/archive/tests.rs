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
