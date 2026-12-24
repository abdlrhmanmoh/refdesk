use anyhow::{Context, Result};
use image::{Rgba, RgbaImage};
use refdesk_core::{
    AssetKind, Assets, Item, Model, Picture, Pt, Rect, Shape, View, document::Document,
};
use refdesk_render::*;
use std::collections::HashMap;

#[derive(Default)]
struct Files {
    images: HashMap<String, Vec<u8>>,
    thumbs: HashMap<String, Vec<u8>>,
    poster: Option<Vec<u8>>,
}
impl Assets for Files {
    fn bytes(&self, _: AssetKind, key: &str) -> Result<Vec<u8>> {
        self.images.get(key).cloned().context("missing")
    }
    fn thumb(&self, key: &str) -> Option<Vec<u8>> {
        self.thumbs.get(key).cloned()
    }
    fn poster(&self, _: &Item, _: u32) -> Option<Vec<u8>> {
        self.poster.clone()
    }
}

/// Eight colors in a 4 by 2 picture, named a to h row by row.
const COLORS: [[u8; 4]; 8] = [
    [200, 0, 0, 255],
    [0, 200, 0, 255],
    [0, 0, 200, 255],
    [200, 200, 0, 255],
    [0, 200, 200, 255],
    [200, 0, 200, 255],
    [90, 90, 90, 255],
    [250, 250, 250, 255],
];
fn color(letter: char) -> [u8; 4] {
    COLORS[(letter as u8 - b'a') as usize]
}
fn files() -> Files {
    let grid = RgbaImage::from_fn(4, 2, |x, y| Rgba(COLORS[(y * 4 + x) as usize]));
    let mut files = Files::default();
    files.images.insert("grid.png".into(), png(&grid).unwrap());
    files
}
fn picture(asset: &str) -> Picture {
    Picture {
        asset: asset.into(),
        ..Picture::default()
    }
}
fn item(shape: Shape, bounds: Rect) -> Item {
    Item::new(1, shape, bounds, "#ff855e", 4.)
}
fn scene(items: &[Item], size: [u32; 2]) -> Scene<'_> {
    Scene {
        items,
        view: View {
            center: [f64::from(size[0]) / 2., f64::from(size[1]) / 2.],
            zoom: 1.,
        },
        size,
        background: None,
        max_side: 4096,
    }
}
fn draw(items: &[Item], size: [u32; 2], files: &Files) -> RgbaImage {
    render(&scene(items, size), files).unwrap()
}
fn rows(image: &RgbaImage, [x, y]: [u32; 2], [w, h]: [u32; 2]) -> Vec<[u8; 4]> {
    (y..y + h)
        .flat_map(|y| (x..x + w).map(move |x| (x, y)))
        .map(|(x, y)| image.get_pixel(x, y).0)
        .collect()
}
fn expect(letters: &str) -> Vec<[u8; 4]> {
    letters.chars().filter(|c| *c != ' ').map(color).collect()
}
fn close(a: [u8; 4], b: [u8; 4], by: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= by)
}

#[test]
fn crop_then_turns_then_mirror() {
    let files = files();
    // turns, mirror, crop, what the web version shows.
    let cases: [(u8, bool, Option<Rect>, &str); 10] = [
        (0, false, None, "abcd efgh"),
        (1, false, None, "ea fb gc hd"),
        (2, false, None, "hgfe dcba"),
        (3, false, None, "dh cg bf ae"),
        (0, true, None, "dcba hgfe"),
        (1, true, None, "ae bf cg dh"),
        (2, true, None, "efgh abcd"),
        (3, true, None, "hd gc fb ea"),
        (0, false, Some([0.25, 0., 0.5, 1.]), "bc fg"),
        (1, true, Some([0.25, 0., 0.5, 1.]), "bf cg"),
    ];
    for (turns, mirror, crop, shown) in cases {
        let shown_w = shown.split(' ').next().unwrap().len() as u32;
        let shown_h = shown.split(' ').count() as u32;
        let p = Picture {
            turns,
            mirror,
            crop,
            ..picture("grid.png")
        };
        let bounds = [1., 1., shown_w.into(), shown_h.into()];
        let out = draw(&[item(Shape::Image(p), bounds)], [8, 8], &files);
        assert_eq!(
            rows(&out, [1, 1], [shown_w, shown_h]),
            expect(shown),
            "turns {turns} mirror {mirror} crop {crop:?}"
        );
        assert_eq!(out.get_pixel(0, 0).0[3], 0);
        assert_eq!(out.get_pixel(1 + shown_w, 1).0[3], 0);
    }
}

