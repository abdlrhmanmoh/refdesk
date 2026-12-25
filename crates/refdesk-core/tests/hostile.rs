//! Damaged and hostile `.refdesk` files, documents and pictures: an error or a
//! board that can be saved, within a bound of time and memory. More seeds with
//! `REFDESK_FUZZ`, see `hostile_input`.
mod hostile_input;

use hostile_input::*;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use refdesk_core::{
    AssetKind, PackedBoard,
    archive::Index,
    decode,
    document::{Document, Lost},
    exif_orientation, sniff, thumbnail,
};
use serde_json::{Value, json};
use std::io::{Cursor, Write};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

#[global_allocator]
static MEMORY: Counting = Counting;

const WEB: &[u8] = include_bytes!("fixtures/web-v2.refdesk");

/// What was read can be saved, and is read again without any loss.
#[track_caller]
fn usable(doc: &Document) {
    doc.validate().unwrap();
    for item in doc.items.iter() {
        item.valid().unwrap();
        let shown = [item.outline(), item.ink_bounds()];
        assert!(shown.iter().flatten().all(|v| v.is_finite()), "{item:?}");
        item.hit([3., 4.], 5.);
        item.touches([0., 0., 10., 10.]);
    }
    for comment in doc.comments.iter() {
        comment.spot(&doc.items);
    }
    let mut saved = doc.clone();
    saved.format = saved.needed_format().into();
    let text = serde_json::to_vec(&saved).unwrap();
    let (again, lost) = Document::parse_loose(&text).unwrap();
    assert_eq!(lost, Lost::default());
    assert_eq!(again.items.len(), doc.items.len());
}

/// Reads a board as the editor does, and then every file in it.
fn read(bytes: &[u8]) -> bool {
    let Ok((index, doc, _)) = Index::read_loose(bytes.to_vec()) else {
        return false;
    };
    usable(&doc);
    for kind in [AssetKind::Image, AssetKind::Video, AssetKind::Model] {
        for key in index.members(kind) {
            assert!(kind.valid(key));
            if let Ok(file) = index.bytes(kind, key)
                && kind == AssetKind::Image
            {
                let _ = decode(&file);
            }
            index.thumb(key);
        }
    }
    for &id in &index.posters {
        index.poster(id);
    }
    true
}

/// A board of `members` before the four at the end, one of which is `doc`.
fn pack(doc: &str, members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut put = |name: &str, data: &[u8]| {
        zip.start_file(name, stored).unwrap();
        zip.write_all(data).unwrap();
    };
    put("mimetype", b"application/x-refdesk");
    for (name, data) in members {
        put(name, data);
    }
    let version = match doc.contains("refdesk/2") {
        true => "refdesk-zip/2",
        false => "refdesk-zip/1",
    };
    let manifest = json!({"format": version, "preview_revision": 3}).to_string();
    put("manifest.json", manifest.as_bytes());
    put("board.json", doc.as_bytes());
    put("sketches/paths.json", b"[]");
    put("preview.png", b"");
    zip.finish().unwrap().into_inner()
}

fn everything(doc: &str) -> Vec<u8> {
    let png = &picture(ImageFormat::Png);
    let members: [(&str, &[u8]); 6] = [
        ("images/a.png", png),
        ("thumbnails/a.png.png", png),
        ("images/b.png", png),
        ("videos/v.mp4", b"a video"),
        ("models/m.glb", b"a model"),
        ("posters/7.png", png),
    ];
    pack(doc, &members)
}

fn picture(format: ImageFormat) -> Vec<u8> {
    let image = RgbaImage::from_fn(40, 30, |x, y| {
        Rgba([x as u8 * 6, y as u8 * 8, (x * y) as u8, 255 - x as u8])
    });
    let mut image = DynamicImage::from(image);
    if format == ImageFormat::Jpeg {
        image = image.into_rgb8().into();
    }
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, format).unwrap();
    out.into_inner()
}

