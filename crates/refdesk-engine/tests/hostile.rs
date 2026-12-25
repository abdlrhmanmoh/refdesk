//! Damaged and hostile files that are opened or added to a board: ZIPs, glTF
//! models, pictures, videos, and boards that are then drawn. More seeds with
//! `REFDESK_FUZZ`, see `hostile_input`.
mod common;
#[path = "../../refdesk-core/tests/hostile_input/mod.rs"]
mod hostile_input;

use common::{files_in, png, rewrite_document};
use hostile_input::*;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use refdesk_core::{AssetKind, Assets, Item, Shape, View, document::Document};
use refdesk_engine::{
    archive,
    assets::{import, import_bytes},
    board::Board,
};
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};
use tempfile::TempDir;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

#[global_allocator]
static MEMORY: Counting = Counting;

const MB: usize = 1 << 20;

/// An empty board that files are added to, and its folder.
fn desk() -> (TempDir, Board) {
    let dir = tempfile::tempdir().unwrap();
    let board = Board::open(dir.path().join("board")).unwrap();
    (dir, board)
}

/// Adds a file and takes it back. Whether that worked, and every item that came
/// of it is sound. Nothing stays behind of one that did not.
fn add(board: &Board, name: &str, bytes: &[u8]) -> Result<usize, String> {
    let added = import_bytes(&board.storage, name, bytes, None);
    if let Ok(items) = &added {
        for item in items {
            item.valid().unwrap();
            let (kind, key) = item.asset().unwrap();
            let stored = board.storage.bytes(kind, key).unwrap();
            if kind == AssetKind::Model && key.ends_with(".glb") && name != "a.glb" {
                sound_glb(&stored);
            }
        }
        refdesk_engine::assets::discard(&board.storage, items);
    }
    for folder in ["images", "videos", "models"] {
        assert_eq!(files_in(&board.root.join(folder)), 0, "{folder}");
    }
    let count = added.map(|items| items.len());
    count.map_err(|e| format!("{e:#}"))
}

/// What we make of a `.gltf`: a header, the JSON and the data, each as long as it
/// says.
fn sound_glb(glb: &[u8]) {
    let word = |at: usize| u32::from_le_bytes(glb[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!((&glb[..4], word(4), word(8)), (&b"glTF"[..], 2, glb.len()));
    let json = word(12);
    let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + json]).unwrap();
    assert_eq!(20 + json + 8 + word(20 + json), glb.len());
    assert_eq!(doc["buffers"][0]["byteLength"], word(20 + json));
}

fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let packed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in files {
        zip.start_file(*name, packed).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A ZIP with one file, which is `mb` megabytes of `what`.
fn bomb(name: &str, start: &str, what: &str, mb: usize, end: &str) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let packed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(name, packed).unwrap();
    zip.write_all(start.as_bytes()).unwrap();
    let part = what.repeat(MB / what.len());
    for _ in 0..mb {
        zip.write_all(part.as_bytes()).unwrap();
    }
    zip.write_all(end.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

const GLTF: &str = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0,"children":[1]},{"mesh":0}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1,"material":0}]}],"materials":[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}],
"textures":[{"source":0}],"images":[{"uri":"skin%20a.png"},{"bufferView":1,"mimeType":"image/png"}],
"buffers":[{"uri":"tri.bin","byteLength":42},{"uri":"data:application/octet-stream;base64,AAECAw==","byteLength":4}],
"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":6},{"buffer":1,"byteLength":4}],
"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","max":[1,1,0],"min":[0,0,0]},{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}]}"#;

fn model(gltf: &str) -> Vec<u8> {
    let files: [(&str, &[u8]); 3] = [
        ("m/scene.gltf", gltf.as_bytes()),
        ("m/tri.bin", &[7; 42]),
        ("m/skin a.png", &png(1)),
    ];
    zip(&files)
}

