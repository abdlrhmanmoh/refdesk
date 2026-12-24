//! Bringing files into a project. Originals are stored byte for byte; only
//! files a board cannot hold (SVG, TIFF, icons, `.gltf`) are converted.
//!
//! Everything here reads and decodes, so call it from a worker.
use crate::archive::Storage;
use anyhow::{Context, Result, anyhow, bail, ensure};
use image::{DynamicImage, ImageFormat};
use refdesk_core::{
    FileKind, Item, MAX_IMAGE, Model, PAPER, Picture, Shape, archive::MAX_MEDIA, decode,
    exif_orientation, sniff,
};
use std::{
    cell::{Cell, RefCell},
    fs,
    io::{Cursor, Read},
    path::{Component, Path, PathBuf},
    sync::OnceLock,
};

pub(crate) mod gltf;
mod video;

const MEDIA_LIMIT: u64 = MAX_MEDIA;
/// A ZIP of pictures or a model with its files.
pub const ZIP_ENTRIES: usize = 10_000;
pub const ZIP_BYTES: u64 = 1 << 30;
/// Width of an imported picture or video when none is asked for.
const WIDTH: f64 = 480.;
const MODEL_SIDE: f64 = 420.;
/// The most files beside a model that someone can be asked about.
const SIDE_FILES: usize = 1000;

/// The largest SVG.
const SVG_LIMIT: usize = 16 << 20;

/// Makes a PNG of an SVG. No parser of these is safe with hostile files, so the
/// app does it in a process of its own.
pub type DrawSvg = fn(&[u8]) -> Result<Vec<u8>>;
static DRAW_SVG: OnceLock<DrawSvg> = OnceLock::new();

/// Say once how SVGs are drawn. Without it none can be added.
pub fn draw_svgs_with(draw: DrawSvg) {
    let _ = DRAW_SVG.set(draw);
}

fn draw_svg(bytes: &[u8]) -> Result<Vec<u8>> {
    ensure!(bytes.len() <= SVG_LIMIT, "The SVG drawing is over 16 MB");
    let draw = DRAW_SVG.get();
    draw.context("SVG drawings cannot be added here")?(bytes)
}

/// How the files named by an import are opened.
pub type Open<'a> = dyn Fn(&Path) -> Result<fs::File> + 'a;

/// Any file the person can read, for what they do themselves.
pub fn open_any(path: &Path) -> Result<fs::File> {
    ensure!(path.metadata()?.is_file(), "expected a file");
    Ok(fs::File::open(path)?)
}

/// A regular file of at most `limit` bytes.
pub fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    read_file(open_any(path)?, limit)
}

fn read_file(file: fs::File, limit: u64) -> Result<Vec<u8>> {
    let info = file.metadata()?;
    ensure!(info.is_file(), "expected a file");
    ensure!(info.len() <= limit, "file is over {} MB", limit >> 20);
    let mut out = Vec::with_capacity(info.len() as usize);
    file.take(limit + 1).read_to_end(&mut out)?;
    ensure!(out.len() as u64 <= limit, "file is over {} MB", limit >> 20);
    Ok(out)
}

/// The small preview kept beside each picture.
pub fn thumbnail(bytes: &[u8]) -> Result<Vec<u8>> {
    encode(&decode(bytes)?.thumbnail(128, 128), ImageFormat::Png)
}

fn encode(image: &DynamicImage, format: ImageFormat) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    if format == ImageFormat::Jpeg {
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 93);
        image.to_rgb8().write_with_encoder(encoder)?;
    } else {
        image.write_to(&mut out, format)?;
    }
    Ok(out.into_inner())
}

/// A preview for pictures large enough to need one, written while the decoded
/// pixels are at hand. Saving makes any that are missing.
fn save_preview(storage: &Storage, key: &str, image: &DynamicImage) {
    if image.width().max(image.height()) <= 128 {
        return;
    }
    let path = storage.preview_file(key);
    if let Some(dir) = path.parent()
        && fs::create_dir_all(dir).is_ok()
        && let Ok(mut file) = fs::File::create_new(path)
    {
        let _ = image
            .thumbnail(128, 128)
            .write_to(&mut file, ImageFormat::Png);
    }
}