#[test]
fn free_rotation_is_clockwise_about_the_centre() {
    let files = files();
    let rotated = |rot: f64| {
        let mut i = item(Shape::Image(picture("grid.png")), [2., 3., 4., 2.]);
        i.rot = rot;
        draw(&[i], [8, 8], &files)
    };
    // The centre is (4, 4): a quarter turn covers x 3..5, y 2..6.
    for (rot, at, size, shown) in [
        (90., [3, 2], [2, 4], "ea fb gc hd"),
        (180., [2, 3], [4, 2], "hgfe dcba"),
        (-90., [3, 2], [2, 4], "dh cg bf ae"),
    ] {
        for (a, b) in rows(&rotated(rot), at, size).into_iter().zip(expect(shown)) {
            assert!(close(a, b, 2), "{rot}: {a:?} {b:?}");
        }
    }
    // Rotation and mirror together: the picture is mirrored first, then rotated.
    let mut i = item(Shape::Image(picture("grid.png")), [2., 3., 4., 2.]);
    i.picture_mut().unwrap().mirror = true;
    i.rot = 90.;
    let out = draw(&[i], [8, 8], &files);
    for (a, b) in rows(&out, [3, 2], [2, 4])
        .into_iter()
        .zip(expect("hd gc fb ea"))
    {
        assert!(close(a, b, 2), "{a:?} {b:?}");
    }
}

#[test]
fn gray_uses_the_browser_weights_and_sampling_ignores_it() {
    let files = files();
    let mut i = item(Shape::Image(picture("grid.png")), [0., 0., 4., 2.]);
    i.gray = true;
    let items = [i];
    let out = draw(&items, [4, 2], &files);
    let luma = |[r, g, b, _]: [u8; 4]| {
        (0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)).round() as u8
    };
    for (p, c) in rows(&out, [0, 0], [4, 2]).into_iter().zip(COLORS) {
        assert_eq!(p, [luma(c), luma(c), luma(c), 255]);
    }
    let s = scene(&items, [4, 2]);
    assert_eq!(sample(&s, &files, [1, 0]).unwrap(), "#00c800");
    assert_eq!(sample(&s, &files, [2, 1]).unwrap(), "#5a5a5a");
    assert!(sample(&s, &files, [4, 0]).is_err());
}

#[test]
fn sampling_knows_when_it_cannot_tell() {
    let files = files();
    let missing = item(Shape::Image(picture("gone.png")), [0., 0., 4., 4.]);
    let frame = Item::new(2, Shape::Rect, [0., 0., 4., 4.], "#102030", 8.);
    let mut s = scene(std::slice::from_ref(&missing), [8, 8]);
    s.background = Some("#181a1f");
    assert!(sample(&s, &files, [1, 1]).is_err());
    assert_eq!(sample(&s, &files, [7, 7]).unwrap(), "#181a1f");
    // Something drawn over the missing picture can be picked.
    let items = [missing, frame];
    let mut s = scene(&items, [8, 8]);
    s.background = Some("#181a1f");
    assert_eq!(sample(&s, &files, [1, 1]).unwrap(), "#102030");
    // Nothing at all, on a transparent picture.
    assert!(sample(&scene(&[], [4, 4]), &files, [1, 1]).is_err());
}

#[test]
fn exif_orientation_is_left_to_turns() {
    let mut files = Files::default();
    let bytes = include_bytes!("fixtures/exif6.jpg").to_vec();
    files.images.insert("exif.jpg".into(), bytes);
    // 40 by 60 as stored, though EXIF says to turn it.
    let upright = draw(
        &[item(Shape::Image(picture("exif.jpg")), [0., 0., 40., 60.])],
        [40, 60],
        &files,
    );
    assert!(close(upright.get_pixel(2, 2).0, [0, 0, 254, 255], 3));
    assert!(close(upright.get_pixel(37, 2).0, [0, 0, 254, 255], 3));
    assert!(close(upright.get_pixel(2, 57).0, [0, 255, 1, 255], 3));
    assert!(close(upright.get_pixel(37, 57).0, [254, 0, 0, 255], 3));
    // The web version stores orientation 6 as one clockwise turn.
    let turned = Picture {
        turns: 1,
        ..picture("exif.jpg")
    };
    let out = draw(
        &[item(Shape::Image(turned), [0., 0., 60., 40.])],
        [60, 40],
        &files,
    );
    assert!(close(out.get_pixel(2, 2).0, [0, 255, 1, 255], 3));
    assert!(close(out.get_pixel(57, 2).0, [0, 0, 254, 255], 3));
}

