pub mod creative;
pub mod editor;
pub mod video_mf;
pub use creative::*;
pub use editor::*;

use fast_image_resize as fir;
use image::{codecs::jpeg::JpegEncoder, GenericImageView, ImageReader};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{BufWriter, Cursor},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex, OnceLock,
    },
    time::Instant,
};
use thiserror::Error;

pub const RENDER_VERSION: u32 = 2;

const THUMB_MAX_DIM: u32 = 320;

thread_local! {
    static RESIZER: RefCell<fir::Resizer> = RefCell::new(fir::Resizer::new());
}

fn simd_resize_rgb8(img: image::DynamicImage, max_dim: u32) -> image::RgbImage {
    let rgb = img.into_rgb8();
    let (w, h) = rgb.dimensions();
    if w <= max_dim && h <= max_dim {
        return rgb;
    }
    let (nw, nh) = if w >= h {
        let nh = ((u64::from(h) * u64::from(max_dim)) / u64::from(w)).max(1) as u32;
        (max_dim, nh)
    } else {
        let nw = ((u64::from(w) * u64::from(max_dim)) / u64::from(h)).max(1) as u32;
        (nw, max_dim)
    };
    let Ok(src) = fir::images::Image::from_vec_u8(w, h, rgb.into_raw(), fir::PixelType::U8x3)
    else {
        return image::RgbImage::new(nw, nh);
    };
    let mut dst = fir::images::Image::new(nw, nh, fir::PixelType::U8x3);
    let opts = fir::ResizeOptions::new()
        .resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Bilinear));
    RESIZER.with(|resizer| {
        let _ = resizer.borrow_mut().resize(&src, &mut dst, &opts);
    });
    image::RgbImage::from_raw(nw, nh, dst.into_vec())
        .unwrap_or_else(|| image::RgbImage::new(nw, nh))
}

#[derive(Debug, Error)]
pub enum ThumbnailError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Image(#[from] image::ImageError),
    #[error("FFmpeg is required for video thumbnails but was not found on PATH")]
    FfmpegUnavailable,
    #[error("FFmpeg could not decode video: {0}")]
    FfmpegFailed(String),
    #[error("Thumbnail request cancelled (obsolete generation)")]
    Cancelled,
    #[error("Thumbnail decode skipped during fast scroll")]
    SkippedFastScroll,
    #[error("Thumbnail decode already in flight")]
    Deduplicated,
}

pub struct Thumbnail {
    pub cache_key: String,
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub source_width: Option<u32>,
    pub source_height: Option<u32>,
    pub perceptual_hash: Option<u64>,
}