/// An item of `size` board units at the origin, without an id yet.
/// Its file is already stored and goes again when the item cannot be used.
fn item(storage: &Storage, shape: Shape, size: [f64; 2]) -> Result<Item> {
    let item = Item::new(0, shape, [0., 0., size[0], size[1]], PAPER, 1.);
    if let Err(e) = item.valid() {
        discard(storage, [&item]);
        return Err(e);
    }
    Ok(item)
}

fn picture(
    storage: &Storage,
    name: String,
    ext: &str,
    bytes: &[u8],
    width: Option<f64>,
) -> Result<Item> {
    ensure!(
        bytes.len() as u64 <= MAX_IMAGE,
        "This picture is over 64 MB"
    );
    let image = decode(bytes)?;
    let pixels = [image.width(), image.height()];
    let (turns, mirror) = exif_orientation(bytes);
    let [w, h] = if turns % 2 == 1 {
        [pixels[1], pixels[0]]
    } else {
        pixels
    };
    let width = width.unwrap_or(f64::from(w).min(WIDTH));
    let key = storage.add(ext, bytes)?;
    save_preview(storage, &key, &image);
    item(
        storage,
        Shape::Image(Picture {
            asset: key,
            name,
            pixels: Some(pixels),
            turns,
            mirror,
            ..Picture::default()
        }),
        [width, width * f64::from(h) / f64::from(w)],
    )
}

fn movie(
    storage: &Storage,
    name: String,
    ext: &str,
    bytes: &[u8],
    width: Option<f64>,
) -> Result<Item> {
    let pixels = video::size(bytes, ext).context("This video is damaged or has no picture")?;
    let width = width.unwrap_or(f64::from(pixels[0]).min(WIDTH));
    let height = width * f64::from(pixels[1]) / f64::from(pixels[0]);
    let key = storage.add(ext, bytes)?;
    item(
        storage,
        Shape::Video(Picture {
            asset: key,
            name,
            pixels: Some(pixels),
            ..Picture::default()
        }),
        [width, height],
    )
}

fn model(
    storage: &Storage,
    name: String,
    ext: &str,
    bytes: &[u8],
    width: Option<f64>,
) -> Result<Item> {
    ensure!(!bytes.is_empty(), "This model is empty");
    let side = width.unwrap_or(MODEL_SIDE);
    let key = storage.add(ext, bytes)?;
    let model = Model {
        asset: key,
        name,
        ..Model::default()
    };
    item(storage, Shape::Model(Box::new(model)), [side, side])
}

/// The files of a dropped ZIP. Each is only decompressed when it is asked for, so
/// that one is in memory at a time and what is not used costs nothing.
struct Zipped<'a> {
    zip: RefCell<zip::ZipArchive<Cursor<&'a [u8]>>>,
    /// Names and places, without what an operating system hides in there.
    files: Vec<(String, usize)>,
    /// Bytes decompressed so far.
    total: Cell<u64>,
}

