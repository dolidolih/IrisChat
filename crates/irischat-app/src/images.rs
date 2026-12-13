use image::ImageFormat;
use irischat_core::media::{
    DecodedImage, LruCache, MediaKind, cache::decode_image_for_kind, unmask_obfuscated_media,
};
use rune::{Image, ImageCache, ImageLimits, Waker};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

/// Streaming threshold for animated WebP/GIF emoticons: keeps at most 2 decoded frames in RAM
/// for larger stickers while animating smoothly on Rune's shared animation thread.
const EMOTICON_STREAM_THRESHOLD_BYTES: usize = 512 * 1024;

/// Bounded LRU cache of `rune::Image` handles backed by a shared `ImageCache`.
/// Dropping evicted `Image` handles releases their GPU atlas slots automatically.
pub struct RuneImageCache {
    cache: ImageCache,
    inner: LruCache<Image>,
}

impl RuneImageCache {
    pub fn new(waker: Waker, max_entries: usize, max_bytes: usize) -> Self {
        Self {
            cache: ImageCache::new(waker),
            inner: LruCache::new(max_entries, max_bytes),
        }
    }

    pub fn rebind_waker(&mut self, waker: Waker) {
        self.cache = ImageCache::new(waker);
    }

    pub fn image_cache(&self) -> &ImageCache {
        &self.cache
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.inner.contains_key(key)
    }

    pub fn peek(&self, key: &str) -> Option<&Image> {
        self.inner.peek(key)
    }

    pub fn insert(&mut self, key: String, img: Image, bytes: usize) -> Vec<String> {
        self.inner
            .insert(key, img, bytes)
            .into_iter()
            .map(|(k, _)| k)
            .collect()
    }

    pub fn clear(&mut self) -> Vec<String> {
        self.inner.clear().into_iter().map(|(k, _)| k).collect()
    }

    /// Uploads a decoded static RGBA buffer OR streams an animated WebP/GIF from `path`
    /// directly via `rune-image`'s native animation engine.
    pub fn build_media_image(
        &self,
        decoded: DecodedImage,
        path: &Path,
        kind: MediaKind,
    ) -> Option<(Image, usize)> {
        if kind == MediaKind::Emoticon && !decoded.frames.is_empty() && path.is_file() {
            let limits = ImageLimits::default()
                .with_stream_animations_over(EMOTICON_STREAM_THRESHOLD_BYTES as u64);
            let img = self.cache.file_with_limits(path, 172.0, 2.0, limits);
            let approx_bytes = decoded.byte_len().min(EMOTICON_STREAM_THRESHOLD_BYTES * 2);
            return Some((img, approx_bytes.max(64 * 1024)));
        }
        let approx_bytes = decoded.byte_len().max(16 * 1024);
        let img = decoded_to_rune_image(&self.cache, decoded)?;
        Some((img, approx_bytes))
    }

    pub fn insert_media(
        &mut self,
        key: String,
        decoded: DecodedImage,
        path: &Path,
        kind: MediaKind,
    ) -> Vec<String> {
        let Some((img, bytes)) = self.build_media_image(decoded, path, kind) else {
            return Vec::new();
        };
        self.insert(key, img, bytes)
    }
}

/// Uploads a decoded single-frame RGBA buffer straight into `ImageCache` (zero re-decoding).
pub fn decoded_to_rune_image(cache: &ImageCache, mut img: DecodedImage) -> Option<Image> {
    if !img.frames.is_empty() {
        let f = img.frames.remove(0);
        if f.width <= 0 || f.height <= 0 {
            return None;
        }
        let w = f.width as u32;
        let h = f.height as u32;
        let expected = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        if f.rgba.len() < expected {
            return None;
        }
        let mut rgba = f.rgba;
        rgba.truncate(expected);
        return Some(cache.rgba(w, h, Arc::<[u8]>::from(rgba)));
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
    Some(cache.rgba(w, h, Arc::<[u8]>::from(img.rgba)))
}

/// Decodes raw encoded image bytes (PNG/JPEG/WebP/GIF) into a bounded preview `Image`.
pub fn rune_image_from_bytes(
    cache: &ImageCache,
    bytes: &[u8],
    kind: MediaKind,
) -> Option<Image> {
    let decoded = decode_image_for_kind(bytes, kind)?;
    decoded_to_rune_image(cache, decoded)
}

/// Decodes a local image file at full resolution (clamped to `max_dim` if provided) for the
/// Lightbox window, returning `(image, width, height)`.
pub fn decode_file_to_rune_image(
    cache: &ImageCache,
    path: &Path,
    max_dim: Option<u32>,
) -> Option<(Image, u32, u32)> {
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
    let img = cache.rgba(w, h, Arc::<[u8]>::from(rgba.into_raw()));
    Some((img, w, h))
}

/// Re-encodes arbitrary decoded/raw image bytes into PNG bytes + a compact thumbnail `Image`
/// for composer attachment previews (used for clipboard paste).
pub fn normalize_clipboard_image(cache: &ImageCache, bytes: &[u8]) -> Option<(Vec<u8>, Image)> {
    let dyn_img = image::load_from_memory(bytes).ok()?;
    let mut png_bytes = Vec::new();
    dyn_img
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .ok()?;
    let thumb = rune_image_from_bytes(cache, &png_bytes, MediaKind::Thumbnail)?;
    Some((png_bytes, thumb))
}