fn compute_dhash_rgb(rgb: &image::RgbImage) -> u64 {
    let small = image::imageops::resize(rgb, 9, 8, image::imageops::FilterType::Triangle);
    let luma = |x: u32, y: u32| -> u32 {
        let p = small.get_pixel(x, y).0;
        (77 * u32::from(p[0]) + 150 * u32::from(p[1]) + 29 * u32::from(p[2])) >> 8
    };
    let mut hash = 0u64;
    let mut bit = 0u32;
    for y in 0..8 {
        for x in 0..8 {
            if luma(x, y) > luma(x + 1, y) {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    hash
}

static FFMPEG_AVAILABLE: OnceLock<bool> = OnceLock::new();

pub fn is_ffmpeg_available() -> bool {
    *FFMPEG_AVAILABLE.get_or_init(|| {
        let mut cmd = Command::new("ffmpeg");
        cmd.arg("-version");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd.output()
            .map(|out| out.status.success())
            .unwrap_or(false)
    })
}

pub fn cache_key(file_id: &str, modified: i64) -> String {
    let mut h = Sha256::new();
    h.update(file_id.as_bytes());
    h.update(modified.to_le_bytes());
    format!("{:x}", h.finalize())
}

pub fn versioned_cache_key(file_id: &str, modified: i64, render_version: u32) -> String {
    let mut h = Sha256::new();
    h.update(file_id.as_bytes());
    h.update(modified.to_le_bytes());
    h.update(render_version.to_le_bytes());
    format!("{:x}", h.finalize())
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ThumbnailMetrics {
    pub l1_hits: u64,
    pub l2_hits: u64,
    pub l3_decodes: u64,
    pub dedup_skips: u64,
    pub cancelled_requests: u64,
    pub fast_scroll_skips: u64,
    pub l1_bytes: usize,
    pub l1_entries: usize,
    pub avg_decode_us: u64,
    pub hit_rate: f64,
}

#[derive(Default)]
struct L1Inner {
    entries: HashMap<String, Vec<u8>>,
    lru: VecDeque<String>,
    total_bytes: usize,
}

/// Bounded L1 in-memory thumbnail cache with request deduplication, generation-based
/// cancellation, fast-scroll skipping, and live hit/latency metrics.
pub struct ThumbnailCacheL1 {
    max_bytes: usize,
    inner: Mutex<L1Inner>,
    in_flight: Mutex<HashSet<String>>,
    generation: AtomicU64,
    fast_scroll: AtomicBool,
    l1_hits: AtomicU64,
    l2_hits: AtomicU64,
    l3_decodes: AtomicU64,
    dedup_skips: AtomicU64,
    cancelled_requests: AtomicU64,
    fast_scroll_skips: AtomicU64,
    decode_us_total: AtomicU64,
}

impl ThumbnailCacheL1 {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(1024),
            inner: Mutex::new(L1Inner::default()),
            in_flight: Mutex::new(HashSet::new()),
            generation: AtomicU64::new(0),
            fast_scroll: AtomicBool::new(false),
            l1_hits: AtomicU64::new(0),
            l2_hits: AtomicU64::new(0),
            l3_decodes: AtomicU64::new(0),
            dedup_skips: AtomicU64::new(0),
            cancelled_requests: AtomicU64::new(0),
            fast_scroll_skips: AtomicU64::new(0),
            decode_us_total: AtomicU64::new(0),
        }
    }

    pub fn advance_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn set_fast_scroll(&self, active: bool) {
        self.fast_scroll.store(active, Ordering::Release);
    }

    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let mut g = self.inner.lock().ok()?;
        let data = g.entries.get(key)?.clone();
        if let Some(pos) = g.lru.iter().position(|k| k == key) {
            g.lru.remove(pos);
        }
        g.lru.push_back(key.to_owned());
        self.l1_hits.fetch_add(1, Ordering::Relaxed);
        Some(data)
    }

    pub fn insert(&self, key: String, bytes: Vec<u8>) {
        let len = bytes.len();
        if len > self.max_bytes {
            return;
        }
        let Ok(mut g) = self.inner.lock() else { return };
        if let Some(old) = g.entries.remove(&key) {
            g.total_bytes = g.total_bytes.saturating_sub(old.len());
            if let Some(pos) = g.lru.iter().position(|k| k == &key) {
                g.lru.remove(pos);
            }
        }
        while g.total_bytes + len > self.max_bytes {
            let Some(evict_key) = g.lru.pop_front() else {
                break;
            };
            if let Some(removed) = g.entries.remove(&evict_key) {
                g.total_bytes = g.total_bytes.saturating_sub(removed.len());
            }
        }
        g.total_bytes += len;
        g.lru.push_back(key.clone());
        g.entries.insert(key, bytes);
    }

    pub fn metrics(&self) -> ThumbnailMetrics {
        let l1_hits = self.l1_hits.load(Ordering::Relaxed);
        let l2_hits = self.l2_hits.load(Ordering::Relaxed);
        let l3_decodes = self.l3_decodes.load(Ordering::Relaxed);
        let total = l1_hits + l2_hits + l3_decodes;
        let hit_rate = if total > 0 {
            (l1_hits + l2_hits) as f64 / total as f64
        } else {
            0.0
        };
        let avg_decode_us = if l3_decodes > 0 {
            self.decode_us_total.load(Ordering::Relaxed) / l3_decodes
        } else {
            0
        };
        let (l1_bytes, l1_entries) = self
            .inner
            .lock()
            .map(|g| (g.total_bytes, g.entries.len()))
            .unwrap_or((0, 0));
        ThumbnailMetrics {
            l1_hits,
            l2_hits,
            l3_decodes,
            dedup_skips: self.dedup_skips.load(Ordering::Relaxed),
            cancelled_requests: self.cancelled_requests.load(Ordering::Relaxed),
            fast_scroll_skips: self.fast_scroll_skips.load(Ordering::Relaxed),
            l1_bytes,
            l1_entries,
            avg_decode_us,
            hit_rate,
        }
    }

    /// Three-tier thumbnail lookup: L1 memory -> L2 disk -> L3 decode, with generation
    /// cancellation, fast-scroll skipping, and in-flight request deduplication.
    pub fn get_or_load(
        &self,
        src: &Path,
        cache_dir: &Path,
        file_id: &str,
        modified: i64,
        render_version: u32,
        req_generation: u64,
    ) -> Result<Vec<u8>, ThumbnailError> {
        if req_generation < self.generation.load(Ordering::Acquire) {
            self.cancelled_requests.fetch_add(1, Ordering::Relaxed);
            return Err(ThumbnailError::Cancelled);
        }
        let key = versioned_cache_key(file_id, modified, render_version);
        if let Some(bytes) = self.get(&key) {
            return Ok(bytes);
        }
        let disk_path = cache_path(cache_dir, &key);
        if disk_path.exists() {
            if let Ok(bytes) = fs::read(&disk_path) {
                self.l2_hits.fetch_add(1, Ordering::Relaxed);
                self.insert(key, bytes.clone());
                return Ok(bytes);
            }
        }
        if self.fast_scroll.load(Ordering::Acquire) {
            self.fast_scroll_skips.fetch_add(1, Ordering::Relaxed);
            return Err(ThumbnailError::SkippedFastScroll);
        }
        {
            let mut inf = self.in_flight.lock().unwrap();
            if !inf.insert(key.clone()) {
                self.dedup_skips.fetch_add(1, Ordering::Relaxed);
                return Err(ThumbnailError::Deduplicated);
            }
        }
        struct InFlightGuard<'a>(&'a Mutex<HashSet<String>>, String);
        impl Drop for InFlightGuard<'_> {
            fn drop(&mut self) {
                if let Ok(mut inf) = self.0.lock() {
                    inf.remove(&self.1);
                }
            }
        }
        let _guard = InFlightGuard(&self.in_flight, key.clone());

        let t0 = Instant::now();
        let raw = fs::read(src)?;
        let is_jpeg = src
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg"))
            .unwrap_or(false);
        let thumb = generate_from_bytes_with_key(&raw, is_jpeg, cache_dir, &key)?;
        let elapsed_us = t0.elapsed().as_micros() as u64;
        self.l3_decodes.fetch_add(1, Ordering::Relaxed);
        self.decode_us_total
            .fetch_add(elapsed_us, Ordering::Relaxed);
        let bytes = fs::read(&thumb.path)?;
        self.insert(key, bytes.clone());
        Ok(bytes)
    }
}

