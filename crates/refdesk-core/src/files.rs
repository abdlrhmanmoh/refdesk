//! What a file is, judged by its bytes first and its name second, and which
//! way up a photo was taken.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// Stored as it is, with this extension.
    Image(&'static str),
    Video(&'static str),
    Model(&'static str),
    /// A text glTF model with its data in other files.
    Gltf,
    Zip,
    /// A PureRef board.
    Pur,
    /// Pages that are drawn as pictures.
    Pdf,
    /// The rest are pictures that have to be converted first.
    Svg,
    Tiff,
    Ico,
    Avif,
    Heic,
    Jxl,
}

/// None for files Refdesk has no use for. Only the start of the file is read,
/// so a damaged file can still be recognised.
pub fn sniff(bytes: &[u8], name: &str) -> Option<FileKind> {
    use FileKind::*;
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let at = |offset: usize, magic: &[u8]| bytes.get(offset..offset + magic.len()) == Some(magic);
    let found = if at(0, b"\x89PNG") {
        Image("png")
    } else if at(0, b"\xff\xd8\xff") {
        Image("jpg")
    } else if at(0, b"GIF8") {
        Image("gif")
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        Image("webp")
    } else if at(0, b"BM") && ext != "obj" {
        Image("bmp")
    } else if at(0, b"glTF") {
        Model("glb")
    } else if at(0, b"Kaydara FBX Binary") {
        Model("fbx")
    } else if at(0, b"ply\n") || at(0, b"ply\r") {
        Model("ply")
    } else if at(4, b"ftyp") {
        let brand = bytes.get(8..12).unwrap_or_default();
        match brand {
            b"avif" | b"avis" => Avif,
            b"qt  " => Video("mov"),
            _ if [&b"hei"[..], b"hev", b"mif", b"msf"]
                .iter()
                .any(|b| brand.starts_with(b)) =>
            {
                Heic
            }
            _ => Video("mp4"),
        }
    } else if at(0, b"\x1a\x45\xdf\xa3") {
        if ext == "mkv" {
            return None;
        }
        Video("webm")
    } else if at(0, b"PK") {
        Zip
    } else if at(0, b"%PDF-") {
        Pdf
    } else if ext == "pur" {
        Pur
    } else if at(0, b"II*\0") || at(0, b"MM\0*") {
        Tiff
    } else {
        match ext.as_str() {
            "fbx" => Model("fbx"),
            "obj" => Model("obj"),
            "stl" => Model("stl"),
            "ply" => Model("ply"),
            "gltf" => Gltf,
            "svg" => Svg,
            "tif" | "tiff" => Tiff,
            "avif" => Avif,
            "heic" | "heif" => Heic,
            "jxl" => Jxl,
            "ico" => Ico,
            // Some programs write something before the header.
            "pdf" => Pdf,
            _ if at(0, b"<svg ") => Svg,
            _ => return None,
        }
    };
    Some(found)
}

/// The EXIF rotation tag of a JPEG, 1 to 8.
fn exif_tag(b: &[u8]) -> Option<u16> {
    if !b.starts_with(b"\xff\xd8") {
        return None;
    }
    let big = |p: usize| Some(u16::from_be_bytes(b.get(p..p + 2)?.try_into().ok()?));
    let mut p = 2;
    while p + 4 < b.len() && b[p] == 0xff {
        let (marker, len) = (b[p + 1], usize::from(big(p + 2)?));
        if marker == 0xda {
            break;
        }
        if marker == 0xe1 && b.get(p + 4..p + 8) == Some(b"Exif") {
            let tiff = p + 10;
            let little = b.get(tiff..tiff + 2) == Some(b"II");
            let short = |p: usize| {
                let v = b.get(p..p + 2)?.try_into().ok()?;
                Some(if little {
                    u16::from_le_bytes(v)
                } else {
                    u16::from_be_bytes(v)
                })
            };
            let offset: [u8; 4] = b.get(tiff + 4..tiff + 8)?.try_into().ok()?;
            let offset = if little {
                u32::from_le_bytes(offset)
            } else {
                u32::from_be_bytes(offset)
            };
            let dir = tiff.checked_add(offset as usize)?;
            for k in 0..usize::from(short(dir)?) {
                let entry = dir + 2 + k * 12;
                if short(entry)? == 0x0112 {
                    return short(entry + 8);
                }
            }
            return None;
        }
        p += 2 + len;
    }
    None
}

/// How a photo has to be shown, as the quarter turns and mirror of a `Picture`.
pub fn exif_orientation(bytes: &[u8]) -> (u8, bool) {
    match exif_tag(bytes) {
        Some(2) => (0, true),
        Some(3) => (2, false),
        Some(4) => (2, true),
        Some(5) => (1, true),
        Some(6) => (1, false),
        Some(7) => (3, true),
        Some(8) => (3, false),
        _ => (0, false),
    }
}
