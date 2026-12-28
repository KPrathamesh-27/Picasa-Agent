pub mod clip_tagger;
pub mod gpu_pipeline;
pub mod onnx_faces;
pub mod stage0_liveness;

pub use image::RgbImage;

use serde::Serialize;
use std::path::Path;
use thiserror::Error;

static ORT_ENV: std::sync::OnceLock<Result<ort::environment::Environment, String>> =
    std::sync::OnceLock::new();

pub(crate) fn shared_ort_env() -> Result<&'static ort::environment::Environment, String> {
    ORT_ENV
        .get_or_init(|| {
            ort::init()
                .with_name("photoagent-ort")
                .build()
                .map_err(|e| format!("ORT environment init failed: {e}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

#[derive(Debug, Error)]
pub enum IntelligenceError {
    #[error("Face processing is disabled until explicitly enabled by the user")]
    FaceProcessingDisabled,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClassificationInput {
    pub media_id: String,
    pub path: String,
    pub filename: String,
    pub mime_type: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub camera_make: Option<String>,
    pub has_gps: bool,
    pub ocr_text: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClassificationResult {
    pub media_id: String,
    pub category: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FaceBox {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub const LOCAL_DESCRIPTOR_MODEL: &str = "pixel_luma8x8_v1";
pub const MIN_CORE_FACE_PX: u32 = 40;
pub const MIN_CORE_SHARPNESS: f32 = 0.15;

#[derive(Debug, Clone)]
pub struct FaceCrop {
    pub bounds: FaceBox,
    pub crop_path: std::path::PathBuf,
    pub descriptor: Vec<f32>,
    pub periocular_descriptor: Option<Vec<f32>>,
    pub quality_score: f32,
    pub is_core: bool,
    pub yaw_angle: Option<f32>,
    pub model_version: &'static str,
    pub entity_type: stage0_liveness::LivenessVerdict,
}

/// Computes the discrete Laplacian variance of a grayscale buffer as a blur metric.
/// Higher values indicate sharper edges; low values indicate motion/defocus blur.
pub fn laplacian_variance(luma: &[u8], w: usize, h: usize) -> f32 {
    if w < 3 || h < 3 || luma.len() < w * h {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    let mut sum_sq = 0.0_f64;
    let mut count = 0_u64;
    for y in 1..(h - 1) {
        for x in 1..(w - 1) {
            let c = f64::from(luma[y * w + x]);
            let lap = f64::from(luma[(y - 1) * w + x])
                + f64::from(luma[(y + 1) * w + x])
                + f64::from(luma[y * w + (x - 1)])
                + f64::from(luma[y * w + (x + 1)])
                - 4.0 * c;
            sum += lap;
            sum_sq += lap * lap;
            count += 1;
        }
    }
    if count == 0 {
        return 0.0;
    }
    let mean = sum / count as f64;
    ((sum_sq / count as f64) - mean * mean).max(0.0) as f32
}

/// Evaluates whether a detected face crop is high enough quality to seed a person cluster.
/// Returns `(quality_score, is_core)`.
pub fn compute_face_quality(
    width: u32,
    height: u32,
    lap_var: f32,
    yaw_angle: Option<f32>,
) -> (f32, bool) {
    let min_dim = width.min(height) as f32;
    let res_score = ((min_dim - 24.0) / 96.0).clamp(0.0, 1.0);
    let sharpness = (lap_var / 150.0).clamp(0.0, 1.0);
    let pose_score = yaw_angle
        .map(|yaw| (1.0 - (yaw.abs() / 60.0)).clamp(0.0, 1.0))
        .unwrap_or(0.85);
    let quality_score = (0.35 * res_score + 0.45 * sharpness + 0.20 * pose_score).clamp(0.0, 1.0);

    let size_ok = width >= MIN_CORE_FACE_PX && height >= MIN_CORE_FACE_PX;
    let sharp_ok = sharpness >= MIN_CORE_SHARPNESS;
    let yaw_ok = yaw_angle.map(|yaw| yaw.abs() <= 40.0).unwrap_or(true);
    let is_core = size_ok && sharp_ok && yaw_ok;
    (quality_score, is_core)
}

fn l2_normalize(v: Vec<f32>) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-12 {
        v.into_iter().map(|x| x / norm).collect()
    } else {
        v
    }
}

pub fn detect_faces_with_crops(
    enabled: bool,
    media_id: &str,
    path: &Path,
    face_cache_dir: &Path,
) -> Result<Vec<FaceCrop>, IntelligenceError> {
    let boxes = detect_faces_if_enabled(enabled, path)?;
    if boxes.is_empty() {
        return Ok(Vec::new());
    }
    let Ok(img) = image::open(path) else {
        return Ok(Vec::new());
    };
    let _ = std::fs::create_dir_all(face_cache_dir);
    let img_w = img.width();
    let img_h = img.height();
    let mut crops = Vec::with_capacity(boxes.len());

    for (idx, b) in boxes.into_iter().enumerate() {
        let pad_x = b.width / 5;
        let pad_y = b.height / 5;
        let x0 = b.x.saturating_sub(pad_x);
        let y0 = b.y.saturating_sub(pad_y);
        let x1 = (b.x + b.width + pad_x).min(img_w);
        let y1 = (b.y + b.height + pad_y).min(img_h);
        let cw = x1.saturating_sub(x0).max(1);
        let ch = y1.saturating_sub(y0).max(1);

        let cropped = img.crop_imm(x0, y0, cw, ch);
        let thumb = cropped.thumbnail(128, 128);
        let crop_path = face_cache_dir.join(format!("{media_id}_{idx}.jpg"));
        let _ = thumb.save_with_format(&crop_path, image::ImageFormat::Jpeg);

        // Use tight inner face box (without background padding) for quality gating and descriptor
        let inner = img.crop_imm(
            b.x.min(img_w.saturating_sub(1)),
            b.y.min(img_h.saturating_sub(1)),
            b.width.max(1).min(img_w),
            b.height.max(1).min(img_h),
        );
        let aligned_112 = inner
            .resize_exact(112, 112, image::imageops::FilterType::Triangle)
            .to_rgb8();
        let liveness = stage0_liveness::evaluate_liveness(&aligned_112, None, None);
        if liveness.verdict == stage0_liveness::LivenessVerdict::NonLiving {
            crops.push(FaceCrop {
                bounds: b,
                crop_path,
                descriptor: Vec::new(),
                periocular_descriptor: None,
                quality_score: 0.0,
                is_core: false,
                yaw_angle: None,
                model_version: LOCAL_DESCRIPTOR_MODEL,
                entity_type: liveness.verdict,
            });
            continue;
        }

        let sharp_gray = inner
            .resize_exact(64, 64, image::imageops::FilterType::Triangle)
            .into_luma8();
        let lap_var = laplacian_variance(sharp_gray.as_raw(), 64, 64);
        // Windows FaceDetector returns boxes without 5-point landmarks, so yaw is None until SCRFD/ONNX is wired.
        let yaw_angle = None;
        let (quality_score, raw_core) = compute_face_quality(b.width, b.height, lap_var, yaw_angle);
        let is_core = raw_core && liveness.verdict == stage0_liveness::LivenessVerdict::Living;

        let small = inner
            .resize_exact(8, 8, image::imageops::FilterType::Triangle)
            .into_luma8();
        let raw: Vec<f32> = small.as_raw().iter().map(|&p| f32::from(p)).collect();
        let mean = raw.iter().sum::<f32>() / raw.len() as f32;
        let descriptor = l2_normalize(raw.into_iter().map(|v| v - mean).collect());

        crops.push(FaceCrop {
            bounds: b,
            crop_path,
            descriptor,
            periocular_descriptor: None,
            quality_score,
            is_core,
            yaw_angle,
            model_version: LOCAL_DESCRIPTOR_MODEL,
            entity_type: liveness.verdict,
        });
    }
    Ok(crops)
}

pub fn classify_image(input: &ClassificationInput) -> ClassificationResult {
    let lower_name = input.filename.to_ascii_lowercase();
    let lower_path = input.path.to_ascii_lowercase();
    let lower_ocr = input.ocr_text.as_deref().unwrap_or("").to_ascii_lowercase();

    // 1. Receipts / Financial (OCR or filename keywords)
    if [
        "receipt",
        "invoice",
        "subtotal",
        "total due",
        "tax",
        "order #",
        "transaction",
        "paid",
    ]
    .iter()
    .any(|k| lower_ocr.contains(k) || lower_name.contains(k))
    {
        return ClassificationResult {
            media_id: input.media_id.clone(),
            category: "Receipts".to_owned(),
            confidence: 0.90,
        };
    }

    // 2. Screenshots (filename/path patterns or PNG without camera EXIF at screen-like resolution)
    let is_screen_res = matches!(
        (input.width, input.height),
        (Some(1920), Some(1080))
            | (Some(2560), Some(1440))
            | (Some(3840), Some(2160))
            | (Some(1280), Some(720))
            | (Some(1366), Some(768))
    );
    if lower_name.contains("screenshot")
        || lower_name.contains("screen_shot")
        || lower_name.contains("snip")
        || lower_path.contains("\\screenshots\\")
        || lower_path.contains("/screenshots/")
        || (input.mime_type == "image/png" && input.camera_make.is_none() && is_screen_res)
    {
        return ClassificationResult {
            media_id: input.media_id.clone(),
            category: "Screenshots".to_owned(),
            confidence: 0.92,
        };
    }

    // 3. Documents (substantive OCR text or document/scan keywords)
    if lower_ocr.len() >= 40
        || lower_name.contains("scan")
        || lower_name.contains("doc")
        || lower_path.contains("\\documents\\")
        || lower_path.contains("/documents/")
    {
        return ClassificationResult {
            media_id: input.media_id.clone(),
            category: "Documents".to_owned(),
            confidence: 0.85,
        };
    }

    // 4. Technology
    if [
        "code",
        "terminal",
        "github",
        "error",
        "stacktrace",
        "vscode",
    ]
    .iter()
    .any(|k| lower_ocr.contains(k) || lower_name.contains(k))
    {
        return ClassificationResult {
            media_id: input.media_id.clone(),
            category: "Technology".to_owned(),
            confidence: 0.80,
        };
    }

    // 5. Wallpapers
    if lower_name.contains("wallpaper") || lower_path.contains("wallpaper") {
        return ClassificationResult {
            media_id: input.media_id.clone(),
            category: "Wallpapers".to_owned(),
            confidence: 0.85,
        };
    }

    // 6. Family
    if ["family", "wedding", "birthday", "anniversary", "mom", "dad"]
        .iter()
        .any(|k| lower_path.contains(k))
    {
        return ClassificationResult {
            media_id: input.media_id.clone(),
            category: "Family".to_owned(),
            confidence: 0.80,
        };
    }

    // 7. Travel (GPS or travel folder keywords)
    if input.has_gps
        || [
            "trip", "travel", "vacation", "holiday", "beach", "mountain", "flight",
        ]
        .iter()
        .any(|k| lower_path.contains(k))
    {
        return ClassificationResult {
            media_id: input.media_id.clone(),
            category: "Travel".to_owned(),
            confidence: if input.has_gps { 0.78 } else { 0.82 },
        };
    }

    // 8. Personal (camera photo fallback)
    if input.camera_make.is_some() {
        return ClassificationResult {
            media_id: input.media_id.clone(),
            category: "Personal".to_owned(),
            confidence: 0.65,
        };
    }

    ClassificationResult {
        media_id: input.media_id.clone(),
        category: "Other".to_owned(),
        confidence: 0.50,
    }
}

#[cfg(windows)]
fn load_software_bitmap(path: &Path) -> Option<windows::Graphics::Imaging::SoftwareBitmap> {
    use windows::core::HSTRING;
    use windows::Graphics::Imaging::BitmapDecoder;
    use windows::Storage::{FileAccessMode, StorageFile};

    let clean = path.to_string_lossy();
    let clean = clean.strip_prefix(r"\\?\").unwrap_or(&clean);
    let hpath = HSTRING::from(clean);
    let file = StorageFile::GetFileFromPathAsync(&hpath)
        .ok()?
        .join()
        .ok()?;
    let stream = file.OpenAsync(FileAccessMode::Read).ok()?.join().ok()?;
    let decoder = BitmapDecoder::CreateAsync(&stream).ok()?.join().ok()?;
    decoder.GetSoftwareBitmapAsync().ok()?.join().ok()
}

/// Runs 100% local Windows OCR (Windows.Media.Ocr) without any external network calls.
#[cfg(windows)]
pub fn extract_ocr_text(path: &Path) -> Option<String> {
    use windows::Media::Ocr::OcrEngine;
    thread_local! {
        static OCR_ENGINE: Option<OcrEngine> = OcrEngine::TryCreateFromUserProfileLanguages().ok();
    }
    let bitmap = load_software_bitmap(path)?;
    let text = OCR_ENGINE.with(|eng| {
        let engine = eng.as_ref()?;
        let result = engine.RecognizeAsync(&bitmap).ok()?.join().ok()?;
        result.Text().ok().map(|s| s.to_string())
    })?;
    let trimmed = text.trim().to_owned();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

#[cfg(not(windows))]
pub fn extract_ocr_text(_path: &Path) -> Option<String> {
    None
}

/// Detects face bounding boxes locally ONLY when explicitly enabled by the user.
pub fn detect_faces_if_enabled(
    enabled: bool,
    path: &Path,
) -> Result<Vec<FaceBox>, IntelligenceError> {
    if !enabled {
        return Err(IntelligenceError::FaceProcessingDisabled);
    }
    #[cfg(windows)]
    {
        use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
        use windows::Media::FaceAnalysis::FaceDetector;

        let Some(bitmap) = load_software_bitmap(path) else {
            return Ok(Vec::new());
        };
        let Ok(gray) = SoftwareBitmap::Convert(&bitmap, BitmapPixelFormat::Gray8) else {
            return Ok(Vec::new());
        };
        let Ok(detector) = FaceDetector::CreateAsync().and_then(|op| op.join()) else {
            return Ok(Vec::new());
        };
        let Ok(faces) = detector.DetectFacesAsync(&gray).and_then(|op| op.join()) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for f in faces {
            if let Ok(b) = f.FaceBox() {
                out.push(FaceBox {
                    x: b.X,
                    y: b.Y,
                    width: b.Width,
                    height: b.Height,
                });
            }
        }
        Ok(out)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_screenshots_receipts_and_travel() {
        let s = classify_image(&ClassificationInput {
            media_id: "1".into(),
            path: "D:/Pictures/Screenshots/Screenshot_2025.png".into(),
            filename: "Screenshot_2025.png".into(),
            mime_type: "image/png".into(),
            width: Some(1920),
            height: Some(1080),
            camera_make: None,
            has_gps: false,
            ocr_text: None,
        });
        assert_eq!(s.category, "Screenshots");

        let r = classify_image(&ClassificationInput {
            media_id: "2".into(),
            path: "D:/Downloads/scan.jpg".into(),
            filename: "scan.jpg".into(),
            mime_type: "image/jpeg".into(),
            width: Some(800),
            height: Some(1200),
            camera_make: None,
            has_gps: false,
            ocr_text: Some("Subtotal $12.00 Tax $1.20 Total Due $13.20".into()),
        });
        assert_eq!(r.category, "Receipts");
    }

    #[test]
    fn face_detection_is_blocked_until_opted_in() {
        let err = detect_faces_if_enabled(false, Path::new("sample.jpg")).unwrap_err();
        assert!(matches!(err, IntelligenceError::FaceProcessingDisabled));
    }

    #[test]
    fn face_quality_gate_filters_tiny_and_blurry_crops() {
        let flat = vec![128_u8; 64 * 64];
        let blur_var = laplacian_variance(&flat, 64, 64);
        assert_eq!(blur_var, 0.0);
        let (_, is_core_blur) = compute_face_quality(120, 120, blur_var, None);
        assert!(!is_core_blur, "Blurry face must not be core");

        let (_, is_core_tiny) = compute_face_quality(32, 32, 300.0, None);
        assert!(!is_core_tiny, "Tiny <40px face must not be core");

        let (_, is_core_profile) = compute_face_quality(120, 120, 300.0, Some(52.0));
        assert!(
            !is_core_profile,
            "Extreme profile yaw >40° must not be core"
        );

        let (q_good, is_core_good) = compute_face_quality(120, 120, 220.0, Some(5.0));
        assert!(is_core_good);
        assert!(q_good > 0.7);
    }
}
