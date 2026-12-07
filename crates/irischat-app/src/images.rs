use gpui_kit::{RenderImage, Window};
use image::{Delay, Frame, ImageFormat, RgbaImage};
use irischat_core::media::{
    DecodedImage, LruCache, MediaKind, cache::decode_image_for_kind, unmask_obfuscated_media,
};
use smallvec::{SmallVec, smallvec};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

/// Converts a decoded RGBA buffer (single or multi-frame animated) into a GPUI `RenderImage`
/// in BGRA pixel order.
pub fn decoded_to_render_image(mut img: DecodedImage) -> Option<Arc<RenderImage>> {
    if !img.frames.is_empty() {
        let mut gpui_frames: SmallVec<[Frame; 1]> = SmallVec::with_capacity(img.frames.len());
        for mut f in img.frames {
            if f.width <= 0 || f.height <= 0 {
                continue;
            }
            let w = f.width as u32;
            let h = f.height as u32;
            let Some(expected) = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4))
            else {
                continue;
            };
            if f.rgba.len() < expected {
                continue;
            }
            f.rgba.truncate(expected);
            for px in f.rgba.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            if let Some(bgra) = RgbaImage::from_raw(w, h, f.rgba) {
                let delay = Delay::from_numer_denom_ms(f.delay_ms.max(16), 1);
                gpui_frames.push(Frame::from_parts(bgra, 0, 0, delay));
            }
        }
        if gpui_frames.is_empty() {
            return None;
        }
        return Some(Arc::new(RenderImage::new(gpui_frames)));
    }

    if img.width <= 0 || img.height <= 0 {
        return None;
    }
    let w = img.width as u32;
    let h = img.height as u32;
    let expected = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if img.rgba.len() < expected {
        return None;
    }
    img.rgba.truncate(expected);
    for px in img.rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let bgra = RgbaImage::from_raw(w, h, img.rgba)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(bgra)])))
}

/// Decodes raw encoded image bytes (PNG/JPEG/WebP/GIF) into a bounded preview `RenderImage`.
pub fn render_image_from_bytes(bytes: &[u8], kind: MediaKind) -> Option<Arc<RenderImage>> {
    let decoded = decode_image_for_kind(bytes, kind)?;
    decoded_to_render_image(decoded)
}

/// Decodes an image file at full resolution (clamped to `max_dim` if provided) for lightbox
/// display or composer thumbnails, returning `(image, width, height)`.
pub fn decode_file_to_render_image(
    path: &Path,
    max_dim: Option<u32>,
) -> Option<(Arc<RenderImage>, u32, u32)> {
    let bytes = unmask_obfuscated_media(std::fs::read(path).ok()?);
    let dyn_img = image::load_from_memory(&bytes).ok()?;
    let dyn_img = match max_dim {
        Some(limit) if dyn_img.width() > limit || dyn_img.height() > limit => {
            dyn_img.thumbnail(limit, limit)
        }
        _ => dyn_img,
    };
    let rgba = dyn_img.to_rgba8();
    let w = rgba.width();
    let h = rgba.height();
    let decoded = DecodedImage {
        width: w as i32,
        height: h as i32,
        rgba: rgba.into_raw(),
        frames: Vec::new(),
    };
    let render_img = decoded_to_render_image(decoded)?;
    Some((render_img, w, h))
}

/// Re-encodes arbitrary decoded/raw image bytes into PNG bytes + a compact thumbnail
/// for composer attachment previews (used for clipboard paste).
pub fn normalize_clipboard_image(bytes: &[u8]) -> Option<(Vec<u8>, Arc<RenderImage>)> {
    let dyn_img = image::load_from_memory(bytes).ok()?;
    let mut png_bytes = Vec::new();
    dyn_img
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .ok()?;
    let thumb = render_image_from_bytes(&png_bytes, MediaKind::Thumbnail)?;
    Some((png_bytes, thumb))
}

/// Bounded LRU cache of GPU-backed `RenderImage`s that explicitly drops evicted
/// textures from the GPUI sprite atlas via `window.drop_image(...)`.
pub struct RenderImageCache {
    inner: LruCache<Arc<RenderImage>>,
}

impl RenderImageCache {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            inner: LruCache::new(max_entries, max_bytes),
        }
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.inner.contains_key(key)
    }

    pub fn peek(&self, key: &str) -> Option<&Arc<RenderImage>> {
        self.inner.peek(key)
    }

    pub fn insert_and_drop(
        &mut self,
        key: String,
        img: Arc<RenderImage>,
        bytes: usize,
        window: &mut Window,
    ) -> Vec<String> {
        let evicted = self.inner.insert(key, img, bytes);
        let mut keys = Vec::with_capacity(evicted.len());
        for (k, old_img) in evicted {
            let _ = window.drop_image(old_img);
            keys.push(k);
        }
        keys
    }

    pub fn clear_and_drop(&mut self, window: &mut Window) -> Vec<String> {
        let evicted = self.inner.clear();
        let mut keys = Vec::with_capacity(evicted.len());
        for (k, old_img) in evicted {
            let _ = window.drop_image(old_img);
            keys.push(k);
        }
        keys
    }
}