impl<'a> Zipped<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self> {
        let damaged = "This ZIP file is damaged";
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).context(damaged)?;
        ensure!(zip.len() <= ZIP_ENTRIES, "This ZIP has too many files");
        ensure!(
            zip.index_for_name("board.json").is_none(),
            "This is a Refdesk board. Open it instead of adding it to a board"
        );
        let mut files = Vec::new();
        for n in 0..zip.len() {
            let entry = zip.by_index(n).context(damaged)?;
            let name = entry.name().context(damaged)?.into_owned();
            let hidden = name
                .split('/')
                .any(|part| part.starts_with('.') || part == "__MACOSX");
            if entry.is_file() && !hidden {
                files.push((name, n));
            }
        }
        Ok(Self {
            zip: RefCell::new(zip),
            files,
            total: Cell::new(0),
        })
    }

    /// The file at `n`, of at most `limit` bytes. What the ZIP says about its
    /// size is not believed.
    fn read(&self, n: usize, limit: u64) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        self.zip
            .borrow_mut()
            .by_index(n)
            .context("This ZIP file is damaged")?
            .take(limit + 1)
            .read_to_end(&mut data)
            .context("This ZIP file is damaged")?;
        let read = data.len() as u64;
        self.total.set(self.total.get() + read);
        ensure!(
            read <= limit && self.total.get() <= ZIP_BYTES,
            "This ZIP is too large"
        );
        Ok(data)
    }
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn base_name(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

/// The file that the model `name` in a ZIP calls `uri`: where it says, or else
/// the only one of that name, as when folders were lost in packing.
fn in_zip(files: &[(String, usize)], name: &str, uri: &str) -> Option<usize> {
    let mut path: Vec<&str> = name.split(['/', '\\']).collect();
    path.pop();
    for part in uri.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => drop(path.pop()),
            part => path.push(part),
        }
    }
    let at = |n: &str| {
        n.split(['/', '\\'])
            .filter(|p| !matches!(*p, "" | "."))
            .eq(path.iter().copied())
    };
    if let Some((_, n)) = files.iter().find(|(n, _)| at(n)) {
        return Some(*n);
    }
    let mut same = files.iter().filter(|(n, _)| base_name(n) == base_name(uri));
    match (same.next(), same.next()) {
        (Some((_, n)), None) => Some(*n),
        _ => None,
    }
}

/// A model in a ZIP, otherwise every picture in it.
fn archive(storage: &Storage, bytes: &[u8], width: Option<f64>) -> Result<Vec<Item>> {
    let zip = Zipped::new(bytes)?;
    let named = |kinds: &[&str], name: &str| kinds.contains(&extension(name).as_str());
    let models = ["glb", "gltf", "fbx", "obj", "stl", "ply"];
    // Named like a picture or model, one could go on inside itself without end.
    let add = |name: &str, data: &[u8], side: &gltf::Side| {
        ensure!(
            sniff(data, name) != Some(FileKind::Zip),
            "This ZIP has another ZIP inside. Extract it first"
        );
        one(storage, base_name(name), data, width, side)
    };
    if let Some((name, n)) = zip.files.iter().find(|(name, _)| named(&models, name)) {
        let side = |uri: &str| {
            let n = in_zip(&zip.files, name, uri)
                .with_context(|| format!("This model needs another file: {}", base_name(uri)))?;
            zip.read(n, MEDIA_LIMIT)
        };
        return add(name, &zip.read(*n, MEDIA_LIMIT)?, &side);
    }
    let pictures = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
    let mut out = Vec::new();
    for (name, n) in zip.files.iter().filter(|(name, _)| named(&pictures, name)) {
        let added = zip
            .read(*n, MAX_IMAGE)
            .and_then(|data| add(name, &data, &no_side));
        match added {
            Ok(items) => out.extend(items),
            Err(e) => {
                discard(storage, &out);
                return Err(e);
            }
        }
    }
    ensure!(
        !out.is_empty(),
        "This ZIP has no board, pictures or 3D model inside"
    );
    Ok(out)
}

fn no_side(uri: &str) -> Result<Vec<u8>> {
    bail!(
        "This model needs its other files too ({}). Add the whole folder, or its .zip",
        base_name(uri)
    )
}