/// Returns the 2-level sharded cache path (`<cache>/<xx>/<yy>/<key>.jpg`),
/// preserving compatibility with legacy flat `<cache>/<key>.jpg` files if present.
pub fn cache_path(cache: &Path, key: &str) -> PathBuf {
    let flat = cache.join(format!("{key}.jpg"));
    if flat.exists() || key.len() < 4 {
        return flat;
    }
    cache
        .join(&key[0..2])
        .join(&key[2..4])
        .join(format!("{key}.jpg"))
}

fn apply_exif_orientation(rgb: image::RgbImage, bytes: &[u8]) -> image::RgbImage {
    let mut cur = Cursor::new(bytes);
    let Ok(exif_data) = exif::Reader::new().read_from_container(&mut cur) else {
        return rgb;
    };
    let Some(orient) = exif_data
        .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
    else {
        return rgb;
    };
    match orient {
        2 => image::imageops::flip_horizontal(&rgb),
        3 => image::imageops::rotate180(&rgb),
        4 => image::imageops::flip_vertical(&rgb),
        5 => image::imageops::flip_horizontal(&image::imageops::rotate90(&rgb)),
        6 => image::imageops::rotate90(&rgb),
        7 => image::imageops::flip_horizontal(&image::imageops::rotate270(&rgb)),
        8 => image::imageops::rotate270(&rgb),
        _ => rgb,
    }
}