#[test]
fn scaling_down_averages_in_gamma_space() {
    let checker = RgbaImage::from_fn(64, 64, |x, y| {
        let v = if (x + y) % 2 == 0 { 255 } else { 0 };
        Rgba([v, v, v, 255])
    });
    let mut files = Files::default();
    files.images.insert("c.png".into(), png(&checker).unwrap());
    let items = [item(Shape::Image(picture("c.png")), [0., 0., 8., 8.])];
    let out = draw(&items, [8, 8], &files);
    for p in out.pixels() {
        assert!(close(p.0, [128, 128, 128, 255], 2), "{p:?}");
    }
    // Deterministic, also with many files decoded at once.
    for n in 0..24 {
        files
            .images
            .insert(format!("p{n}.png"), png(&checker).unwrap());
    }
    let many: Vec<Item> = (0..24)
        .map(|n| {
            let shape = Shape::Image(picture(&format!("p{n}.png")));
            item(shape, [f64::from(n) * 3.3, 1.7, 21.5, 33.1])
        })
        .collect();
    assert_eq!(
        draw(&many, [100, 40], &files),
        draw(&many, [100, 40], &files)
    );
}

#[test]
fn transparent_pictures_keep_their_edges_clean() {
    // Opaque red beside fully transparent green: the green must not bleed in.
    let half = RgbaImage::from_fn(64, 8, |x, _| {
        Rgba(if x < 32 {
            [255, 0, 0, 255]
        } else {
            [0, 255, 0, 0]
        })
    });
    let mut files = Files::default();
    files.images.insert("h.png".into(), png(&half).unwrap());
    let out = draw(
        &[item(Shape::Image(picture("h.png")), [0., 0., 7., 4.])],
        [7, 4],
        &files,
    );
    let edge = out.get_pixel(3, 1).0;
    assert!(edge[3] > 60 && edge[3] < 200, "{edge:?}");
    assert!(edge[0] > 250 && edge[1] < 4, "{edge:?}");
}

fn path(shape: Shape, size: f64, opacity: f64) -> Item {
    let mut i = Item::path(1, shape, "#ff0000", size);
    i.opacity = opacity;
    i
}
fn stroke(points: &[Pt]) -> Shape {
    Shape::Stroke {
        points: points.to_vec(),
        pressure: Vec::new(),
    }
}

#[test]
fn opacity_applies_to_the_item_as_a_whole() {
    let crossing: &[Pt] = &[[10., 30.], [50., 30.], [30., 10.], [30., 50.]];
    let pressed = Shape::Stroke {
        points: crossing.to_vec(),
        pressure: vec![1., 1., 1., 1.],
    };
    let arrow = Shape::Arrow {
        points: [[10., 30.], [50., 30.]],
    };
    let none = Files::default();
    for (shape, overlap) in [
        (stroke(crossing), [30, 30]),
        (pressed, [30, 30]),
        (arrow, [48, 30]),
    ] {
        let out = draw(&[path(shape.clone(), 6., 0.5)], [60, 60], &none);
        let alphas = out.pixels().map(|p| p[3]).max().unwrap();
        assert!((127..=129).contains(&alphas), "{shape:?}: {alphas}");
        assert_eq!(
            out.get_pixel(overlap[0], overlap[1])[3],
            alphas,
            "{shape:?}"
        );
    }
    // A translucent note: the text does not show the paper twice.
    let mut n = item(
        Shape::Note {
            text: "██".into(),
            min_height: None,
        },
        [0., 0., 60., 40.],
    );
    n.size = 10.;
    n.opacity = 0.5;
    for rot in [0., 5.] {
        n.rot = rot;
        let out = draw(std::slice::from_ref(&n), [60, 40], &none);
        assert!(out.pixels().all(|p| p[3] <= 129), "rot {rot}");
        assert!(out.get_pixel(30, 30)[3] >= 126);
    }
    // And a picture.
    let mut i = item(Shape::Image(picture("grid.png")), [0., 0., 4., 2.]);
    i.opacity = 0.25;
    let out = draw(&[i], [4, 2], &files());
    assert!(out.pixels().all(|p| p[3] == 64));
    assert!(close(out.get_pixel(0, 0).0, [200, 0, 0, 64], 3));
}

