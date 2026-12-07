use crate::config::AppConfig;
use anyhow::{Result, anyhow};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};
use tokio::sync::{Mutex, Notify, Semaphore};
use tracing::debug;

const MAX_DISK_CACHE_BYTES: u64 = 150 * 1024 * 1024; // 150 MB
const MAX_DISK_CACHE_TTL: Duration = Duration::from_secs(14 * 24 * 3600); // 14 days
const MAX_DOWNLOAD_BYTES: usize = 25 * 1024 * 1024; // 25 MB safety cap
const MAX_CONCURRENT_DOWNLOADS: usize = 4;
const MAX_CONCURRENT_DECODES: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    /// Square cropped avatar (max 64x64 RGBA = ~16 KB)
    Avatar,
    /// Small inline thumbnail: multi-photo grid tiles, quote previews, emoticons, share icons (max 256px)
    Thumbnail,
    /// Single inline chat photo / share card banner (downscaled to max 480px longest side)
    InlinePhoto,
    /// Full-resolution lightbox image (max 2048px longest side, never kept in RAM cache)
    FullLightbox,
}

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: i32,
    pub height: i32,
    pub rgba: Vec<u8>,
}

impl DecodedImage {
    pub fn byte_len(&self) -> usize {
        self.rgba.len()
    }
}

/// Decodes raw image bytes into a bounded RGBA buffer tailored for `kind`.
/// Runs on Tokio's blocking thread pool so GTK's UI thread never stalls and
/// full-resolution multi-megapixel photos aren't held uncompressed in RAM.
pub fn decode_image_for_kind(bytes: &[u8], kind: MediaKind) -> Option<DecodedImage> {
    let dyn_img = image::load_from_memory(bytes).ok()?;
    process_decoded_image(dyn_img, kind)
}

/// Owned variant that drops the compressed input buffer immediately after decoding
/// so peak RAM stays minimal during resize.
pub fn decode_owned_for_kind(bytes: Vec<u8>, kind: MediaKind) -> Option<DecodedImage> {
    let dyn_img = image::load_from_memory(&bytes).ok()?;
    drop(bytes);
    process_decoded_image(dyn_img, kind)
}

fn process_decoded_image(dyn_img: image::DynamicImage, kind: MediaKind) -> Option<DecodedImage> {
    let (w, h) = (dyn_img.width(), dyn_img.height());
    if w == 0 || h == 0 {
        return None;
    }

    let processed = match kind {
        MediaKind::Avatar => {
            let side = w.min(h);
            let x = (w - side) / 2;
            let y = (h - side) / 2;
            let cropped = dyn_img.crop_imm(x, y, side, side);
            drop(dyn_img);
            if side > 64 {
                cropped.resize_exact(64, 64, image::imageops::FilterType::Triangle)
            } else {
                cropped
            }
        }
        MediaKind::Thumbnail => {
            const MAX_THUMB_DIM: u32 = 256;
            if w > MAX_THUMB_DIM || h > MAX_THUMB_DIM {
                dyn_img.resize(
                    MAX_THUMB_DIM,
                    MAX_THUMB_DIM,
                    image::imageops::FilterType::Triangle,
                )
            } else {
                dyn_img
            }
        }
        MediaKind::InlinePhoto => {
            const MAX_INLINE_DIM: u32 = 480;
            if w > MAX_INLINE_DIM || h > MAX_INLINE_DIM {
                dyn_img.resize(
                    MAX_INLINE_DIM,
                    MAX_INLINE_DIM,
                    image::imageops::FilterType::Triangle,
                )
            } else {
                dyn_img
            }
        }
        MediaKind::FullLightbox => {
            const MAX_LIGHTBOX_DIM: u32 = 2048;
            if w > MAX_LIGHTBOX_DIM || h > MAX_LIGHTBOX_DIM {
                dyn_img.resize(
                    MAX_LIGHTBOX_DIM,
                    MAX_LIGHTBOX_DIM,
                    image::imageops::FilterType::CatmullRom,
                )
            } else {
                dyn_img
            }
        }
    };

    let rgba_img = processed.into_rgba8();
    let (rw, rh) = rgba_img.dimensions();
    Some(DecodedImage {
        width: rw as i32,
        height: rh as i32,
        rgba: rgba_img.into_raw(),
    })
}

