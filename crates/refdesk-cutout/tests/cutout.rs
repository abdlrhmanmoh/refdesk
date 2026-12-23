use image::{Rgba, RgbaImage, imageops};
use refdesk_cutout::{Cancel, Cut, CutError, Mask, Method, Rect, View, cut, cut_view};
use std::sync::Arc;

fn astronaut() -> RgbaImage {
    image::load_from_memory(include_bytes!("fixtures/astronaut.jpg"))
        .unwrap()
        .to_rgba8()
}

fn alpha(image: &RgbaImage, u: f32, v: f32) -> u8 {
    let x = (u * image.width() as f32) as u32;
    let y = (v * image.height() as f32) as u32;
    image.get_pixel(x, y)[3]
}

fn error(result: anyhow::Result<Cut>) -> CutError {
    *result.unwrap_err().downcast_ref::<CutError>().unwrap()
}

/// The mean difference of the alpha from the web version's mask, at 128 by 128,
/// and how many of those cells are badly off.
fn against_reference(image: &RgbaImage) -> (f64, usize) {
    let want = image::load_from_memory(include_bytes!("fixtures/astronaut-mask.png"))
        .unwrap()
        .to_luma8();
    let (mut sum, mut bad) = (0.0, 0);
    for (x, y, p) in want.enumerate_pixels() {
        let block = imageops::crop_imm(image, x * 4, y * 4, 4, 4).to_image();
        let mean = block.pixels().map(|p| p[3] as f64).sum::<f64>() / 16.0;
        let difference = (mean - p[0] as f64).abs();
        sum += difference;
        bad += (difference > 64.0) as usize;
    }
    (sum / (128.0 * 128.0), bad)
}

#[test]
fn a_photo_is_cut_as_the_web_version_does() {
    let photo = astronaut();
    let got = cut(&photo, &Cancel::new()).unwrap();
    assert_eq!(got.method, Method::Subject);
    let (mean, bad) = against_reference(&got.image);
    assert!(mean < 1.0 && bad < 10, "mean {mean}, {bad} cells badly off");
    // The rectangle the web code trims this to.
    assert_eq!(
        got.rect,
        Rect {
            x: 0,
            y: 8,
            width: 512,
            height: 504
        }
    );
    let image = &got.image;
    assert!(alpha(image, 0.44, 0.24) > 245, "face");
    assert!(alpha(image, 0.45, 0.8) > 245, "suit");
    assert!(alpha(image, 0.75, 0.1) < 10, "wall");
    assert!(alpha(image, 0.03, 0.03) < 10, "corner");
    let soft = imageops::crop_imm(image, 128, 0, 256, 200)
        .to_image()
        .pixels()
        .filter(|p| (20..235).contains(&p[3]))
        .count();
    assert!(soft > 300, "the edge around the hair is soft: {soft}");
    for (cut, was) in image.pixels().zip(photo.pixels()) {
        match cut[3] {
            0 => assert_eq!(cut.0, [0; 4], "nothing of the background is left"),
            255 => assert_eq!(cut, was, "solid pixels are the original's"),
            _ => {}
        }
    }
}

#[test]
fn a_turned_picture_is_looked_at_the_way_it_is_shown() {
    // The file lies on its side and the board turns it a quarter clockwise.
    let file = imageops::rotate270(&astronaut());
    let view = View {
        within: None,
        turns: 1,
    };
    let got = cut_view(&file, view, &Cancel::new()).unwrap();
    let upright = imageops::rotate90(&got.image);
    let (mean, _) = against_reference(&upright);
    assert!(mean < 3.0, "mean {mean}");
}

#[test]
fn a_cropped_picture_is_cut_within_the_crop() {
    let photo = astronaut();
    let within = Rect {
        x: 50,
        y: 0,
        width: 400,
        height: 460,
    };
    let view = View {
        within: Some(within),
        turns: 0,
    };
    let got = cut_view(&photo, view, &Cancel::new()).unwrap();
    assert_eq!(got.image.dimensions(), photo.dimensions());
    let outside = got
        .image
        .enumerate_pixels()
        .filter(|&(x, y, _)| !(50..450).contains(&x) || y >= 460);
    assert!(outside.clone().count() > 0 && outside.into_iter().all(|(.., p)| p[3] == 0));
    assert!(got.rect.x >= 50 && got.rect.x + got.rect.width <= 450);
    assert!(got.rect.y + got.rect.height <= 460);
    assert!(alpha(&got.image, 0.44, 0.24) > 245);
}

