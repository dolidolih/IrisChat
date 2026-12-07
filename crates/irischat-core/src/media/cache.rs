use crate::config::AppConfig;
use anyhow::{Result, anyhow};
use image::AnimationDecoder;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};
use tokio::sync::{Mutex, Notify, Semaphore};
use tracing::debug;

const MAX_DISK_CACHE_BYTES: u64 = 150 * 1024 * 1024; // 150 MB
const MAX_DISK_CACHE_TTL: Duration = Duration::from_secs(14 * 24 * 3600); // 14 days
const MAX_DOWNLOAD_BYTES: usize = 25 * 1024 * 1024; // 25 MB safety cap
const MAX_CONCURRENT_DOWNLOADS: usize = 4;
const MAX_CONCURRENT_DECODES: usize = 2;
const MAX_ANIM_EMOTICON_DIM: u32 = 152;
const MAX_ANIM_EMOTICON_FRAMES: usize = 36;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    /// Square cropped avatar (max 64x64 RGBA = ~16 KB)
    Avatar,
    /// Small inline thumbnail: multi-photo grid tiles, quote previews, share icons (max 256px)
    Thumbnail,
    /// Chat emoticon / sticker (static up to 256px, or multi-frame animated WebP/GIF up to 180px)
    Emoticon,
    /// Single inline chat photo / share card banner (downscaled to max 480px longest side)
    InlinePhoto,
    /// Full-resolution lightbox image (max 2048px longest side, never kept in RAM cache)
    FullLightbox,
}

#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub width: i32,
    pub height: i32,
    pub rgba: Vec<u8>,
    pub delay_ms: u32,
}

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: i32,
    pub height: i32,
    pub rgba: Vec<u8>,
    /// Populated with all animation frames when `frame_count > 1` (in which case `rgba` is empty).
    pub frames: Vec<DecodedFrame>,
}

impl DecodedImage {
    pub fn byte_len(&self) -> usize {
        if self.frames.is_empty() {
            self.rgba.len()
        } else {
            self.frames.iter().map(|f| f.rgba.len()).sum()
        }
    }
}

fn has_known_image_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || bytes.starts_with(b"\xFF\xD8\xFF")
}

/// Computes the deterministic 128-byte LFSR stream used to unmask obfuscated
/// animated sticker headers (`RIFF....WEBP` / `GIF89a`).
fn obfuscation_header_mask() -> &'static [u8; 128] {
    static MASK: OnceLock<[u8; 128]> = OnceLock::new();
    MASK.get_or_init(|| {
        let key = b"a271730728cbe141e47fd9d677e9006d";
        let mut seq: [u32; 3] = [301_989_938, 623_357_073, (-2_004_086_252_i32) as u32];
        for i in 0..4 {
            seq[0] = (key[i] as u32) | seq[0].wrapping_shl(8);
            seq[1] = (key[4 + i] as u32) | seq[1].wrapping_shl(8);
            seq[2] = (key[8 + i] as u32) | seq[2].wrapping_shl(8);
        }
        let mut out = [0u8; 128];
        for byte_slot in &mut out {
            let mut flag1: u8 = 1;
            let mut flag2: u8 = 0;
            let mut result: u8 = 0;
            for _ in 0..8 {
                let v10 = seq[0] >> 1;
                if (seq[0] & 1) != 0 {
                    seq[0] = v10 ^ 0xC000_0031;
                    let v12 = seq[1] >> 1;
                    if (seq[1] & 1) != 0 {
                        seq[1] = (v12 | 0xC000_0000) ^ 0x2000_0010;
                        flag1 = 1;
                    } else {
                        seq[1] = v12 & 0x3FFF_FFFF;
                        flag1 = 0;
                    }
                } else {
                    seq[0] = v10;
                    let v11 = seq[2] >> 1;
                    if (seq[2] & 1) != 0 {
                        seq[2] = (v11 | 0xF000_0000) ^ 0x0800_0001;
                        flag2 = 1;
                    } else {
                        seq[2] = v11 & 0x0FFF_FFFF;
                        flag2 = 0;
                    }
                }
                result = (flag1 ^ flag2) | (result << 1);
            }
            *byte_slot = result;
        }
        out
    })
}