#[test]
fn strokes_round_gentle_bends_and_keep_corners() {
    let none = Files::default();
    let alpha = |points: &[Pt], at: [u32; 2]| {
        draw(&[path(stroke(points), 2., 1.)], [100, 100], &none).get_pixel(at[0], at[1])[3]
    };
    // A right angle keeps its corner.
    let corner = [[10., 10.], [60., 10.], [60., 60.]];
    assert_eq!(alpha(&corner, [59, 10]), 255);
    // A bend of 0.4 radians is curved: it passes inside the middle point.
    let bend = [[10., 50.], [50., 50.], [86.84, 65.58]];
    assert!(alpha(&bend, [50, 49]) < 128);
    assert!(alpha(&bend, [49, 52]) > 200 || alpha(&bend, [50, 52]) > 200);
    // One point is a dot as wide as the pen, scaled by its pressure.
    let dot = |pressure: Vec<f32>| {
        let shape = Shape::Stroke {
            points: vec![[20., 20.]],
            pressure,
        };
        let out = draw(&[path(shape, 20., 1.)], [40, 40], &none);
        out.pixels().map(|p| f64::from(p[3]) / 255.).sum::<f64>()
    };
    assert!((dot(vec![]) - 314.).abs() < 9., "{}", dot(vec![]));
    assert!((dot(vec![0.5]) - 78.5).abs() < 3.);
}

#[test]
fn pressure_tapers_and_arrows_have_heads() {
    let none = Files::default();
    let shape = Shape::Stroke {
        points: vec![[5., 20.], [50., 20.], [95., 20.]],
        pressure: vec![0.2, 0.2, 1.8],
    };
    let out = draw(&[path(shape, 10., 1.)], [100, 40], &none);
    let thick = |x: u32| (0..40).filter(|&y| out.get_pixel(x, y)[3] > 127).count();
    assert_eq!(thick(25), 2);
    // It widens all the way from one point to the next.
    let widths = [55, 65, 75, 85].map(thick);
    assert!(widths.is_sorted_by(|a, b| a < b), "{widths:?}");
    assert!((11..=12).contains(&widths[2]), "{widths:?}");
    let arrow = Shape::Arrow {
        points: [[10., 30.], [80., 30.]],
    };
    let out = draw(&[path(arrow, 4., 1.)], [100, 60], &none);
    // The head is 4.5 pen widths long, 0.55 radians either side.
    let wing = [80. - 18. * 0.55f64.cos(), 30. - 18. * 0.55f64.sin()];
    assert_eq!(out.get_pixel(wing[0] as u32, wing[1] as u32)[3], 255);
    assert_eq!(
        out.get_pixel(wing[0] as u32, 60 - wing[1] as u32 - 1)[3],
        255
    );
    assert_eq!(out.get_pixel(40, 20)[3], 0);
}

#[test]
fn rectangles_have_round_outer_corners() {
    let frame = item(Shape::Rect, [10., 10., 40., 30.]);
    let mut wide = frame.clone();
    wide.size = 10.;
    let out = draw(&[wide], [60, 50], &Files::default());
    assert_eq!(out.get_pixel(30, 6)[3], 255);
    assert_eq!(out.get_pixel(5, 25)[3], 255);
    assert_eq!(out.get_pixel(30, 25)[3], 0);
    assert!(out.get_pixel(5, 5)[3] < 40);
}

#[test]
fn hidden_and_far_away_items_are_skipped() {
    let files = files();
    let mut hidden = item(Shape::Image(picture("grid.png")), [0., 0., 8., 8.]);
    hidden.hidden = true;
    let far = item(Shape::Image(picture("gone.png")), [500., 500., 8., 8.]);
    let out = draw(&[hidden, far], [8, 8], &files);
    assert!(out.pixels().all(|p| p[3] == 0));
}