#[test]
fn damaged_archives() {
    let test = alone();
    let made = everything(EVERYTHING);
    assert!(read(WEB) && read(&made));
    let files = [WEB.to_vec(), made].map(|zip| (zip_fields(&zip), zip));
    let damage =
        |(fields, zip): &(Vec<usize>, Vec<u8>), random: &mut Random| damage(zip, fields, random);
    test.survive("archives", 400, &files, 1500, damage, |_, zip| read(zip));
}

#[test]
fn damaged_documents() {
    let test = alone();
    let board = Index::read_loose(WEB.to_vec()).unwrap().0.document;
    let files = [EVERYTHING.to_owned(), String::from_utf8(board).unwrap()];
    let damage = |text: &String, random: &mut Random| damage_json(text, random).into_bytes();
    test.survive("documents", 64, &files, 3000, damage, |_, text| {
        // The strict reader takes nothing that the loose one would not.
        let strict = serde_json::from_slice::<Document>(text).is_ok_and(|d| d.validate().is_ok());
        let loose = Document::parse_loose(text);
        if let Ok((doc, _)) = &loose {
            usable(doc);
        }
        assert!(!strict || loose.is_ok());
        loose.is_ok()
    });
}

/// The same inside a sound archive, where files are missing and formats differ.
#[test]
fn damaged_documents_in_sound_archives() {
    let test = alone();
    let damage = |text: &&str, random: &mut Random| everything(&damage_json(text, random));
    test.survive(
        "packed documents",
        64,
        &[EVERYTHING],
        400,
        damage,
        |_, zip| read(zip),
    );
}

#[test]
fn damaged_pictures() {
    let test = alone();
    let kinds = [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::Gif,
        ImageFormat::WebP,
        ImageFormat::Bmp,
    ];
    let files = kinds.map(picture);
    let damage = |file: &Vec<u8>, random: &mut Random| {
        let mut out = damage(file, &[], random);
        if out.starts_with(b"\x89PNG") {
            mend_png(&mut out);
        }
        out
    };
    test.survive("pictures", 600, &files, 1000, damage, |_, file| {
        sniff(file, "a.png");
        exif_orientation(file);
        let image = decode(file);
        if let Ok(image) = &image {
            assert!(image.width() <= 20_000 && image.height() <= 20_000);
            thumbnail(image).unwrap();
        }
        image.is_ok()
    });
    let photos = [
        &include_bytes!("fixtures/exif5.jpg")[..],
        &include_bytes!("fixtures/exif8.jpg")[..],
    ];
    let damage = |file: &&[u8], random: &mut Random| hostile_input::damage(file, &[30, 34], random);
    test.survive("photos", 64, &photos, 5000, damage, |_, file| {
        exif_orientation(file).0 != 0
    });
}

/// A small file whose header asks for a very large picture.
#[test]
fn pictures_that_claim_to_be_large() {
    let test = alone();
    let mut png = picture(ImageFormat::Png);
    let mut bmp = picture(ImageFormat::Bmp);
    let mut gif = picture(ImageFormat::Gif);
    for [w, h] in [[20_000_u32, 20_000], [u32::MAX, 1], [20_001, 1], [0, 5]] {
        png[16..20].copy_from_slice(&w.to_be_bytes());
        png[20..24].copy_from_slice(&h.to_be_bytes());
        mend_png(&mut png);
        bmp[18..22].copy_from_slice(&w.to_le_bytes());
        bmp[22..26].copy_from_slice(&h.to_le_bytes());
        gif[6..8].copy_from_slice(&(w as u16).to_le_bytes());
        gif[8..10].copy_from_slice(&(h as u16).to_le_bytes());
        for file in [&png, &bmp] {
            let read = test.bounded("a large picture", 16, || decode(file).is_ok());
            assert!(!read, "{w} by {h}");
        }
        test.bounded("a large GIF", 300, || drop(decode(&gif)));
    }
}