/// White with a red disc that has a white hole.
fn ring() -> RgbaImage {
    RgbaImage::from_fn(400, 300, |x, y| {
        let d = ((x as f32 - 199.5).powi(2) + (y as f32 - 149.5).powi(2)).sqrt();
        let cover = (90.5 - d).clamp(0.0, 1.0) * (d - 29.5).clamp(0.0, 1.0);
        let c = |ink: f32| (ink * cover + 255.0 * (1.0 - cover)).round() as u8;
        Rgba([c(192.0), c(48.0), c(32.0), 255])
    })
}

#[test]
fn a_plain_background_goes_by_its_colour() {
    let got = cut(&ring(), &Cancel::new()).unwrap();
    assert_eq!(got.method, Method::Plain);
    assert_eq!(got.image.get_pixel(8, 6).0, [0; 4]);
    assert_eq!(got.image.get_pixel(140, 150).0, [192, 48, 32, 255]);
    assert_eq!(
        got.image.get_pixel(200, 150)[3],
        255,
        "enclosed parts stay, even in the background's colour"
    );
    let soft: Vec<_> = got
        .image
        .enumerate_pixels()
        .filter(|&(x, y, p)| {
            (x as f32 - 200.0).hypot(y as f32 - 150.0) > 60.0 && (21..250).contains(&p[3])
        })
        .collect();
    let pale = soft.iter().filter(|(.., p)| p[1] > 110).count();
    assert!(
        soft.len() > 100 && pale * 50 < soft.len(),
        "{pale} of {} soft pixels are pale",
        soft.len()
    );
    // 90 pixels of radius around the middle, and 1.2 percent of room.
    assert_eq!(
        got.rect,
        Rect {
            x: 105,
            y: 55,
            width: 190,
            height: 190
        }
    );
}

#[test]
fn transparency_that_was_there_stays() {
    // A see-through mark on an opaque plain background keeps its own alpha.
    let mut picture = ring();
    for (x, y, p) in picture.enumerate_pixels_mut() {
        if (190..210).contains(&x) && (65..85).contains(&y) {
            p[3] = 100;
        }
    }
    let got = cut(&picture, &Cancel::new()).unwrap();
    assert_eq!(got.image.get_pixel(200, 75)[3], 100);

    // A picture that was already cut out has no border colour to go by, and
    // the network keeps its subject without bringing anything back.
    let once = cut(&astronaut(), &Cancel::new()).unwrap().image;
    match cut(&once, &Cancel::new()) {
        Ok(twice) => {
            assert_eq!(twice.method, Method::Subject);
            for (a, b) in once.pixels().zip(twice.image.pixels()) {
                assert!(b[3] <= a[3]);
            }
            assert!(alpha(&twice.image, 0.44, 0.24) > 245);
        }
        Err(e) => assert_eq!(e.downcast_ref(), Some(&CutError::NothingToRemove)),
    }

    // Wholly transparent: there is nothing to find, whatever hides under it.
    let empty = RgbaImage::from_pixel(64, 48, Rgba([200, 30, 90, 0]));
    assert_eq!(error(cut(&empty, &Cancel::new())), CutError::NoSubject);
}

#[test]
fn nothing_to_cut_is_an_error_to_show() {
    let flat = RgbaImage::from_pixel(400, 300, Rgba([68, 85, 102, 255]));
    let e = cut(&flat, &Cancel::new()).unwrap_err();
    assert_eq!(e.to_string(), "No clear subject was found in this picture");
}