fn note_item(text: &str, at: Pt, size: f64) -> Item {
    let bounds = refdesk_text::note_bounds(at, text, size, None, None);
    let shape = Shape::Note {
        text: text.into(),
        min_height: None,
    };
    Item::new(1, shape, bounds, "#ffe4a1", size)
}

#[test]
fn note_text_stays_inside_its_paper_at_every_scale() {
    let n = note_item(
        "# Hands\n- [x] thumb **rests** on the back\n- grip http://a.io/b\nملاحظة طويلة",
        [0., 0.],
        20.,
    );
    let [_, _, w, h] = n.bounds;
    for scale in [0.25, 0.5, 1., 2., 3.7, 20.] {
        let out = note(&n, scale).unwrap();
        let (pw, ph) = out.dimensions();
        assert!(pw <= 4096 && ph <= 4096);
        if scale < 10. {
            assert_eq!(
                (pw, ph),
                ((w * scale).ceil() as u32, (h * scale).ceil() as u32)
            );
        }
        // Rounded paper: clear corners, solid edges.
        assert!(out.get_pixel(0, 0)[3] < 128);
        assert_eq!(out.get_pixel(pw / 2, 1)[3], 255);
        let ink: Vec<[u32; 2]> = out
            .enumerate_pixels()
            .filter(|(_, _, p)| p[3] == 255 && p[0] < 120 && p[1] < 120)
            .map(|(x, y, _)| [x, y])
            .collect();
        assert!(
            ink.len() as f64 > 500. * scale.min(4.) * scale.min(4.),
            "scale {scale}"
        );
        // Ink keeps to the padding of 0.4 letters or more.
        let margin = (0.4 * 20. * f64::from(pw) / w) as u32;
        for [x, y] in ink {
            assert!(
                x >= margin && y >= margin && x < pw - margin && y < ph - margin,
                "scale {scale}: ink at {x},{y} of {pw}x{ph}"
            );
        }
    }
    assert!(note(&item(Shape::Rect, [0., 0., 1., 1.]), 1.).is_err());
}

#[test]
fn the_canvas_and_exports_draw_the_same_note() {
    let mut n = note_item("Same **pixels** عربي\n- [x] here", [0., 0.], 20.);
    // On whole pixels, the two are the same to the last bit.
    n.bounds[2] = n.bounds[2].ceil();
    n.bounds[3] = n.bounds[3].ceil();
    let [_, _, w, h] = n.bounds;
    let size = [w as u32, h as u32];
    let whole = draw(std::slice::from_ref(&n), size, &Files::default());
    assert_eq!(note(&n, 1.).unwrap(), whole);
    // Zoomed far into a huge note, only the part in view is made, and sharply.
    let mut big = note_item("W", [0., 0.], 2000.);
    for rot in [0., 3.] {
        big.rot = rot;
        let [cx, cy] = big.center();
        let scene = Scene {
            view: View {
                center: [cx, cy],
                zoom: 8.,
            },
            ..scene(std::slice::from_ref(&big), [300, 200])
        };
        let out = render(&scene, &Files::default()).unwrap();
        assert!(out.pixels().all(|p| p[3] == 255));
    }
}

#[test]
fn done_items_are_faded_and_boxes_ticked() {
    let ink = |text: &str| {
        let out = note(&note_item(text, [0., 0.], 40.), 1.).unwrap();
        out.pixels().map(|p| p[0]).min().unwrap()
    };
    assert!(ink("- word") < 40);
    // Only the box of a done line keeps full ink.
    let out = note(&note_item("- [x] word", [0., 0.], 40.), 1.).unwrap();
    let darkest = |from: u32, to: u32| {
        (from..to)
            .flat_map(|x| (0..out.height()).map(move |y| (x, y)))
            .filter(|&(x, y)| out.get_pixel(x, y)[3] == 255)
            .map(|(x, y)| out.get_pixel(x, y)[0])
            .min()
            .unwrap()
    };
    assert!(darkest(40, 72) < 40);
    // Letters are 55 % of #201f22 over #ffe4a1; where the strike crosses them
    // the two add up, as on the web.
    let faded = (96..out.width())
        .flat_map(|x| (0..out.height()).map(move |y| (x, y)))
        .filter(|&(x, y)| (130..=136).contains(&out.get_pixel(x, y)[0]))
        .count();
    assert!(faded > 200, "{faded}");
    assert!(darkest(96, out.width()) > 60);
}