fn try_decode_zune_jpeg(bytes: &[u8]) -> Option<(u32, u32, image::RgbImage)> {
    let mut dec = zune_jpeg::JpegDecoder::new(bytes);
    dec.decode_headers().ok()?;
    let px = dec.decode().ok()?;
    let (w, h) = dec.dimensions()?;
    let rgb = image::RgbImage::from_raw(w as u32, h as u32, px)?;
    Some((
        w as u32,
        h as u32,
        simd_resize_rgb8(image::DynamicImage::ImageRgb8(rgb), THUMB_MAX_DIM),
    ))
}

fn try_extract_exif_jpeg_thumb(bytes: &[u8]) -> Option<image::DynamicImage> {
    if bytes.len() < 12 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let scan_end = bytes.len().min(65_536);
    let mut i = 2usize;
    while i + 4 <= scan_end {
        if bytes[i] != 0xFF {
            break;
        }
        let marker = bytes[i + 1];
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        if seg_len < 2 || i + 2 + seg_len > scan_end {
            break;
        }
        if marker == 0xE1 {
            let segment = &bytes[i + 4..i + 2 + seg_len];
            if segment.starts_with(b"Exif\0\0") {
                if let Some(soi_rel) = segment.windows(2).position(|w| w == [0xFF, 0xD8]) {
                    let after_soi = &segment[soi_rel..];
                    if let Some(eoi_rel) = after_soi.windows(2).rposition(|w| w == [0xFF, 0xD9]) {
                        let thumb_bytes = &after_soi[..eoi_rel + 2];
                        if let Ok(img) = image::load_from_memory_with_format(
                            thumb_bytes,
                            image::ImageFormat::Jpeg,
                        ) {
                            let (w, h) = img.dimensions();
                            if w.max(h) >= 160 {
                                return Some(img);
                            }
                        }
                    }
                }
            }
        }
        i += 2 + seg_len;
    }
    None
}

#[cfg(windows)]
fn try_decode_wic(bytes: &[u8], max_dim: u32) -> Option<(u32, u32, image::RgbImage)> {
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat24bppRGB, IWICImagingFactory,
        WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
        WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };

    thread_local! {
        static COM_INIT: () = {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
        };
    }
    COM_INIT.with(|_| {});

    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut orig_w, mut orig_h) = (0u32, 0u32);
        frame.GetSize(&mut orig_w, &mut orig_h).ok()?;
        if orig_w == 0 || orig_h == 0 {
            return None;
        }
        let (nw, nh) = if orig_w <= max_dim && orig_h <= max_dim {
            (orig_w, orig_h)
        } else if orig_w >= orig_h {
            let nh = ((u64::from(orig_h) * u64::from(max_dim)) / u64::from(orig_w)).max(1) as u32;
            (max_dim, nh)
        } else {
            let nw = ((u64::from(orig_w) * u64::from(max_dim)) / u64::from(orig_h)).max(1) as u32;
            (nw, max_dim)
        };
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(&frame, nw, nh, WICBitmapInterpolationModeFant)
            .ok()?;
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &scaler,
                &GUID_WICPixelFormat24bppRGB,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let stride = nw.checked_mul(3)?;
        let len = (stride as usize).checked_mul(nh as usize)?;
        let mut pixels = vec![0u8; len];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut pixels)
            .ok()?;
        image::RgbImage::from_raw(nw, nh, pixels).map(|img| (orig_w, orig_h, img))
    }
}