#[test]
fn tiny_and_thin_pictures_do_no_harm() {
    let noise = |w, h| {
        RgbaImage::from_fn(w, h, |x, y| {
            let v = (x.wrapping_mul(97) ^ y.wrapping_mul(131)) as u8;
            Rgba([v, v.wrapping_mul(3), v.wrapping_mul(7), 255])
        })
    };
    for (w, h) in [(0, 0), (1, 1), (1, 900), (900, 1)] {
        let got = cut(&noise(w, h), &Cancel::new());
        assert_eq!(error(got), CutError::NoSubject, "{w} by {h}");
    }
    for (w, h) in [(2, 2), (2, 5000), (5000, 2), (3, 3), (40, 7)] {
        for picture in [noise(w, h), RgbaImage::from_pixel(w, h, Rgba([9; 4]))] {
            if let Ok(got) = cut(&picture, &Cancel::new()) {
                assert_eq!(got.image.dimensions(), (w, h));
                assert!(got.rect.x + got.rect.width <= w && got.rect.y + got.rect.height <= h);
            }
        }
    }
    // A thin strip with something on it is cut by colour.
    let mut strip = RgbaImage::from_pixel(600, 5, Rgba([255; 4]));
    for x in 200..400 {
        strip.put_pixel(x, 2, Rgba([0, 0, 0, 255]));
    }
    let got = cut(&strip, &Cancel::new());
    if let Ok(got) = got {
        assert_eq!(got.image.get_pixel(300, 2)[3], 255);
    }
    // A crop that reaches outside the picture is held to it.
    let view = View {
        within: Some(Rect {
            x: 500,
            y: 500,
            width: u32::MAX,
            height: u32::MAX,
        }),
        turns: 7,
    };
    assert_eq!(
        error(cut_view(&ring(), view, &Cancel::new())),
        CutError::NoSubject
    );
}

#[test]
fn a_cancelled_cut_stops() {
    let cancel = Cancel::new();
    cancel.clone().cancel();
    for picture in [astronaut(), ring()] {
        assert_eq!(error(cut(&picture, &cancel)), CutError::Cancelled);
    }
}

/// A grey "original" and a cut of it that kept the left half.
fn brushed() -> (Arc<RgbaImage>, RgbaImage, Mask) {
    let original = RgbaImage::from_fn(300, 200, |x, y| Rgba([x as u8, y as u8, 90, 255]));
    let cut = RgbaImage::from_fn(300, 200, |x, y| {
        if x < 150 {
            *original.get_pixel(x, y)
        } else {
            Rgba([0; 4])
        }
    });
    let original = Arc::new(original);
    let mask = Mask::new(original.clone(), cut.clone()).unwrap();
    (original, cut, mask)
}

/// Every pixel that differs lies inside `rect`.
fn changed_only_in(before: &RgbaImage, after: &RgbaImage, rect: Rect) {
    for (x, y, p) in after.enumerate_pixels() {
        let inside = (rect.x..rect.x + rect.width).contains(&x)
            && (rect.y..rect.y + rect.height).contains(&y);
        assert!(inside || p == before.get_pixel(x, y), "{x},{y} changed");
    }
}

#[test]
fn the_brush_erases_and_keeps_with_a_soft_edge() {
    let (original, cut, mut mask) = brushed();
    assert!(!mask.changed() && !mask.can_undo());

    let erased = mask.erase((40.0, 100.0), (100.0, 100.0), 20.0).unwrap();
    changed_only_in(&cut, mask.picture(), erased);
    assert!(erased.width < 110 && erased.height < 50, "{erased:?}");
    assert_eq!(mask.picture().get_pixel(70, 100).0, [0; 4]);
    assert_eq!(mask.picture().get_pixel(70, 115)[3], 0);
    let edge = mask.picture().get_pixel(70, 120)[3];
    assert!((1..255).contains(&edge), "soft edge: {edge}");
    assert_eq!(mask.picture().get_pixel(70, 125)[3], 255);
    mask.end_stroke();

    let before = mask.picture().clone();
    let kept = mask.keep((220.0, 40.0), (220.0, 160.0), 20.0).unwrap();
    changed_only_in(&before, mask.picture(), kept);
    assert_eq!(
        mask.picture().get_pixel(220, 100),
        original.get_pixel(220, 100)
    );
    let half = mask.picture().get_pixel(240, 100);
    assert!((1..255).contains(&half[3]));
    assert_eq!(
        half.0[..3],
        original.get_pixel(240, 100).0[..3],
        "colour is not darkened by the transparent black under it"
    );

    assert!(mask.undo().is_some());
    assert_eq!(mask.picture().as_raw(), before.as_raw());
    assert!(mask.undo().is_some());
    assert_eq!(mask.picture().as_raw(), cut.as_raw());
    assert!(mask.undo().is_none() && !mask.changed());
}