#[test]
fn placeholders_and_posters() {
    let mut files = files();
    let video = item(Shape::Video(picture("v.mp4")), [0., 0., 240., 160.]);
    let model = item(
        Shape::Model(Box::new(Model {
            asset: "m.glb".into(),
            name: "Camera".into(),
            ..Model::default()
        })),
        [0., 0., 240., 160.],
    );
    let missing = item(Shape::Image(picture("gone.png")), [0., 0., 240., 160.]);
    let mut broken = item(Shape::Image(picture("bad.png")), [0., 0., 240., 160.]);
    broken.rot = 2.;
    // Truncated and corrupted files are drawn as placeholders, never a panic.
    let good = files.images["grid.png"].clone();
    let mut outputs = Vec::new();
    for bad in [
        good[..20].to_vec(),
        good[..good.len() - 14].to_vec(),
        vec![0; 100],
        Vec::new(),
    ] {
        files.images.insert("bad.png".into(), bad);
        outputs.push(draw(std::slice::from_ref(&broken), [240, 160], &files));
    }
    for i in [video.clone(), model.clone(), missing] {
        outputs.push(draw(&[i], [240, 160], &files));
    }
    for out in &outputs {
        let fill = out.get_pixel(10, 10).0;
        assert!(
            fill == [0x29, 0x2d, 0x35, 255] || fill == [0x4a, 0x30, 0x36, 255],
            "{fill:?}"
        );
        assert!(out.pixels().any(|p| p[0] > 200 && p[1] > 200), "no label");
    }
    // A poster stands in for the video, cropped and turned like a picture.
    files.poster = Some(files.images["grid.png"].clone());
    let mut video = item(Shape::Video(picture("v.mp4")), [0., 0., 2., 4.]);
    video.picture_mut().unwrap().turns = 1;
    let out = draw(&[video], [2, 4], &files);
    assert_eq!(rows(&out, [0, 0], [2, 4]), expect("ea fb gc hd"));
    let out = draw(
        &[item(model.shape.clone(), [0., 0., 4., 2.])],
        [4, 2],
        &files,
    );
    assert_eq!(rows(&out, [0, 0], [4, 2]), expect("abcd efgh"));
}

fn board(items: Vec<Item>) -> Document {
    let mut d = Document::empty();
    d.next = items.len() as u64 + 1;
    d.items = std::sync::Arc::new(items);
    d
}
fn open(bytes: &[u8]) -> image::DynamicImage {
    image::load_from_memory(bytes).unwrap()
}
fn rect(id: u64, bounds: Rect) -> Item {
    Item::new(id, Shape::Rect, bounds, "#ffffff", 2.)
}

#[test]
fn export_sizes_and_margins() {
    let none = Files::default();
    let size = |d: &Document, o: &ExportOptions| {
        let image = open(&export(d, &none, o).unwrap());
        (image.width(), image.height())
    };
    let all = ExportOptions::default();
    // Ink of a 2 px pen reaches 2 units past the box. Small boards at most 2x.
    let small = board(vec![rect(1, [10., 20., 100., 50.])]);
    assert_eq!(size(&small, &all), (104 * 2 + 96, 54 * 2 + 96));
    // Large ones have a longest side of 3200 and the margin.
    let large = board(vec![
        rect(1, [0., 0., 100., 100.]),
        rect(2, [9896., 4896., 100., 100.]),
    ]);
    assert_eq!(size(&large, &all), (3296, 1696));
    // Selected items only.
    let only = ExportOptions {
        only: Some(&[1]),
        ..all
    };
    assert_eq!(size(&large, &only), (304, 304));
    let nothing = ExportOptions {
        only: Some(&[7]),
        ..all
    };
    assert!(export(&large, &none, &nothing).is_err());
    // An empty board still gives a picture.
    assert_eq!(size(&board(vec![]), &all), (2496, 1696));
    // Hidden items do not count.
    let mut hidden = rect(2, [5000., 0., 10., 10.]);
    hidden.hidden = true;
    let d = board(vec![rect(1, [10., 20., 100., 50.]), hidden]);
    assert_eq!(size(&d, &all), (304, 204));
}