/// Automatically unmasks animated sticker payloads whose first 128 bytes are
/// XOR-obfuscated. Standard unencrypted PNG/JPEG/GIF/WebP buffers pass through untouched.
pub fn unmask_obfuscated_media(mut bytes: Vec<u8>) -> Vec<u8> {
    if bytes.len() < 12 || has_known_image_magic(&bytes) {
        return bytes;
    }
    let mask = obfuscation_header_mask();
    let mut probe = [0u8; 12];
    for i in 0..12 {
        probe[i] = bytes[i] ^ mask[i];
    }
    if has_known_image_magic(&probe) {
        let n = bytes.len().min(mask.len());
        for i in 0..n {
            bytes[i] ^= mask[i];
        }
    }
    bytes
}

fn decode_animated_emoticon(bytes: &[u8]) -> Option<DecodedImage> {
    let raw_frames: Vec<image::Frame> =
        if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            let decoder = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).ok()?;
            if !decoder.has_animation() {
                return None;
            }
            decoder.into_frames().collect_frames().ok()?
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).ok()?;
            let frames = decoder.into_frames().collect_frames().ok()?;
            if frames.len() <= 1 {
                return None;
            }
            frames
        } else {
            return None;
        };

    if raw_frames.is_empty() {
        return None;
    }

    let total = raw_frames.len();
    let stride = total.div_ceil(MAX_ANIM_EMOTICON_FRAMES).max(1);
    let mut frames: Vec<DecodedFrame> = Vec::with_capacity(total.min(MAX_ANIM_EMOTICON_FRAMES));

    let mut pending_delay: u32 = 0;
    for (idx, frame) in raw_frames.into_iter().enumerate() {
        let (num, den) = frame.delay().numer_denom_ms();
        let raw_ms = num.checked_div(den).unwrap_or(80);
        let frame_ms = if raw_ms == 0 {
            80
        } else {
            raw_ms.clamp(16, 5000)
        };
        pending_delay = pending_delay.saturating_add(frame_ms);

        let keep = idx % stride == 0 || idx + 1 == total;
        if !keep {
            continue;
        }

        let buf = frame.into_buffer();
        let (w, h) = buf.dimensions();
        if w == 0 || h == 0 {
            continue;
        }
        let rgba_img = if w > MAX_ANIM_EMOTICON_DIM || h > MAX_ANIM_EMOTICON_DIM {
            image::DynamicImage::ImageRgba8(buf)
                .resize(
                    MAX_ANIM_EMOTICON_DIM,
                    MAX_ANIM_EMOTICON_DIM,
                    image::imageops::FilterType::Triangle,
                )
                .into_rgba8()
        } else {
            buf
        };
        let (rw, rh) = rgba_img.dimensions();
        frames.push(DecodedFrame {
            width: rw as i32,
            height: rh as i32,
            rgba: rgba_img.into_raw(),
            delay_ms: pending_delay.clamp(16, 5000),
        });
        pending_delay = 0;
    }

    if frames.is_empty() {
        return None;
    }
    if frames.len() == 1 {
        let f = frames.remove(0);
        return Some(DecodedImage {
            width: f.width,
            height: f.height,
            rgba: f.rgba,
            frames: Vec::new(),
        });
    }
    let width = frames[0].width;
    let height = frames[0].height;
    Some(DecodedImage {
        width,
        height,
        rgba: Vec::new(),
        frames,
    })
}

/// Decodes raw image bytes into a bounded RGBA buffer tailored for `kind`.
/// Runs on Tokio's blocking thread pool so the UI thread never stalls and
/// full-resolution multi-megapixel photos aren't held uncompressed in RAM.
pub fn decode_image_for_kind(bytes: &[u8], kind: MediaKind) -> Option<DecodedImage> {
    decode_owned_for_kind(bytes.to_vec(), kind)
}