#[test]
fn segments_of_one_stroke_do_not_build_up() {
    let (_, cut, mut mask) = brushed();
    mask.erase((40.0, 60.0), (120.0, 60.0), 15.0);
    let once = mask.picture().clone();
    for _ in 0..3 {
        mask.erase((40.0, 60.0), (120.0, 60.0), 15.0);
        mask.erase((80.0, 60.0), (80.0, 60.0), 15.0);
    }
    assert_eq!(mask.picture().as_raw(), once.as_raw());
    // The whole stroke is one step, and a second finger takes it back.
    mask.cancel_stroke().unwrap();
    assert_eq!(mask.picture().as_raw(), cut.as_raw());
    assert!(mask.cancel_stroke().is_none());

    // Separate strokes over the same soft edge do add up.
    mask.erase((40.0, 60.0), (120.0, 60.0), 15.0);
    mask.end_stroke();
    let soft = mask.picture().get_pixel(80, 75)[3];
    mask.erase((40.0, 60.0), (120.0, 60.0), 15.0);
    assert!(mask.picture().get_pixel(80, 75)[3] < soft);
}

#[test]
fn strokes_outside_or_senseless_change_nothing() {
    let (_, cut, mut mask) = brushed();
    assert!(mask.erase((-500.0, 10.0), (-400.0, 10.0), 20.0).is_none());
    assert!(mask.erase((10.0, 900.0), (20.0, 900.0), 20.0).is_none());
    assert!(mask.erase((f32::NAN, 1.0), (2.0, 2.0), 3.0).is_none());
    assert!(mask.keep((1.0, 1.0), (2.0, 2.0), f32::INFINITY).is_none());
    assert_eq!(mask.picture().as_raw(), cut.as_raw());
    assert!(!mask.changed());
    // Huge brushes and lines that leave the picture are clipped to it.
    let all = mask.erase((-1e4, -50.0), (1e4, 250.0), 1e9).unwrap();
    assert_eq!((all.width, all.height), (300, 200));
    assert_eq!(mask.bounds(), None, "nothing left");
    assert!(mask.changed());
    assert!(mask.finish().pixels().all(|p| p.0 == [0; 4]));
}

#[test]
fn a_diagonal_stroke_across_tiles_is_complete() {
    let picture = RgbaImage::from_pixel(700, 500, Rgba([200, 100, 50, 255]));
    let mut mask = Mask::new(Arc::new(picture.clone()), picture.clone()).unwrap();
    let (a, b) = ((30.0f32, 20.0f32), (660.0f32, 470.0f32));
    let rect = mask.erase(a, b, 25.0).unwrap();
    changed_only_in(&picture, mask.picture(), rect);
    let along = (b.0 - a.0, b.1 - a.1);
    let length = along.0.hypot(along.1);
    for (x, y, p) in mask.picture().enumerate_pixels() {
        let (px, py) = (x as f32 + 0.5 - a.0, y as f32 + 0.5 - a.1);
        let t = ((px * along.0 + py * along.1) / (length * length)).clamp(0.0, 1.0);
        let d = (px - along.0 * t).hypot(py - along.1 * t);
        // The soft edge reaches 2 pixels to either side at this size.
        if d < 22.9 {
            assert_eq!(p[3], 0, "{x},{y}");
        } else if d > 27.1 {
            assert_eq!(p[3], 255, "{x},{y}");
        }
    }
    mask.undo();
    assert_eq!(mask.picture().as_raw(), picture.as_raw());
}

#[test]
fn what_is_left_is_measured_for_trimming() {
    let (original, cut, mask) = brushed();
    let bounds = mask.bounds().unwrap();
    assert_eq!(
        bounds,
        Rect {
            x: 0,
            y: 0,
            width: 156,
            height: 200
        }
    );
    assert_eq!(mask.finish(), cut);
    assert!(Mask::new(original, RgbaImage::new(2, 2)).is_err());
}