pub fn media_path_in_dir(dir: &Path, url: &str) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    let hash = hex::encode(hasher.finalize());
    dir.join(format!("{hash}.img"))
}

pub fn cached_media_path_if_exists(url: &str) -> Option<PathBuf> {
    let path = media_path_in_dir(&AppConfig::cache_dir().join("media"), url);
    path.is_file().then_some(path)
}

#[derive(Clone)]
pub struct MediaCache {
    dir: PathBuf,
    http: reqwest::Client,
    in_flight: Arc<Mutex<HashMap<String, Arc<Notify>>>>,
    download_sem: Arc<Semaphore>,
    decode_sem: Arc<Semaphore>,
}

impl MediaCache {
    pub fn new() -> Result<Self> {
        let dir = AppConfig::cache_dir().join("media");
        std::fs::create_dir_all(&dir)?;
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(20))
            .pool_max_idle_per_host(4)
            .pool_idle_timeout(Duration::from_secs(30))
            .user_agent("Mozilla/5.0 IrisChat/0.1")
            .build()?;
        let cache = Self {
            dir,
            http,
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            download_sem: Arc::new(Semaphore::new(MAX_CONCURRENT_DOWNLOADS)),
            decode_sem: Arc::new(Semaphore::new(MAX_CONCURRENT_DECODES)),
        };
        cache.spawn_background_prune();
        Ok(cache)
    }

    pub fn path_for_url(&self, url: &str) -> PathBuf {
        media_path_in_dir(&self.dir, url)
    }

    fn is_stale(active_gen: &AtomicU64, req_gen: Option<u64>) -> bool {
        req_gen.is_some_and(|g| g != active_gen.load(Ordering::Relaxed))
    }

    /// Downloads (or reads from disk cache) bytes + local path for a URL.
    /// Concurrent requests for the same URL wait on the single HTTP fetch instead of dropping.
    pub async fn fetch_bytes(&self, url: &str) -> Result<(PathBuf, Vec<u8>)> {
        let path = self.path_for_url(url);
        if let Ok(bytes) = tokio::fs::read(&path).await
            && !bytes.is_empty()
        {
            return Ok((path, bytes));
        }

        loop {
            let waiter = {
                let mut guard = self.in_flight.lock().await;
                if let Some(notify) = guard.get(url) {
                    Some(notify.clone())
                } else {
                    guard.insert(url.to_string(), Arc::new(Notify::new()));
                    None
                }
            };

            if let Some(notify) = waiter {
                notify.notified().await;
                if let Ok(bytes) = tokio::fs::read(&path).await
                    && !bytes.is_empty()
                {
                    return Ok((path, bytes));
                }
                continue;
            }
            break;
        }

        let fetch_res = async {
            let _dl_permit = self
                .download_sem
                .acquire()
                .await
                .map_err(|_| anyhow!("Media download semaphore closed"))?;
            let resp = self.http.get(url).send().await?;
            if !resp.status().is_success() {
                return Err(anyhow!("HTTP {} downloading media", resp.status()));
            }
            if let Some(cl) = resp.content_length()
                && cl as usize > MAX_DOWNLOAD_BYTES
            {
                return Err(anyhow!("Media exceeds size cap ({cl} bytes)"));
            }
            let bytes = resp.bytes().await?.to_vec();
            if bytes.is_empty() {
                return Err(anyhow!("Empty media response"));
            }
            if bytes.len() > MAX_DOWNLOAD_BYTES {
                return Err(anyhow!("Media exceeds size cap ({} bytes)", bytes.len()));
            }
            let _ = tokio::fs::write(&path, &bytes).await;
            Ok((path, bytes))
        }
        .await;

        {
            let mut guard = self.in_flight.lock().await;
            if let Some(notify) = guard.remove(url) {
                notify.notify_waiters();
            }
        }

        fetch_res
    }

    /// Fetches + decodes/downscales off the GTK main thread with bounded concurrency,
    /// bailing out early if the user has already switched to another room.
    pub async fn fetch_decoded_if_current(
        &self,
        url: &str,
        kind: MediaKind,
        active_gen: &AtomicU64,
        req_gen: Option<u64>,
    ) -> Result<Option<(PathBuf, DecodedImage)>> {
        if Self::is_stale(active_gen, req_gen) {
            return Ok(None);
        }

        let (path, bytes) = self.fetch_bytes(url).await?;
        if Self::is_stale(active_gen, req_gen) {
            return Ok(None);
        }

        let _decode_permit = self
            .decode_sem
            .acquire()
            .await
            .map_err(|_| anyhow!("Media decode semaphore closed"))?;
        if Self::is_stale(active_gen, req_gen) {
            return Ok(None);
        }

        let decoded = tokio::task::spawn_blocking(move || decode_owned_for_kind(bytes, kind))
            .await
            .map_err(|e| anyhow!("Image decode task failed: {e}"))?
            .ok_or_else(|| anyhow!("Unsupported or corrupt image data"))?;

        if Self::is_stale(active_gen, req_gen) {
            return Ok(None);
        }

        Ok(Some((path, decoded)))
    }

    fn spawn_background_prune(&self) {
        let dir = self.dir.clone();
        tokio::task::spawn_blocking(move || {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                return;
            };
            let now = SystemTime::now();
            let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
            let mut total: u64 = 0;
            let mut expired_removed = 0usize;
            for entry in entries.flatten() {
                let path = entry.path();
                if let Ok(meta) = entry.metadata()
                    && meta.is_file()
                {
                    let len = meta.len();
                    let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    if let Ok(age) = now.duration_since(mtime)
                        && age > MAX_DISK_CACHE_TTL
                    {
                        if std::fs::remove_file(&path).is_ok() {
                            expired_removed += 1;
                        }
                        continue;
                    }
                    total = total.saturating_add(len);
                    files.push((path, len, mtime));
                }
            }
            let mut size_removed = 0usize;
            if total > MAX_DISK_CACHE_BYTES {
                // Evict oldest files first until below 80% of cap
                files.sort_by_key(|(_, _, mtime)| *mtime);
                let target = (MAX_DISK_CACHE_BYTES * 4) / 5;
                for (path, len, _) in files {
                    if total <= target {
                        break;
                    }
                    if std::fs::remove_file(&path).is_ok() {
                        total = total.saturating_sub(len);
                        size_removed += 1;
                    }
                }
            }
            if expired_removed > 0 || size_removed > 0 {
                debug!(
                    expired_removed,
                    size_removed,
                    remaining_mb = total / (1024 * 1024),
                    "Pruned media disk cache"
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn make_png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([120, 180, 220, 255]));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    #[test]
    fn decode_respects_size_caps_per_media_kind() {
        let png = make_png_bytes(1200, 800);

        let av = decode_owned_for_kind(png.clone(), MediaKind::Avatar).unwrap();
        assert_eq!((av.width, av.height), (64, 64));
        assert_eq!(av.byte_len(), 64 * 64 * 4);

        let thumb = decode_owned_for_kind(png.clone(), MediaKind::Thumbnail).unwrap();
        assert!(thumb.width <= 256 && thumb.height <= 256);

        let inline = decode_owned_for_kind(png, MediaKind::InlinePhoto).unwrap();
        assert!(inline.width <= 480 && inline.height <= 480);
    }

    #[tokio::test]
    async fn stale_room_generation_skips_fetch_and_decode() {
        let cache = MediaCache::new().unwrap();
        let active_gen = AtomicU64::new(5);
        // Unreachable URL should never even be contacted when generation is stale
        let res = cache
            .fetch_decoded_if_current(
                "http://127.0.0.1:1/never-fetched.png",
                MediaKind::InlinePhoto,
                &active_gen,
                Some(4),
            )
            .await
            .unwrap();
        assert!(res.is_none());
    }
}