/// 200 MB of pixels in a file of 200 KB. It may be opened, but at that price.
#[test]
fn a_picture_that_unpacks_to_much() {
    let test = alone();
    let mut png = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(20_000, 3_500)
        .write_to(&mut png, ImageFormat::Png)
        .unwrap();
    assert!(png.get_ref().len() < 1 << 20);
    let image = test
        .bounded("a packed picture", 260, || decode(png.get_ref()))
        .unwrap();
    test.bounded("its preview", 260, || thumbnail(&image))
        .unwrap();
    drop(image);
    // One line more than the limit of memory allows.
    let mut png = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(20_000, 4_480)
        .write_to(&mut png, ImageFormat::Png)
        .unwrap();
    test.bounded("a picture over the limit", 16, || {
        assert!(decode(png.get_ref()).is_err())
    });
}

fn doc(items: &str, more: &str) -> Vec<u8> {
    let start = r#"{"format":"refdesk/1","next":9000000,"view":{"center":[0,0],"zoom":1}"#;
    format!(r#"{start},"revision":1,"items":[{items}]{more}}}"#).into_bytes()
}

fn list(value: &str, bytes: usize) -> String {
    vec![value; bytes / (value.len() + 1)].join(",")
}

/// Few letters can be many values, and a value takes far more memory than its
/// letters: `{"":0}` a hundred times as much.
#[test]
fn documents_of_many_small_values() {
    let test = alone();
    const MB: usize = 1 << 20;
    for value in ["0", "[0]", "[[]]", "{}", r#"{"":0}"#, r#"{"a":{"b":{}}}"#] {
        let many = list(value, MB / 2);
        for (text, mib) in [
            (doc("", &format!(r#","later":[{many}]"#)), 130),
            (
                doc("", &format!(r#","background":7,"later":[{many}]"#)),
                130,
            ),
            (doc(&many, ""), 60),
            (doc("", &format!(r#","comments":[{many}]"#)), 60),
            (
                doc(
                    "",
                    &format!(r#","navigation":{{"groups":{{"a":[{many}]}}}}"#),
                ),
                60,
            ),
        ] {
            test.bounded(&format!("half a megabyte of {value}"), mib, || {
                if let Ok((doc, _)) = Document::parse_loose(&text) {
                    usable(&doc);
                }
            });
        }
    }
    // This much would take gigabytes, and is not even begun.
    let many = list(r#"{"":0}"#, 12 * MB);
    for text in [
        doc("", &format!(r#","later":[{many}]"#)),
        doc("", &format!(r#","background":7,"later":[{many}]"#)),
        doc(&many, ""),
    ] {
        let error = test.bounded("12 MB of values", 1, || {
            Document::parse_loose(&text).err().unwrap()
        });
        assert!(error.to_string().contains("too much memory"), "{error:#}");
        let path = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(&path, pack(std::str::from_utf8(&text).unwrap(), &[])).unwrap();
        test.bounded("12 MB of values in a file", 64, || {
            assert!(PackedBoard::open(path.path()).is_err());
            assert!(PackedBoard::open_loose(path.path()).is_err());
        });
    }
}

/// A sound board is not held to what its lines would take as values.
#[test]
fn a_board_with_very_many_points_still_opens() {
    let test = alone();
    let points = list("[1,2]", 100_000 * 6);
    let line = |id: usize| {
        format!(
            r##"{{"id":{id},"kind":"stroke","bounds":[1,2,0,0],"size":1,"color":"#ff855e","points":[{points}]}}"##
        )
    };
    // Seven million points, which are 42 MB of text and 1.1 GB of values.
    let lines: Vec<String> = (1..=70).map(line).collect();
    let text = doc(&lines.join(","), "");
    let (doc, lost) = test
        .bounded("seven million points", 200, || Document::parse_loose(&text))
        .unwrap();
    assert_eq!((doc.items.len(), lost), (70, Lost::default()));
}

#[test]
fn documents_that_nest_without_end() {
    let test = alone();
    for (open, close) in [("[", "]"), (r#"{"a":"#, "}")] {
        for depth in [100, 126, 127, 128, 1000, 200_000] {
            let deep = format!("{}1{}", open.repeat(depth), close.repeat(depth));
            for text in [
                deep.clone().into_bytes(),
                doc("", &format!(r#","later":{deep}"#)),
                doc(&deep, ""),
                doc(&format!(r#"{{"id":1,"kind":"new","x":{deep}}}"#), ""),
                doc("", &format!(r#","later":{}"#, open.repeat(depth))),
            ] {
                test.bounded("deep JSON", 64, || {
                    if let Ok((doc, _)) = Document::parse_loose(&text) {
                        usable(&doc);
                    }
                });
            }
        }
    }
}

/// Numbers no board has, at every place there is one.
#[test]
fn numbers_that_make_no_sense() {
    let test = alone();
    fn numbers(value: &mut Value, visit: &mut impl FnMut(&mut Value)) {
        match value {
            Value::Number(_) => visit(value),
            Value::Array(list) => list.iter_mut().for_each(|v| numbers(v, visit)),
            Value::Object(map) => map.values_mut().for_each(|v| numbers(v, visit)),
            _ => {}
        }
    }
    let sound: Value = serde_json::from_str(EVERYTHING).unwrap();
    let mut count = 0;
    numbers(&mut sound.clone(), &mut |_| count += 1);
    assert!(count > 80);
    // JSON has no such numbers, but programs write them.
    for odd in ["NaN", "Infinity", "1e999", "-1e999"] {
        assert!(Document::parse_loose(&doc("", &format!(r#","x":{odd}"#))).is_err());
    }
    let odd = [
        json!(1e308),
        json!(-1e308),
        json!(5e-324),
        json!(-1),
        json!(0),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(1u64 << 53),
    ];
    let mut opened = 0;
    for place in 0..count {
        for odd in &odd {
            let (mut doc, mut n) = (sound.clone(), 0);
            numbers(&mut doc, &mut |v| {
                if n == place {
                    *v = odd.clone();
                }
                n += 1;
            });
            let text = serde_json::to_vec(&doc).unwrap();
            let (doc, _) = test
                .bounded("an odd number", 8, || Document::parse_loose(&text))
                .unwrap();
            usable(&doc);
            opened += doc.items.len();
        }
    }
    assert!(opened > count * odd.len() * 6);
}

#[test]
fn archives_with_very_many_entries() {
    let test = alone();
    let own = pack(std::str::from_utf8(&doc("", "")).unwrap(), &[]);
    // Copies of one entry, which cost 50 bytes each.
    for (count, mib) in [(1_000, 4), (70_000, 64), (1_000_100, 500)] {
        let many = with_twins(&own, 0, (0..count).map(|n| format!("images/{n:x}.png")));
        assert_eq!(
            ZipArchive::new(Cursor::new(&many)).unwrap().len(),
            count + 5
        );
        assert!(!test.bounded("many entries", mib, || read(&many)));
    }
    // Ends of the list one after another, each with a list to go through.
    let mut ends = with_twins(&own, 0, (0..60_000).map(|n| format!("{n:x}")));
    let start = directory(&own).0[0] as u32;
    for n in 0..2_900_u32 {
        ends.extend(b"PK\x05\x06\0\0\0\0\xf0\xf0\xf0\xf0");
        ends.extend((n + 9_000_000).to_le_bytes());
        ends.extend(start.to_le_bytes());
        ends.extend([0, 0]);
    }
    assert!(!test.bounded("many ends", 64, || read(&ends)));
}

/// Change the entry `name` in the list of files of a ZIP.
fn relist(zip: &[u8], name: &str, change: impl FnOnce(&mut [u8])) -> Vec<u8> {
    let mut out = zip.to_vec();
    let mut entries = directory(zip).0.into_iter();
    let at = entries.find(|at| zip[at + 46..].starts_with(name.as_bytes()));
    change(&mut out[at.unwrap()..]);
    out
}

fn put(entry: &mut [u8], at: usize, value: u32) {
    entry[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn archives_that_lie() {
    let test = alone();
    let sound = everything(EVERYTHING);
    assert!(read(&sound));
    let refused = |what: &str, zip: Vec<u8>| {
        assert!(!test.bounded(what, 8, || read(&zip)), "{what}");
    };
    for name in [
        "mimetype",
        "images/a.png",
        "posters/7.png",
        "board.json",
        "preview.png",
    ] {
        for size in [0x7fff_ffff, 0xffff_fffe, 0xffff_ffff, 1 << 20] {
            // Both sizes, or only that of what is stored.
            refused(
                "a size",
                relist(&sound, name, |e| {
                    put(e, 20, size);
                    put(e, 24, size);
                }),
            );
            refused("a stored size", relist(&sound, name, |e| put(e, 20, size)));
            refused(
                "an unpacked size",
                relist(&sound, name, |e| put(e, 24, size)),
            );
        }
        refused("compressed", relist(&sound, name, |e| e[10] = 8));
        refused("encrypted", relist(&sound, name, |e| e[8] |= 1));
        refused(
            "a link",
            relist(&sound, name, |e| {
                e[5] = 3;
                put(e, 38, 0o120777 << 16);
            }),
        );
        refused(
            "elsewhere",
            relist(&sound, name, |e| put(e, 42, 0xffff_0000)),
        );
    }
    // One inside another: the first picture goes on over the second.
    refused(
        "overlapping",
        relist(&sound, "images/a.png", |e| {
            let size = u32::from_le_bytes(e[20..24].try_into().unwrap()) + 60;
            put(e, 20, size);
            put(e, 24, size);
        }),
    );
    refused("damaged", relist(&sound, "board.json", |e| put(e, 16, 7)));
    // A picture that is damaged costs only itself.
    let damaged = relist(&sound, "images/a.png", |e| put(e, 16, 7));
    let (index, ..) = Index::read_loose(damaged).unwrap();
    assert!(index.image("a.png").is_err() && index.image("b.png").is_ok());
    refused("in another", {
        let mut inner = b"#!/bin/sh\n".to_vec();
        inner.extend(&sound);
        inner
    });
}

#[test]
fn archives_whose_names_lead_out() {
    let _alone = alone();
    let board = std::str::from_utf8(&doc("", "")).unwrap().to_owned();
    assert!(read(&pack(&board, &[("images/a.png", b"x")])));
    for name in [
        "../a.png",
        "images/../../a.png",
        "images//a.png",
        "images/a/b.png",
        "images/..\\a.png",
        "/images/a.png",
        "C:\\a.png",
        "images/C:a.png",
        "images/a.sh",
        "images/.png",
        "images/a\0.png",
        "images/a.png/",
        "thumbnails/../a.png.png",
        "posters/01.png",
        "posters/-1.png",
        "posters/99999999999999999999.png",
        "board.json ",
        "mimetype/",
        "",
    ] {
        assert!(!read(&pack(&board, &[(name, b"x")])), "{name:?}");
    }
    // Nor do the names in the document.
    let asset = |key: &str| {
        let item = json!({"id": 1, "kind": "image", "asset": key, "bounds": [0, 0, 1, 1]});
        doc(
            &format!(r#"{item},{{"id":2,"kind":"rect","bounds":[0,0,1,1]}}"#),
            "",
        )
    };
    assert_eq!(Document::parse_loose(&asset("a.png")).unwrap().1.damaged, 0);
    for key in [
        "../a.png",
        "/etc/a.png",
        "a/b.png",
        "..",
        "",
        "a.png\0",
        "C:a.png",
    ] {
        let (doc, lost) = Document::parse_loose(&asset(key)).unwrap();
        assert_eq!((doc.items.len(), lost.damaged), (1, 1), "{key:?}");
    }
}
