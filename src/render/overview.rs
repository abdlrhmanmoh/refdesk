//! A pan moves every reference by the same amount. While dragging a fully
//! visible board, translate one raster instead of issuing thousands of draws.
use super::*;
use std::sync::{Arc, Weak};

const MIN_ITEMS: usize = 500;
const MAX_PIXELS: f64 = 8_388_608.; // At most 32 MiB in addition to the image cache.

pub struct Overview {
    surface: ImageSurface,
    items: Weak<Vec<Item>>,
    view: View,
    screen: Pt,
    scale: (f64, f64),
}

impl Overview {
    fn capture(b: &mut Board, screen: Pt, scale: (f64, f64)) -> Option<Self> {
        let view = b.doc.view;
        let (w, h) = ((screen[0] * scale.0).ceil(), (screen[1] * scale.1).ceil());
        if w * h > MAX_PIXELS || !b.images.settled() {
            return None;
        }
        // A clipped overview could expose empty strips during the drag.
        // Keep annotations on the normal path (ink can extend beyond bounds).
        let [left, top, width, height] = view.region(screen);
        if !b.doc.items.iter().all(|item| {
            let [x, y, w, h] = item.bounds;
            matches!(item.shape, Shape::Image { .. })
                && x >= left
                && y >= top
                && x + w <= left + width
                && y + h <= top + height
        }) {
            return None;
        }
        let surface = ImageSurface::create(Format::Rgb24, w as i32, h as i32).ok()?;
        surface.set_device_scale(scale.0, scale.1);
        let c = Context::new(&surface).ok()?;
        canvas(&c, b, screen, view, Overlays::default());
        c.status().ok()?;
        Some(Self {
            surface,
            items: Arc::downgrade(&b.doc.items),
            view,
            screen,
            scale,
        })
    }

    pub fn pan(
        layer: &mut Option<Self>,
        c: &Context,
        b: &mut Board,
        screen: Pt,
        overlays: Overlays,
    ) -> bool {
        let view = b.doc.view;
        let scale = [overlays.pixel_ratio(c); 2].into();
        if b.doc.items.len() < MIN_ITEMS || !b.selection.is_empty() {
            *layer = None;
            return false;
        }
        // Document edits go through Arc::make_mut, detaching any weak snapshot.
        if layer.as_ref().is_none_or(|old| {
            old.scale != scale
                || old.screen != screen
                || old.view.zoom != view.zoom
                || !old.items.ptr_eq(&Arc::downgrade(&b.doc.items))
        }) {
            *layer = Self::capture(b, screen, scale);
        }
        let Some(old) = layer else { return false };
        let [x, y] = view.screen(old.view.center, screen);
        let _ = c.save();
        ink(c, BG);
        let _ = c.paint();
        let _ = c.set_source_surface(&old.surface, x - screen[0] / 2., y - screen[1] / 2.);
        c.source().set_filter(cairo::Filter::Nearest);
        let _ = c.paint();
        let _ = c.restore();
        // The first capture can itself have requested higher-resolution images.
        // Show that frame once, but never freeze placeholders or stale detail.
        if !b.images.settled() {
            *layer = None;
        }
        true
    }
}