#[test]
fn damaged_zips() {
    let test = alone();
    let (_dir, board) = desk();
    let pictures = zip(&[
        ("a.png", &png(1)),
        ("b/c.png", &png(2)),
        ("notes.txt", b"hello"),
    ]);
    let files = [pictures, model(GLTF)].map(|zip| (zip_fields(&zip), zip));
    assert_eq!(add(&board, "a.zip", &files[0].1), Ok(2));
    assert_eq!(add(&board, "a.zip", &files[1].1), Ok(1));
    let damage =
        |(fields, zip): &(Vec<usize>, Vec<u8>), random: &mut Random| damage(zip, fields, random);
    test.survive("ZIPs", 300, &files, 700, damage, |_, zip| {
        add(&board, "a.zip", zip).is_ok()
    });
}

#[test]
fn damaged_models() {
    let test = alone();
    let (_dir, board) = desk();
    let damage = |text: &&str, random: &mut Random| model(&damage_json(text, random));
    test.survive("glTF", 32, &[GLTF], 1500, damage, |_, zip| {
        add(&board, "a.zip", zip).is_ok()
    });
}

fn video() -> Vec<u8> {
    fn part(kind: &[u8], body: &[u8]) -> Vec<u8> {
        let size = (body.len() as u32 + 8).to_be_bytes();
        [&size, kind, body].concat()
    }
    let mut header = vec![0; 84];
    header[41] = 1;
    header[77] = 64;
    header[81] = 48;
    let track = part(b"trak", &part(b"tkhd", &header));
    [
        part(b"ftyp", b"isom\0\0\0\0"),
        part(b"moov", &[part(b"mvhd", &[0; 20]), track].concat()),
    ]
    .concat()
}

fn webm() -> Vec<u8> {
    fn part(id: &[u8], body: &[u8]) -> Vec<u8> {
        [id, &[0x80 | body.len() as u8], body].concat()
    }
    let sizes = [part(&[0xb0], &[0, 64]), part(&[0xba], &[0, 48])].concat();
    let track = part(&[0xae], &part(&[0xe0], &sizes));
    let tracks = part(&[0x16, 0x54, 0xae, 0x6b], &track);
    [
        part(&[0x1a, 0x45, 0xdf, 0xa3], &[0; 4]),
        part(&[0x18, 0x53, 0x80, 0x67], &tracks),
    ]
    .concat()
}

/// Those that are converted, and videos, whose size is read from the file.
#[test]
fn damaged_tiffs_icons_and_videos() {
    let test = alone();
    let (_dir, board) = desk();
    let image = RgbaImage::from_fn(32, 32, |x, y| Rgba([x as u8, y as u8, 9, 200]));
    let write = |format| {
        let mut out = Cursor::new(Vec::new());
        let image = DynamicImage::from(image.clone());
        image.write_to(&mut out, format).unwrap();
        out.into_inner()
    };
    let names = ["a.tif", "a.ico", "a.mp4", "a.webm"];
    let files = [
        write(ImageFormat::Tiff),
        write(ImageFormat::Ico),
        video(),
        webm(),
    ];
    for (name, file) in names.iter().zip(&files) {
        assert_eq!(add(&board, name, file), Ok(1), "{name}");
    }
    let damage = |file: &Vec<u8>, random: &mut Random| {
        let mut out = damage(file, &[4, 8], random);
        // An icon is a PNG behind a header of 22 bytes.
        if out.get(22..26) == Some(b"\x89PNG") {
            mend_png(&mut out[22..]);
        }
        out
    };
    test.survive("converted files", 600, &files, 800, damage, |n, file| {
        add(&board, names[n], file).is_ok()
    });
}