#[cfg(not(windows))]
fn try_decode_wic(_bytes: &[u8], _max_dim: u32) -> Option<(u32, u32, image::RgbImage)> {
    None
}

pub fn generate_from_bytes(
    bytes: &[u8],
    is_jpeg: bool,
    cache: &Path,
    file_id: &str,
    modified: i64,
) -> Result<Thumbnail, ThumbnailError> {
    let key = cache_key(file_id, modified);
    generate_from_bytes_with_key(bytes, is_jpeg, cache, &key)
}

pub fn generate_from_bytes_with_key(
    bytes: &[u8],
    is_jpeg: bool,
    cache: &Path,
    key: &str,
) -> Result<Thumbnail, ThumbnailError> {
    let key = key.to_owned();
    let dest = cache_path(cache, &key);
    if dest.exists() {
        let (width, height) = image::image_dimensions(&dest)?;
        return Ok(Thumbnail {
            cache_key: key,
            path: dest,
            width,
            height,
            source_width: None,
            source_height: None,
            perceptual_hash: None,
        });
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let (src_w, src_h, raw_thumb) = if is_jpeg {
        if let Some(exif_thumb) = try_extract_exif_jpeg_thumb(bytes) {
            (None, None, simd_resize_rgb8(exif_thumb, THUMB_MAX_DIM))
        } else if let Some((ow, oh, wic_img)) = try_decode_wic(bytes, THUMB_MAX_DIM) {
            (Some(ow), Some(oh), wic_img)
        } else if let Some((ow, oh, zune_img)) = try_decode_zune_jpeg(bytes) {
            (Some(ow), Some(oh), zune_img)
        } else {
            let image = ImageReader::new(Cursor::new(bytes))
                .with_guessed_format()?
                .decode()?;
            let (sw, sh) = image.dimensions();
            (Some(sw), Some(sh), simd_resize_rgb8(image, THUMB_MAX_DIM))
        }
    } else if let Some((ow, oh, wic_img)) = try_decode_wic(bytes, THUMB_MAX_DIM) {
        (Some(ow), Some(oh), wic_img)
    } else {
        let image = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()?
            .decode()?;
        let (sw, sh) = image.dimensions();
        (Some(sw), Some(sh), simd_resize_rgb8(image, THUMB_MAX_DIM))
    };
    let thumb = if is_jpeg {
        apply_exif_orientation(raw_thumb, bytes)
    } else {
        raw_thumb
    };
    let (width, height) = thumb.dimensions();
    let phash = compute_dhash_rgb(&thumb);
    let tmp = dest.with_extension("jpg.part");
    {
        let writer = BufWriter::new(File::create(&tmp)?);
        let mut encoder = JpegEncoder::new_with_quality(writer, 82);
        encoder.encode(
            thumb.as_raw(),
            width,
            height,
            image::ExtendedColorType::Rgb8,
        )?;
    }
    fs::rename(&tmp, &dest)?;
    Ok(Thumbnail {
        cache_key: key,
        path: dest,
        width,
        height,
        source_width: src_w,
        source_height: src_h,
        perceptual_hash: Some(phash),
    })
}

pub fn generate(
    source: &Path,
    cache: &Path,
    file_id: &str,
    modified: i64,
) -> Result<Thumbnail, ThumbnailError> {
    let key = cache_key(file_id, modified);
    let dest = cache_path(cache, &key);
    if dest.exists() {
        let (width, height) = image::image_dimensions(&dest)?;
        return Ok(Thumbnail {
            cache_key: key,
            path: dest,
            width,
            height,
            source_width: None,
            source_height: None,
            perceptual_hash: None,
        });
    }
    let is_jpeg = source
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let lower = e.to_ascii_lowercase();
            lower == "jpg" || lower == "jpeg"
        })
        .unwrap_or(false);
    let bytes = fs::read(source)?;
    generate_from_bytes(&bytes, is_jpeg, cache, file_id, modified)
}

