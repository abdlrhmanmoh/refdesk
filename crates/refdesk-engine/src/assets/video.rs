//! The picture size of a video, read from its container. Decoding frames is the
//! media crate's job; a board only needs the shape of the box.

/// `(type, contents)` of the MP4 boxes in `data`.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let short = u32::from_be_bytes(data.get(..4)?.try_into().ok()?);
        let kind = data.get(4..8)?;
        let (size, header) = match short {
            0 => (data.len(), 8),
            1 => {
                let long = u64::from_be_bytes(data.get(8..16)?.try_into().ok()?);
                (usize::try_from(long).ok()?, 16)
            }
            n => (n as usize, 8),
        };
        let body = data.get(header..size)?;
        data = &data[size..];
        Some((kind, body))
    })
}

fn child<'a>(data: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    boxes(data).find(|(k, _)| *k == name).map(|(_, body)| body)
}

/// The first track with a picture. A quarter turn in its display matrix swaps
/// the sides, as players show it.
fn mp4(data: &[u8]) -> Option<[u32; 2]> {
    boxes(child(data, b"moov")?)
        .filter(|(kind, _)| *kind == b"trak")
        .find_map(|(_, trak)| {
            let header = child(trak, b"tkhd")?;
            let matrix = if *header.first()? == 1 { 52 } else { 40 };
            let word = |at: usize| -> Option<u32> {
                Some(u32::from_be_bytes(header.get(at..at + 4)?.try_into().ok()?))
            };
            let (a, b) = (word(matrix)?, word(matrix + 4)?);
            // 16.16 fixed point; audio tracks have no size.
            let w = word(matrix + 36)? >> 16;
            let h = word(matrix + 40)? >> 16;
            let turned = a == 0 && b != 0;
            (w > 0 && h > 0).then_some(if turned { [h, w] } else { [w, h] })
        })
}

/// One EBML variable-length number. Ids keep their length marker.
fn vint(data: &[u8], id: bool) -> Option<(u64, usize)> {
    let first = *data.first()?;
    let len = first.leading_zeros() as usize + 1;
    if len > 8 {
        return None;
    }
    let mut value = u64::from(if id {
        first
    } else {
        first & (0xff_u16 >> len) as u8
    });
    for &b in data.get(1..len)? {
        value = value << 8 | u64::from(b);
    }
    // All ones means "unknown size": the element runs to the end of its parent.
    if !id && value == (1 << (7 * len)) - 1 {
        value = u64::MAX;
    }
    Some((value, len))
}

fn elements(mut data: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    std::iter::from_fn(move || {
        let (id, a) = vint(data, true)?;
        let (size, b) = vint(data.get(a..)?, false)?;
        let rest = data.get(a + b..)?;
        let size = usize::try_from(size).map_or(rest.len(), |s| s.min(rest.len()));
        let (body, next) = rest.split_at(size);
        data = next;
        Some((id, body))
    })
}

fn element<'a>(data: &'a [u8], id: u64) -> Option<&'a [u8]> {
    elements(data).find(|e| e.0 == id).map(|e| e.1)
}

fn webm(data: &[u8]) -> Option<[u32; 2]> {
    const SEGMENT: u64 = 0x1853_8067;
    const TRACKS: u64 = 0x1654_ae6b;
    const ENTRY: u64 = 0xae;
    const VIDEO: u64 = 0xe0;
    let tracks = element(element(data, SEGMENT)?, TRACKS)?;
    elements(tracks).filter(|e| e.0 == ENTRY).find_map(|e| {
        let video = element(e.1, VIDEO)?;
        let number = |id| {
            let bytes = element(video, id)?;
            (bytes.len() <= 4).then(|| bytes.iter().fold(0, |v, &b| v << 8 | u32::from(b)))
        };
        // Display sizes, when given in pixels, say how non-square pixels are shown.
        let pixels = number(0x54b2).unwrap_or(0) == 0;
        let shown = number(0x54b0).zip(number(0x54ba)).filter(|_| pixels);
        let (w, h) = shown.or_else(|| number(0xb0).zip(number(0xba)))?;
        (w > 0 && h > 0).then_some([w, h])
    })
}

/// None when there is no picture track or the file is damaged.
pub(super) fn size(data: &[u8], ext: &str) -> Option<[u32; 2]> {
    let size = if ext == "webm" { webm(data) } else { mp4(data) };
    size.filter(|s| s.iter().all(|&v| v <= 20000))
}