#[test]
fn zips_that_unpack_to_much() {
    let test = alone();
    let (_dir, board) = desk();
    // A few hundred kilobytes each.
    for (name, mb, mib) in [
        ("a.png", 65, 140),
        ("a.glb", 257, 520),
        ("a.gltf", 257, 520),
    ] {
        let zip = bomb(name, "", "\0\0\0\0", mb, "");
        assert!(zip.len() < MB);
        let error = test.bounded(name, mib, || add(&board, "a.zip", &zip));
        assert_eq!(error.unwrap_err(), "This ZIP is too large");
        // A model may be up to 256 MB, but one of only zeros is none.
        if name == "a.glb" {
            let zip = bomb("a.txt", "", "\0\0\0\0", 257, "");
            let error = test.bounded("not used", 1, || add(&board, "a.zip", &zip));
            assert!(error.unwrap_err().contains("no board, pictures"));
        }
    }
}

/// JSON that is small in a ZIP, large out of it and a hundred times as large as
/// values.
#[test]
fn models_of_many_small_values() {
    let test = alone();
    let (_dir, board) = desk();
    for value in [r#"{"":0},"#, "0,"] {
        let zip = bomb("a.gltf", r#"{"x":["#, value, 100, "0]}");
        assert!(zip.len() < MB);
        let error = test.bounded(value, 260, || add(&board, "a.zip", &zip));
        assert_eq!(
            error.unwrap_err(),
            "This glTF model is too large",
            "{value}"
        );
    }
}

/// Every one of a model's many pictures is looked for among many files.
#[test]
fn models_of_many_files() {
    let test = alone();
    let (_dir, board) = desk();
    let uris = vec![r#"{"uri":"../x/./f9998.bin"}"#; 60_000].join(",");
    let gltf = format!(r#"{{"images":[{uris}]}}"#);
    let own = zip(&[("a.gltf", gltf.as_bytes()), ("x/f.bin", b"7")]);
    let many = with_twins(&own, 1, (0..9_998).map(|n| format!("some/folder/f{n}.bin")));
    let error = test.bounded("many files, one missing", 200, || {
        add(&board, "a.zip", &many)
    });
    assert_eq!(
        error.unwrap_err(),
        "This model needs another file: f9998.bin"
    );
    let many = with_twins(&own, 1, (0..9_998).map(|n| format!("x/f{}.bin", n + 1)));
    assert_eq!(
        test.bounded("many files", 300, || add(&board, "a.zip", &many)),
        Ok(1)
    );
}

#[test]
fn zips_of_many_files() {
    let test = alone();
    let (_dir, board) = desk();
    let own = zip(&[("a.png", &png(1))]);
    let few = with_twins(&own, 0, (0..99).map(|n| format!("{n}.png")));
    assert_eq!(
        test.bounded("one picture 100 times", 8, || add(&board, "a.zip", &few)),
        Ok(100)
    );
    // The list alone would take more memory than any ZIP of pictures.
    for (count, mib) in [(10_000, 16), (100_000, 64), (2_000_000, 330)] {
        let many = with_twins(&own, 0, (0..count).map(|n| format!("{n:x}")));
        let error = test.bounded("many files", mib, || add(&board, "a.zip", &many));
        assert_eq!(error.unwrap_err(), "This ZIP has too many files", "{count}");
    }
}

/// Entries that share the same data, which takes long to unpack though little
/// comes out of it.
#[test]
fn zips_that_unpack_slowly() {
    let test = alone();
    let (_dir, board) = desk();
    let picture = png(1);
    let plain = zip(&[("a.png", &picture)]);
    let size =
        |zip: &[u8], at: usize| u32::from_le_bytes(zip[at..at + 4].try_into().unwrap()) as usize;
    let packed = &plain[35..35 + size(&plain, directory(&plain).0[0] + 20)];
    // Blocks with nothing in them, and the picture after them.
    let mut slow = b"\0\0\0\xff\xff".repeat(8 * MB);
    slow.extend(packed);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("a.png", stored).unwrap();
    zip.write_all(&slow).unwrap();
    let mut slow = zip.finish().unwrap().into_inner();
    let entry = directory(&slow).0[0];
    for at in [8, entry + 10] {
        slow[at] = 8;
    }
    for at in [14, entry + 16] {
        slow[at..at + 4].copy_from_slice(&crc32(&picture).to_le_bytes());
        slow[at + 8..at + 12].copy_from_slice(&(picture.len() as u32).to_le_bytes());
    }
    assert_eq!(
        test.bounded("a slow picture", 8, || add(&board, "a.zip", &slow)),
        Ok(1)
    );
    let many = with_twins(&slow, 0, (0..9_999).map(|n| format!("{n}.png")));
    let error = test.bounded("slow pictures", 32, || add(&board, "a.zip", &many));
    assert_eq!(error.unwrap_err(), "This ZIP is too large");
}

#[test]
fn a_zip_in_a_zip_is_not_opened() {
    let test = alone();
    let (_dir, board) = desk();
    let mut inner = zip(&[("a.png", &png(1))]);
    for name in ["a.png", "a.glb", "a.gltf"] {
        inner = zip(&[(name, &inner)]);
        let error = test.bounded("nested", 8, || add(&board, "a.zip", &inner));
        assert!(error.unwrap_err().contains("another ZIP inside"), "{name}");
    }
}

/// Offsets and lengths that are not in the data. Whatever draws models has to
/// check them; here they only must not do harm.
#[test]
fn models_whose_numbers_lead_nowhere() {
    let test = alone();
    let (_dir, board) = desk();
    for (sound, odd) in [
        (r#""buffer":0"#, r#""buffer":9"#),
        (r#""buffer":0"#, r#""buffer":-1"#),
        (r#""buffer":0"#, r#""buffer":18446744073709551615"#),
        (r#""byteOffset":36"#, r#""byteOffset":18446744073709551615"#),
    ] {
        let gltf = GLTF.replacen(sound, odd, 1);
        let sound = add(&board, "a.zip", &model(&gltf));
        // The first buffer begins at 0, so any offset in it can be written.
        assert_eq!(
            sound.is_ok(),
            odd.contains("byteOffset"),
            "{odd}: {sound:?}"
        );
    }
    for (sound, odd) in [
        (r#""count":3"#, r#""count":4294967295"#),
        (r#""bufferView":0"#, r#""bufferView":77"#),
        (r#""byteLength":36"#, r#""byteLength":1e300"#),
        (r#""children":[1]"#, r#""children":[0]"#),
        (r#""componentType":5126"#, r#""componentType":null"#),
        (r#""max":[1,1,0]"#, r#""max":[1e308,-1e308,0]"#),
    ] {
        let gltf = GLTF.replacen(sound, odd, 1);
        assert_ne!(gltf, GLTF);
        let added = test.bounded(odd, 8, || add(&board, "a.zip", &model(&gltf)));
        assert_eq!(added, Ok(1), "{odd}");
    }
}

/// What a model names is only looked for in the model's own folder.
#[test]
fn models_whose_files_are_elsewhere() {
    let _alone = alone();
    let (dir, board) = desk();
    let folder = dir.path().join("models/one");
    fs::create_dir_all(folder.join("sub")).unwrap();
    fs::write(dir.path().join("secret.bin"), b"secret").unwrap();
    fs::write(dir.path().join("models/secret.bin"), b"secret").unwrap();
    let absolute = dir.path().join("secret.bin").display().to_string();
    let path = folder.join("scene.gltf");
    let open = |uri: &str| {
        let gltf = serde_json::json!({"buffers": [{"uri": uri}]}).to_string();
        fs::write(&path, &gltf).unwrap();
        let items = import(&board.storage, &path, None)?;
        let (kind, key) = items[0].asset().unwrap();
        board.storage.bytes(kind, key)
    };
    let escaped = "%2e%2e/secret.bin";
    for uri in [
        "../secret.bin",
        "../../secret.bin",
        "sub/../../secret.bin",
        escaped,
        "..\\secret.bin",
        "..",
        ".",
        "",
        "/",
        "sub",
        "%00",
        "file:///secret.bin",
        "C:secret.bin",
        &absolute,
    ] {
        let error = open(uri).unwrap_err().to_string();
        assert!(
            error.starts_with("This model needs another file"),
            "{uri}: {error}"
        );
        // In a ZIP there is nothing else than what is in it.
        let gltf = serde_json::json!({"buffers": [{"uri": uri}]}).to_string();
        let error = add(&board, "a.zip", &zip(&[("m/scene.gltf", gltf.as_bytes())]));
        assert!(error.is_err(), "{uri}");
    }
    // One of the same name beside the model is taken instead.
    fs::write(folder.join("secret.bin"), b"public").unwrap();
    let glb = open("../../secret.bin").unwrap();
    assert!(glb.windows(6).any(|w| w == b"public"));
}

/// The names in a ZIP are only names: every file gets one of our own.
#[test]
fn zips_whose_names_lead_out() {
    let _alone = alone();
    let (dir, board) = desk();
    let before = everything_in(dir.path());
    for name in [
        "../a.png",
        "/a.png",
        "..\\..\\a.png",
        "C:\\a.png",
        "a\0b.png",
        "x/../../a.png",
    ] {
        let zip = zip(&[(name, &png(1))]);
        // One that begins with a dot is left out, as hidden files are.
        let _ = add(&board, "a.zip", &zip);
        assert_eq!(everything_in(dir.path()), before, "{name}");
    }
}

fn everything_in(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        out.push(path.display().to_string());
        if path.is_dir() && !path.ends_with(".previews") {
            out.extend(everything_in(&path));
        }
    }
    out.sort();
    out
}

/// A damaged document that opens can also be drawn, edited and saved.
#[test]
fn damaged_boards_are_drawn_and_saved() {
    let test = alone();
    let dir = tempfile::tempdir().unwrap();
    let mut whole = common::packed(dir.path());
    common::add_everything(&mut whole, dir.path());
    whole.checkpoint().unwrap();
    let sound = fs::read(&whole.root).unwrap();
    let text = String::from_utf8(serde_json::to_vec(&whole.doc).unwrap()).unwrap();
    let path = dir.path().join("damaged.refdesk");
    let damage = |text: &String, random: &mut Random| damage_json(text, random).into_bytes();
    test.survive("boards", 500, &[text], 150, damage, |_, text| {
        // Only what can be parsed fits into the archive again.
        let Ok(doc) = serde_json::from_slice(text) else {
            return false;
        };
        fs::write(&path, &sound).unwrap();
        rewrite_document(&path, |old| *old = doc);
        let Ok(mut board) = Board::open(path.clone()) else {
            return false;
        };
        draw(&board);
        board
            .edit(vec![common::note(0., "still works")], common::PERSON)
            .unwrap();
        board.checkpoint().unwrap();
        let again = Board::open_read_only(&path).unwrap();
        assert_eq!(
            (again.lost, again.doc.items.len()),
            (0, board.doc.items.len())
        );
        for copy in [
            "damaged (damaged copy).refdesk",
            "damaged (newer copy).refdesk",
        ] {
            let _ = fs::remove_file(dir.path().join(copy));
        }
        true
    });
}

fn draw(board: &Board) {
    let doc: &Document = &board.doc;
    refdesk_render::preview(doc, &board.storage).unwrap();
    for (view, size) in [
        (doc.view, [64, 48]),
        (
            View {
                center: [10., 10.],
                zoom: 32.,
            },
            [200, 100],
        ),
    ] {
        let scene = refdesk_render::Scene {
            items: &doc.items,
            view,
            size,
            background: doc.background.as_deref(),
            max_side: 256,
        };
        refdesk_render::render(&scene, &board.storage).unwrap();
    }
    for note in doc
        .items
        .iter()
        .filter(|i| matches!(i.shape, Shape::Note { .. }))
    {
        refdesk_render::note(note, 2.).unwrap();
    }
}

/// Items that pass every check and still are nothing anyone would make.
#[test]
fn extreme_items_are_drawn() {
    let test = alone();
    let (_dir, mut board) = desk();
    let sizes = [1e-300, 1e-6, 1., 1e6];
    let mut items: Vec<Item> = Vec::new();
    let mut put = |shape: Shape, bounds: [f64; 4], size: f64, rot: f64| {
        let mut item = Item::new(items.len() as u64 + 1, shape, bounds, "#ff855e", size);
        (item.rot, item.opacity) = (rot, 0.5);
        item.valid().unwrap();
        items.push(item);
    };
    let far = [0., 1e7, -1e7, 1e300, -1e300, f64::MAX, 1e-300];
    for w in sizes {
        for h in sizes {
            for size in [0.05, 18., 2000.] {
                for rot in [0., 30., 1e308] {
                    let text = "a long word\n- [x] é ש ع 漢 😀 www.example.com".into();
                    let note = Shape::Note {
                        text,
                        min_height: Some(h),
                    };
                    put(note, [-w / 2., -h / 2., w, h], size, rot);
                    put(Shape::Rect, [-w / 2., -h / 2., w, h], size, rot);
                }
            }
        }
    }
    for a in far {
        for b in far {
            let points = vec![[0., 0.], [a, b], [b, a], [1., 1.], [a, a]];
            for pressure in [vec![], vec![0., 10., 1., 0.5, 1.]] {
                let points = points.clone();
                put(Shape::Stroke { points, pressure }, [0., 0., 9., 9.], 3., 0.);
            }
            put(
                Shape::Arrow {
                    points: [[0., 0.], [a, b]],
                },
                [0., 0., 9., 9.],
                3.,
                0.,
            );
        }
    }
    let letters = Shape::Note {
        text: "W\u{300}".repeat(2700),
        min_height: None,
    };
    put(letters, [0., 0., 1e-9, 1e6], 2000., 0.);
    board.doc.items = items.into();
    test.bounded("extreme items", 500, || draw(&board));
}

/// A folder's board.json has no archive around it that would limit its size.
#[test]
fn folders_with_a_hostile_document() {
    let test = alone();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("board.json");
    let many = vec![r#"{"":0}"#; 2 * MB].join(",");
    let start = r#"{"format":"refdesk/1","next":1,"view":{"center":[0,0],"zoom":1},"revision":1"#;
    fs::write(&file, format!(r#"{start},"items":[],"x":[{many}]}}"#)).unwrap();
    test.bounded("many values", 32, || {
        assert!(Board::open_read_only(dir.path()).is_err());
    });
    // Larger than any board. Only here does that take no room on the disk.
    if cfg!(target_os = "linux") {
        let sparse = fs::File::create(&file).unwrap();
        sparse.set_len(100 << 30).unwrap();
        test.bounded("100 GB", 1, || {
            assert!(Board::open_read_only(dir.path()).is_err());
        });
    }
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(Board::open_read_only(dir.path()).is_err());
}

#[test]
fn unpacking_writes_only_into_the_folder() {
    // `refdesk unpack` writes every file under the name it has in the board.
    let _alone = alone();
    let dir = tempfile::tempdir().unwrap();
    let mut whole = common::packed(dir.path());
    common::add_everything(&mut whole, dir.path());
    whole.checkpoint().unwrap();
    let path = dir.path().join("Study.refdesk");
    drop(whole);
    rewrite_document(&path, |doc| {
        for item in doc["items"].as_array_mut().unwrap() {
            item["cut"] = "../../evil.png".into();
            item["later"] = serde_json::json!(["../evil.png", "/evil.png", "evil.png/../a.png"]);
        }
    });
    let board = Board::open_read_only(&path).unwrap();
    for (kind, key) in archive::files_of_board(&board.doc) {
        assert!(kind.valid(&key) && !key.contains(['/', '\\']), "{key}");
    }
}