fn one(
    storage: &Storage,
    name: &str,
    bytes: &[u8],
    width: Option<f64>,
    side: &gltf::Side,
) -> Result<Vec<Item>> {
    ensure!(
        width.is_none_or(|w| w > 0. && w <= 1e6),
        "width must be positive"
    );
    let kind = sniff(bytes, name).context("Refdesk cannot open this kind of file")?;
    let title = name.to_owned();
    let item = match kind {
        FileKind::Image(ext) => picture(storage, title, ext, bytes, width)?,
        FileKind::Video(ext) => movie(storage, title, ext, bytes, width)?,
        FileKind::Model(ext) => model(storage, title, ext, bytes, width)?,
        FileKind::Gltf => model(storage, title, "glb", &gltf::pack(bytes, side)?, width)?,
        FileKind::Zip => return archive(storage, bytes, width),
        FileKind::Svg => picture(storage, title, "png", &draw_svg(bytes)?, width)?,
        FileKind::Tiff | FileKind::Ico => {
            let image = decode(bytes)?;
            // Photos stay small as JPEG; transparency and icons need PNG.
            let (format, ext) = if kind == FileKind::Ico || image.color().has_alpha() {
                (ImageFormat::Png, "png")
            } else {
                (ImageFormat::Jpeg, "jpg")
            };
            picture(storage, title, ext, &encode(&image, format)?, width)?
        }
        FileKind::Pur => bail!("This is a PureRef board. Open it instead of adding it to a board"),
        // Drawn in a process of its own, which only the app starts.
        FileKind::Pdf => bail!("This is a PDF, not a picture"),
        FileKind::Heic => {
            bail!("Refdesk cannot read HEIC photos. Export it as JPG or PNG first")
        }
        FileKind::Avif => {
            bail!("Refdesk cannot read AVIF pictures. Export it as JPG or PNG first")
        }
        FileKind::Jxl => {
            bail!("Refdesk cannot read JPEG XL pictures. Export it as JPG or PNG first")
        }
    };
    Ok(vec![item])
}

/// Items for a file that is already in memory, such as a pasted picture. A
/// `.gltf` model can then only use data it carries itself.
///
/// The items have no id yet and sit at the origin; `Board::add_new` places them.
pub fn import_bytes(
    storage: &Storage,
    name: &str,
    bytes: &[u8],
    width: Option<f64>,
) -> Result<Vec<Item>> {
    ensure!(
        bytes.len() as u64 <= MEDIA_LIMIT,
        "This file is over 256 MB"
    );
    one(storage, base_name(name), bytes, width, &no_side)
}

/// Items for one file of any kind: a picture, video or 3D model, or a ZIP of
/// them. `.gltf` models take the files beside them along.
pub fn import(storage: &Storage, path: &Path, width: Option<f64>) -> Result<Vec<Item>> {
    import_with(storage, path, width, &open_any)
}

/// [`import`], with every file opened by `open`, also those beside a model.
pub fn import_with(
    storage: &Storage,
    path: &Path,
    width: Option<f64>,
    open: &Open,
) -> Result<Vec<Item>> {
    let name = path
        .file_name()
        .context("missing filename")?
        .to_string_lossy()
        .into_owned();
    let side = |uri: &str| {
        let mut found = Err(anyhow!("missing filename"));
        for place in beside(path, uri) {
            found = open(&place);
            if found.is_ok() {
                break;
            }
        }
        found
            .and_then(|file| read_file(file, MEDIA_LIMIT))
            .with_context(|| format!("This model needs another file: {}", base_name(uri)))
    };
    let bytes = read_file(open(path)?, MEDIA_LIMIT)?;
    one(storage, &name, &bytes, width, &side)
}

/// Where a file that the model at `path` names is looked for, in this order.
/// Only at or below the model's folder, never at an address elsewhere.
fn beside(path: &Path, uri: &str) -> Vec<PathBuf> {
    let dir = crate::platform::parent(path);
    let relative = Path::new(uri);
    let inside = relative
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    let mut places = vec![dir.join(base_name(uri))];
    if inside && dir.join(relative) != places[0] {
        places.insert(0, dir.join(relative));
    }
    places
}

/// For each file that the `.gltf` model at `path` needs, the places where
/// [`import_with`] looks for it, in its order. Empty for any other file.
pub fn side_files(path: &Path, open: &Open) -> Result<Vec<Vec<PathBuf>>> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gltf"))
    {
        return Ok(Vec::new());
    }
    let uris = gltf::side_files(&read_file(open(path)?, MEDIA_LIMIT)?);
    ensure!(
        uris.len() <= SIDE_FILES,
        "This model is made of too many files"
    );
    Ok(uris.iter().map(|uri| beside(path, uri)).collect())
}

/// Delete the staged files of items that will not be added after all.
pub fn discard<'a>(storage: &Storage, items: impl IntoIterator<Item = &'a Item>) {
    for (kind, key) in items.into_iter().flat_map(Item::assets) {
        let shared = matches!(storage, Storage::Packed(p) if p.index().members(kind).contains(key));
        if !shared {
            storage.discard(kind, key);
        }
    }
}