/// Owned variant that unmasks obfuscated sticker headers, decodes animated WebP/GIF
/// frames when appropriate, and drops the compressed buffer immediately so peak RAM stays low.
pub fn decode_owned_for_kind(bytes: Vec<u8>, kind: MediaKind) -> Option<DecodedImage> {
    let bytes = unmask_obfuscated_media(bytes);
    if kind == MediaKind::Emoticon
        && let Some(animated) = decode_animated_emoticon(&bytes)
    {
        return Some(animated);
    }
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
        MediaKind::Thumbnail | MediaKind::Emoticon => {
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
        frames: Vec::new(),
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
            let bytes = unmask_obfuscated_media(bytes);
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

    #[test]
    fn unmask_obfuscated_webp_and_gif_headers() {
        let mask = obfuscation_header_mask();
        // Verify first 4 bytes match known RIFF XOR signature (0x52,0x49,0x46,0x46 -> 0xb5,0xe4,0x04,0x1d)
        assert_eq!(b'R' ^ mask[0], 0xb5);
        assert_eq!(b'I' ^ mask[1], 0xe4);
        assert_eq!(b'F' ^ mask[2], 0x04);
        assert_eq!(b'F' ^ mask[3], 0x1d);

        let mut plain_webp = vec![0u8; 200];
        plain_webp[0..4].copy_from_slice(b"RIFF");
        plain_webp[8..12].copy_from_slice(b"WEBP");
        plain_webp[12..16].copy_from_slice(b"VP8X");
        let mut obfuscated = plain_webp.clone();
        for i in 0..128 {
            obfuscated[i] ^= mask[i];
        }
        assert!(!has_known_image_magic(&obfuscated));
        let restored = unmask_obfuscated_media(obfuscated);
        assert_eq!(restored, plain_webp);

        // Plain PNG must remain untouched
        let png = make_png_bytes(16, 16);
        assert_eq!(unmask_obfuscated_media(png.clone()), png);
    }

    #[test]
    fn animated_gif_emoticon_decodes_multiple_frames() {
        use image::codecs::gif::GifEncoder;
        use image::{Delay, Frame};

        let mut gif_bytes = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut gif_bytes);
            let f1 = Frame::from_parts(
                image::RgbaImage::from_pixel(32, 32, image::Rgba([255, 0, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(60, 1),
            );
            let f2 = Frame::from_parts(
                image::RgbaImage::from_pixel(32, 32, image::Rgba([0, 255, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(80, 1),
            );
            enc.encode_frames([f1, f2]).unwrap();
        }

        // Also obfuscate the GIF header to verify end-to-end unmask + animation decode
        let mask = obfuscation_header_mask();
        let mut obf = gif_bytes.clone();
        for i in 0..obf.len().min(128) {
            obf[i] ^= mask[i];
        }

        let decoded = decode_owned_for_kind(obf, MediaKind::Emoticon).unwrap();
        assert_eq!(decoded.frames.len(), 2);
        assert_eq!((decoded.width, decoded.height), (32, 32));
        assert!(decoded.rgba.is_empty());
        assert_eq!(decoded.byte_len(), 2 * 32 * 32 * 4);
    }

    #[test]
    #[ignore = "Manual media decode inspection via IRISCHAT_TEST_MEDIA_FILES"]
    fn inspect_local_media_files() {
        let list = std::env::var("IRISCHAT_TEST_MEDIA_FILES").expect("set IRISCHAT_TEST_MEDIA_FILES");
        for path in list.split(',').filter(|s| !s.trim().is_empty()) {
            let bytes = std::fs::read(path.trim()).expect("read media file");
            let decoded = decode_owned_for_kind(bytes, MediaKind::Emoticon)
                .unwrap_or_else(|| panic!("failed to decode {path}"));
            let delays: Vec<u32> = decoded.frames.iter().take(5).map(|f| f.delay_ms).collect();
            println!(
                "{path}: {}x{}, frames={}, total_kb={}, sample_delays_ms={delays:?}",
                decoded.width,
                decoded.height,
                decoded.frames.len().max(1),
                decoded.byte_len() / 1024
            );
        }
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