#[test]
fn export_formats_and_backgrounds() {
    let none = Files::default();
    let mut d = board(vec![rect(1, [0., 0., 100., 100.])]);
    d.background = Some("#336699".into());
    let corner = |o: &ExportOptions, d: &Document| {
        let bytes = export(d, &none, o).unwrap();
        (
            bytes[..3].to_vec(),
            open(&bytes).into_rgba8().get_pixel(1, 1).0,
        )
    };
    let all = ExportOptions::default();
    assert_eq!(
        corner(&all, &d),
        (vec![0x89, b'P', b'N'], [0x33, 0x66, 0x99, 255])
    );
    let clear = ExportOptions {
        transparent: true,
        ..all
    };
    assert_eq!(corner(&clear, &d).1, [0, 0, 0, 0]);
    let jpeg = ExportOptions {
        jpeg: true,
        ..clear
    };
    let (magic, pixel) = corner(&jpeg, &d);
    assert_eq!(magic, [0xff, 0xd8, 0xff]);
    assert!(close(pixel, [0x33, 0x66, 0x99, 255], 3));
    d.background = None;
    assert_eq!(corner(&all, &d).1, [0x18, 0x1a, 0x1f, 255]);
}

#[test]
fn preview_is_896_by_600_and_may_use_thumbnails() {
    let mut files = Files::default();
    let plain = |c: [u8; 4], w, h| png(&RgbaImage::from_pixel(w, h, Rgba(c))).unwrap();
    files
        .images
        .insert("p.png".into(), plain([255, 0, 0, 255], 600, 400));
    files
        .thumbs
        .insert("p.png".into(), plain([0, 255, 0, 255], 128, 85));
    let at = |x: f64| item(Shape::Image(picture("p.png")), [x, 0., 600., 400.]);
    let middle = |items: Vec<Item>| {
        let out = open(&preview(&board(items), &files).unwrap()).into_rgba8();
        assert_eq!(out.dimensions(), (896, 600));
        out.get_pixel(448, 300).0
    };
    // Drawn large: from the original.
    assert_eq!(middle(vec![at(0.)]), [255, 0, 0, 255]);
    // Drawn about 70 pixels wide: the thumbnail is enough.
    let far = vec![at(-3600.), at(0.), at(3600.)];
    assert_eq!(middle(far), [0, 255, 0, 255]);
    assert_eq!(middle(Vec::new()), [0x18, 0x1a, 0x1f, 255]);
}

#[test]
fn bad_scenes_are_errors() {
    let none = Files::default();
    let mut s = scene(&[], [0, 5]);
    assert!(render(&s, &none).is_err());
    s.size = [20000, 5];
    assert!(render(&s, &none).is_err());
    s.size = [5, 5];
    s.view.zoom = f64::NAN;
    assert!(render(&s, &none).is_err());
    // Far coordinates and extreme zooms do not panic.
    let items = [
        path(stroke(&[[-1e7, -1e7], [0., 0.], [1e7, 1e7]]), 2000., 1.),
        item(Shape::Rect, [-1e7, -1e7, 1e6, 1e6]),
        note_item("far", [1e7, -1e7], 0.05),
    ];
    for zoom in [0.001, 32.] {
        let mut s = scene(&items, [64, 64]);
        s.view = View {
            center: [0., 0.],
            zoom,
        };
        render(&s, &none).unwrap();
    }
}

/// What is being typed is drawn like the finished note: without markup the two
/// are the same pixels, and a part of it is the same as that part of the whole.
#[test]
fn a_note_being_typed_is_drawn_like_the_finished_one() {
    let text = "Words that wrap over several lines, عربي and AVATAR.\n\nLast line";
    let mut n = note_item(text, [0., 0.], 20.);
    let fits = refdesk_text::note_bounds([0., 0.], text, 20., Some(300.), None);
    n.bounds = [0., 0., 300., fits[3].ceil()];
    let [_, _, w, h] = n.bounds;
    let whole = note_source(&n, 2., [0., 0., w, h]).unwrap();
    assert_eq!(whole, note(&n, 2.).unwrap());
    let part = note_source(&n, 2., [40., 20., 100., 50.]).unwrap();
    let same = image::imageops::crop_imm(&whole, 80, 40, 200, 100).to_image();
    assert_eq!(part, same);
    // Markup is shown as typed, so the finished note differs.
    let marked = note_item("# Big\n**bold**", [0., 0.], 20.);
    let typed = note_source(&marked, 1., marked.bounds).unwrap();
    assert_ne!(typed, note(&marked, 1.).unwrap());
}