pub fn is_video_thumbnailer_available() -> bool {
    cfg!(windows) || is_ffmpeg_available()
}

pub fn generate_video(
    source: &Path,
    cache: &Path,
    file_id: &str,
    modified: i64,
) -> Result<Thumbnail, ThumbnailError> {
    let key = cache_key(file_id, modified);
    let dest = cache_path(cache, &key);
    if dest.exists() {
        let (width, height) = image::image_dimensions(&dest)?;
        return Ok(Thumbnail {
            cache_key: key,
            path: dest,
            width,
            height,
            source_width: None,
            source_height: None,
            perceptual_hash: None,
        });
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = dest.with_extension("tmp.jpg");

    if let Some((rgb, src_w, src_h)) = video_mf::extract_video_frame_mf(source) {
        let resized = simd_resize_rgb8(image::DynamicImage::ImageRgb8(rgb), THUMB_MAX_DIM);
        let (width, height) = resized.dimensions();
        let phash = compute_dhash_rgb(&resized);
        {
            let file = File::create(&tmp)?;
            let mut writer = BufWriter::new(file);
            let mut encoder = JpegEncoder::new_with_quality(&mut writer, 82);
            encoder.encode_image(&resized)?;
        }
        fs::rename(&tmp, &dest)?;
        return Ok(Thumbnail {
            cache_key: key,
            path: dest,
            width,
            height,
            source_width: Some(src_w),
            source_height: Some(src_h),
            perceptual_hash: Some(phash),
        });
    }

    if !is_ffmpeg_available() {
        return Err(ThumbnailError::FfmpegUnavailable);
    }
    let run_ffmpeg = |hwaccel: bool| -> Result<std::process::Output, ThumbnailError> {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
        if hwaccel {
            cmd.args(["-hwaccel", "d3d11va"]);
        }
        cmd.args(["-ss", "00:00:01", "-i"])
            .arg(source)
            .args([
                "-frames:v",
                "1",
                "-vf",
                "scale=512:512:force_original_aspect_ratio=decrease",
            ])
            .arg(&tmp);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd.output().map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                ThumbnailError::FfmpegUnavailable
            } else {
                ThumbnailError::Io(error)
            }
        })
    };
    let output = if cfg!(windows) {
        let hw = run_ffmpeg(true)?;
        if hw.status.success() {
            hw
        } else {
            run_ffmpeg(false)?
        }
    } else {
        run_ffmpeg(false)?
    };
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(ThumbnailError::FfmpegFailed(message));
    }
    fs::rename(&tmp, &dest)?;
    let (width, height) = image::image_dimensions(&dest)?;
    Ok(Thumbnail {
        cache_key: key,
        path: dest,
        width,
        height,
        source_width: None,
        source_height: None,
        perceptual_hash: None,
    })
}

