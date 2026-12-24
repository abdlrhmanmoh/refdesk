//! A board that lives in memory only.

use refdesk_core::document::Document;
use refdesk_core::{AssetKind, Assets, Edit, Item, Picture, Pt, Shape, View, bounds};
use refdesk_ui::BoardSource;
use std::{
    collections::HashMap,
    io::Cursor,
    sync::{Arc, Mutex, PoisonError},
};

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Picture bytes by asset key, in memory only.
#[derive(Default)]
pub(crate) struct MemoryAssets {
    files: Mutex<HashMap<String, Vec<u8>>>,
}

impl Assets for MemoryAssets {
    fn bytes(&self, _kind: AssetKind, key: &str) -> anyhow::Result<Vec<u8>> {
        lock(&self.files)
            .get(key)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("no such picture: {key}"))
    }
}

pub(crate) struct MemoryBoard {
    pub doc: Document,
    pub assets: Arc<MemoryAssets>,
    pub selection: Vec<u64>,
    counter: u64,
    screen: Pt,
}

impl MemoryBoard {
    pub fn new() -> Self {
        Self {
            doc: Document::empty(),
            assets: Arc::new(MemoryAssets::default()),
            selection: vec![],
            counter: 0,
            screen: [1100., 740.],
        }
    }

    pub fn add_image(&mut self, name: &str, bytes: Vec<u8>) -> anyhow::Result<u64> {
        let dims = image::ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|e| anyhow::anyhow!("not a picture: {e}"))?
            .into_dimensions()
            .map_err(|e| anyhow::anyhow!("not a picture: {e}"))?;
        let ext = safe_ext(name).unwrap_or_else(|| sniff_ext(&bytes).to_string());
        self.counter += 1;
        let key = format!("img-{}.{}", self.counter, ext);
        lock(&self.assets.files).insert(key.clone(), bytes);
        let dims: [u32; 2] = [dims.0, dims.1];
        let [w, h] = dims.map(f64::from);
        let scale: f64 = (480. / w.max(1.)).min(1.);
        let [cx, cy] = self.doc.view.center;
        let bounds = [
            cx - w * scale / 2.,
            cy - h * scale / 2.,
            w * scale,
            h * scale,
        ];
        let id = self.doc.next;
        self.doc.next += 1;
        let item = Item::new(
            id,
            Shape::Image(Picture {
                asset: key,
                name: name.to_string(),
                pixels: Some(dims),
                ..Picture::default()
            }),
            bounds,
            "#ffffff",
            1.,
        );
        self.doc.items_mut().push(item);
        self.selection = vec![id];
        Ok(id)
    }
}

fn safe_ext(name: &str) -> Option<String> {
    let ext = name.rsplit('.').next()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" => Some(ext),
        _ => None,
    }
}

fn sniff_ext(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if bytes.starts_with(b"RIFF") {
        "webp"
    } else if bytes.starts_with(b"BM") {
        "bmp"
    } else {
        "jpg"
    }
}

impl BoardSource for MemoryBoard {
    fn items(&self) -> &Arc<Vec<Item>> {
        &self.doc.items
    }
    fn view(&self) -> View {
        self.doc.view
    }
    fn set_view(&mut self, view: View) {
        self.doc.view = view;
    }
    fn background(&self) -> Option<String> {
        self.doc.background.clone()
    }
    fn selection(&self) -> &[u64] {
        &self.selection
    }
    fn select(&mut self, ids: &[u64], add: bool) {
        if !add {
            self.selection.clear();
        }
        for &id in ids {
            if !self.selection.contains(&id) && self.doc.items.iter().any(|i| i.id == id) {
                self.selection.push(id);
            }
        }
    }
    fn toggle(&mut self, id: u64) {
        if let Some(n) = self.selection.iter().position(|&i| i == id) {
            self.selection.remove(n);
        } else {
            self.select(&[id], true);
        }
    }
    fn apply(&mut self, edit: Edit) {
        let next = self.doc.next;
        // Only a crop can fail, and there is none to make here.
        if let Ok(ids) = edit.apply(self.doc.items_mut(), next) {
            self.doc.next += ids.len() as u64;
        }
    }
    fn fit(&mut self) {
        if let Some(region) = self.area() {
            self.doc.view = View::fit(region, self.screen, 48.);
        }
    }
    fn focus_item(&mut self, id: u64) {
        if let Some(item) = self.doc.items.iter().find(|i| i.id == id) {
            self.doc.view = View::fit(item.outline(), self.screen, 48.);
            self.selection = vec![id];
        }
    }
    fn set_screen_size(&mut self, size: Pt) {
        self.screen = size;
    }
}

impl MemoryBoard {
    fn area(&self) -> Option<refdesk_core::Rect> {
        bounds(
            self.doc
                .items
                .iter()
                .filter(|i| !i.hidden)
                .map(Item::ink_bounds),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refdesk_core::Change;

    fn png_bytes() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(4, 3, image::Rgba([255, 0, 0, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn dropped_picture_becomes_an_item_that_edits_apply_to() {
        let mut board = MemoryBoard::new();
        let bytes = png_bytes();
        let id = board.add_image("red.png", bytes.clone()).unwrap();
        assert_eq!(board.doc.items.len(), 1);
        let stored = board
            .assets
            .bytes(AssetKind::Image, board.doc.items[0].asset().unwrap().1)
            .unwrap();
        assert_eq!(stored, bytes);

        let before = board.doc.items[0].bounds;
        board.select(&[id, 99], false);
        assert_eq!(board.selection, [id]);
        board.apply(Edit::Change(vec![(id, Change::Move([10., 20.]))]));
        assert_eq!(board.doc.items[0].bounds[0], before[0] + 10.);
        board.apply(Edit::Remove(vec![id]));
        assert!(board.doc.items.is_empty());
    }
}