pub fn enforce_cache_limit(
    cache: &Path,
    max_bytes: u64,
) -> Result<(usize, u64, Vec<PathBuf>), ThumbnailError> {
    if !cache.exists() {
        return Ok((0, 0, Vec::new()));
    }
    let mut entries = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut dirs = vec![cache.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd {
            let Ok(entry) = entry else { continue };
            let path = entry.path();
            if let Ok(meta) = entry.metadata() {
                if meta.is_dir() {
                    dirs.push(path);
                } else if meta.is_file() && path.extension().and_then(|e| e.to_str()) == Some("jpg")
                {
                    let len = meta.len();
                    let mtime = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    total_bytes = total_bytes.saturating_add(len);
                    entries.push((path, len, mtime));
                }
            }
        }
    }
    if total_bytes <= max_bytes {
        return Ok((0, 0, Vec::new()));
    }
    entries.sort_by_key(|(_, _, mtime)| *mtime);
    let target = (max_bytes * 90) / 100;
    let mut deleted = Vec::new();
    let mut freed = 0u64;
    for (path, len, _) in entries {
        if total_bytes <= target {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total_bytes = total_bytes.saturating_sub(len);
            freed = freed.saturating_add(len);
            deleted.push(path);
        }
    }
    Ok((deleted.len(), freed, deleted))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_key_changes_with_modification() {
        assert_ne!(cache_key("a", 1), cache_key("a", 2));
    }

    #[test]
    fn dct_scales_large_jpeg_and_preserves_source_dimensions() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("big.jpg");
        let cache = dir.path().join("cache");
        image::RgbImage::new(1600, 1200).save(&src).unwrap();
        let thumb = generate(&src, &cache, "big-id", 1).unwrap();
        assert_eq!(thumb.source_width, Some(1600));
        assert_eq!(thumb.source_height, Some(1200));
        assert!(thumb.width <= THUMB_MAX_DIM && thumb.height <= THUMB_MAX_DIM);
    }

    #[test]
    fn enforces_lru_cache_limit() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.jpg");
        let b = dir.path().join("b.jpg");
        fs::write(&a, vec![1u8; 600]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&b, vec![2u8; 600]).unwrap();
        let (count, freed, deleted) = enforce_cache_limit(dir.path(), 700).unwrap();
        assert_eq!(count, 1);
        assert_eq!(freed, 600);
        assert_eq!(deleted, vec![a]);
        assert!(b.exists());
    }

    #[test]
    fn l1_cache_enforces_quota_cancellation_fast_scroll_and_render_version() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("pic.jpg");
        let cache = dir.path().join("cache");
        image::RgbImage::new(640, 480).save(&src).unwrap();

        let l1 = ThumbnailCacheL1::new(40_000);
        let gen1 = l1.advance_generation();

        // Fast-scroll skips L3 decode
        l1.set_fast_scroll(true);
        assert!(matches!(
            l1.get_or_load(&src, &cache, "m1", 10, RENDER_VERSION, gen1),
            Err(ThumbnailError::SkippedFastScroll)
        ));
        l1.set_fast_scroll(false);

        // L3 decode -> populates L2 & L1
        let bytes = l1
            .get_or_load(&src, &cache, "m1", 10, RENDER_VERSION, gen1)
            .unwrap();
        assert!(!bytes.is_empty());
        // L1 hit
        let _ = l1
            .get_or_load(&src, &cache, "m1", 10, RENDER_VERSION, gen1)
            .unwrap();

        // Render-version invalidation triggers L3 decode for new version
        assert_ne!(
            versioned_cache_key("m1", 10, RENDER_VERSION),
            versioned_cache_key("m1", 10, RENDER_VERSION + 1)
        );

        // Stale generation is cancelled
        let gen2 = l1.advance_generation();
        assert!(gen2 > gen1);
        assert!(matches!(
            l1.get_or_load(&src, &cache, "m1", 10, RENDER_VERSION, gen1),
            Err(ThumbnailError::Cancelled)
        ));

        // L1 LRU byte quota eviction
        l1.insert("k1".into(), vec![1u8; 25_000]);
        l1.insert("k2".into(), vec![2u8; 25_000]);
        let m = l1.metrics();
        assert!(m.l1_bytes <= 40_000);
        assert!(m.l1_hits >= 1);
        assert!(m.l3_decodes >= 1);
        assert!(m.cancelled_requests >= 1);
        assert!(m.fast_scroll_skips >= 1);
    }
}
