use crate::{
    compute_face_quality, l2_normalize, laplacian_variance,
    stage0_liveness::{evaluate_liveness, LivenessVerdict},
    FaceBox, FaceCrop,
};
use image::{imageops::FilterType, RgbImage};
use ort::{environment::Environment, session::Session, value::Tensor};
use std::path::{Path, PathBuf};

/// Decodes an image file to an `RgbImage` bounded to `max_dim` on the longest edge using
/// hardware-accelerated WIC scaling on Windows (with `image::open` fallback).
pub fn decode_rgb_max_dim(path: &Path, max_dim: u32) -> Option<RgbImage> {
    if let Ok(bytes) = std::fs::read(path) {
        if let Some(rgb) = photoagent_metadata::try_decode_wic_small(&bytes, max_dim) {
            return Some(rgb);
        }
        if let Ok(img) = image::load_from_memory(&bytes) {
            let rgb = img.to_rgb8();
            let (w, h) = (rgb.width(), rgb.height());
            if w <= max_dim && h <= max_dim {
                return Some(rgb);
            }
            let (nw, nh) = if w >= h {
                (
                    max_dim,
                    ((u64::from(h) * u64::from(max_dim)) / u64::from(w)).max(1) as u32,
                )
            } else {
                (
                    ((u64::from(w) * u64::from(max_dim)) / u64::from(h)).max(1) as u32,
                    max_dim,
                )
            };
            return Some(image::imageops::resize(&rgb, nw, nh, FilterType::Triangle));
        }
    }
    None
}

pub const ARCFACE_MODEL_VERSION: &str = "arcface_w600k_r50_v1";
pub const ULTRA_LIGHT_ARCFACE_MODEL_VERSION: &str = "ultralight_rfb320+arcface_v1";
pub const ULTRA_LIGHT_LOCAL_MODEL_VERSION: &str = "ultralight_rfb320+luma8x8_v1";
pub const PYRAMIDBOX_ARCFACE_MODEL_VERSION: &str = "pyramidbox+arcface_v1";
pub const PYRAMIDBOX_LOCAL_MODEL_VERSION: &str = "pyramidbox+luma8x8_v1";

const DET_INPUT_SIZE: u32 = 640;
const ULTRA_LIGHT_W: u32 = 320;
const ULTRA_LIGHT_H: u32 = 240;
const PYRAMIDBOX_INPUT_SIZE: u32 = 640;
const REC_INPUT_SIZE: u32 = 112;
/// Higher detection threshold filters out dolls, illustrations, and pareidolia false positives.
pub const DEFAULT_SCRFD_SCORE_THRESH: f32 = 0.65;
pub const DEFAULT_ULTRA_LIGHT_SCORE_THRESH: f32 = 0.70;
pub const DEFAULT_PYRAMIDBOX_SCORE_THRESH: f32 = 0.60;
const DEFAULT_NMS_IOU_THRESH: f32 = 0.40;
const MAX_ALIGNED_FACE_DIM: u32 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceDetectorModel {
    ScrfdBuffaloL,
    UltraLightRfb320,
    PyramidBoxOnnx,
    WindowsNative,
}

impl FaceDetectorModel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ScrfdBuffaloL => "scrfd_buffalo_l",
            Self::UltraLightRfb320 => "ultra_light_rfb_320",
            Self::PyramidBoxOnnx => "pyramidbox_onnx",
            Self::WindowsNative => "windows_native",
        }
    }

    pub fn from_setting(s: Option<&str>) -> Self {
        match s {
            Some("ultra_light_rfb_320") => Self::UltraLightRfb320,
            Some("pyramidbox_onnx") => Self::PyramidBoxOnnx,
            Some("windows_native") => Self::WindowsNative,
            _ => Self::ScrfdBuffaloL,
        }
    }
}

/// Standard InsightFace ArcFace 112×112 reference 5-point landmarks
/// (left eye, right eye, nose tip, left mouth corner, right mouth corner).
const ARCFACE_DST_LANDMARKS: [(f32, f32); 5] = [
    (38.2946, 51.6963),
    (73.5318, 51.5014),
    (56.0252, 71.7366),
    (41.5493, 92.3655),
    (70.7299, 92.2041),
];

#[derive(Debug, Clone, Copy)]
pub struct Point2D {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone)]
pub struct ScrfdDetection {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub score: f32,
    pub landmarks: [Point2D; 5],
}

/// 2D similarity transform `dst = [a, -b; b, a] * src + [tx, ty]`.
#[derive(Debug, Clone, Copy)]
pub struct SimilarityTransform {
    pub a: f32,
    pub b: f32,
    pub tx: f32,
    pub ty: f32,
}

impl SimilarityTransform {
    /// Closed-form least-squares 2D similarity fit mapping 5 source landmarks to ArcFace 112×112.
    pub fn fit(src: &[Point2D; 5], dst: &[(f32, f32); 5]) -> Option<Self> {
        let n = 5.0_f32;
        let (mut sx, mut sy, mut dx, mut dy) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
        for i in 0..5 {
            sx += src[i].x;
            sy += src[i].y;
            dx += dst[i].0;
            dy += dst[i].1;
        }
        let (msx, msy) = (sx / n, sy / n);
        let (mdx, mdy) = (dx / n, dy / n);

        let (mut denom, mut num_a, mut num_b) = (0.0_f32, 0.0_f32, 0.0_f32);
        for i in 0..5 {
            let px = src[i].x - msx;
            let py = src[i].y - msy;
            let qx = dst[i].0 - mdx;
            let qy = dst[i].1 - mdy;
            denom += px * px + py * py;
            num_a += px * qx + py * qy;
            num_b += px * qy - py * qx;
        }
        if denom < 1e-6 {
            return None;
        }
        let a = num_a / denom;
        let b = num_b / denom;
        let tx = mdx - (a * msx - b * msy);
        let ty = mdy - (b * msx + a * msy);
        Some(Self { a, b, tx, ty })
    }

    #[inline]
    pub fn apply(&self, p: Point2D) -> (f32, f32) {
        (
            self.a * p.x - self.b * p.y + self.tx,
            self.b * p.x + self.a * p.y + self.ty,
        )
    }

    #[inline]
    pub fn inverse(&self, u: f32, v: f32) -> Option<(f32, f32)> {
        let det = self.a * self.a + self.b * self.b;
        if det < 1e-12 {
            return None;
        }
        let up = u - self.tx;
        let vp = v - self.ty;
        Some((
            (self.a * up + self.b * vp) / det,
            (-self.b * up + self.a * vp) / det,
        ))
    }
}

/// Estimates head yaw (degrees) from 5 facial landmarks.
/// Negative = looking toward image left, positive = image right.
pub fn estimate_yaw_degrees(landmarks: &[Point2D; 5]) -> f32 {
    let left_eye = landmarks[0];
    let right_eye = landmarks[1];
    let nose = landmarks[2];
    let eye_mid_x = 0.5 * (left_eye.x + right_eye.x);
    let dx = right_eye.x - left_eye.x;
    let dy = right_eye.y - left_eye.y;
    let inter_ocular = (dx * dx + dy * dy).sqrt().max(1e-3);
    let ratio = ((nose.x - eye_mid_x) / (0.5 * inter_ocular)).clamp(-2.0, 2.0);
    (ratio * 45.0).clamp(-90.0, 90.0)
}

/// Bilinear affine warp of a source RGB image into an aligned `out_size × out_size` face crop.
pub fn warp_face_rgb(img: &RgbImage, tfm: &SimilarityTransform, out_size: u32) -> RgbImage {
    let (sw, sh) = (img.width() as i32, img.height() as i32);
    let mut out = RgbImage::new(out_size, out_size);
    for v in 0..out_size {
        for u in 0..out_size {
            let Some((sx, sy)) = tfm.inverse(u as f32, v as f32) else {
                continue;
            };
            if sx < 0.0 || sy < 0.0 || sx > (sw - 1) as f32 || sy > (sh - 1) as f32 {
                continue;
            }
            let x0 = sx.floor() as i32;
            let y0 = sy.floor() as i32;
            let x1 = (x0 + 1).min(sw - 1);
            let y1 = (y0 + 1).min(sh - 1);
            let fx = sx - x0 as f32;
            let fy = sy - y0 as f32;

            let p00 = img.get_pixel(x0 as u32, y0 as u32).0;
            let p10 = img.get_pixel(x1 as u32, y0 as u32).0;
            let p01 = img.get_pixel(x0 as u32, y1 as u32).0;
            let p11 = img.get_pixel(x1 as u32, y1 as u32).0;

            let mut px = [0_u8; 3];
            for c in 0..3 {
                let top = f32::from(p00[c]) * (1.0 - fx) + f32::from(p10[c]) * fx;
                let bot = f32::from(p01[c]) * (1.0 - fx) + f32::from(p11[c]) * fx;
                let val = top * (1.0 - fy) + bot * fy;
                px[c] = val.round().clamp(0.0, 255.0) as u8;
            }
            out.put_pixel(u, v, image::Rgb(px));
        }
    }
    out
}

fn iou(a: &ScrfdDetection, b: &ScrfdDetection) -> f32 {
    let ix1 = a.x1.max(b.x1);
    let iy1 = a.y1.max(b.y1);
    let ix2 = a.x2.min(b.x2);
    let iy2 = a.y2.min(b.y2);
    let iw = (ix2 - ix1).max(0.0);
    let ih = (iy2 - iy1).max(0.0);
    let inter = iw * ih;
    if inter <= 0.0 {
        return 0.0;
    }
    let area_a = (a.x2 - a.x1).max(0.0) * (a.y2 - a.y1).max(0.0);
    let area_b = (b.x2 - b.x1).max(0.0) * (b.y2 - b.y1).max(0.0);
    inter / (area_a + area_b - inter).max(1e-6)
}

pub fn nms(mut dets: Vec<ScrfdDetection>, iou_thresh: f32) -> Vec<ScrfdDetection> {
    dets.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut keep = Vec::new();
    let mut suppressed = vec![false; dets.len()];
    for i in 0..dets.len() {
        if suppressed[i] {
            continue;
        }
        keep.push(dets[i].clone());
        for j in (i + 1)..dets.len() {
            if !suppressed[j] && iou(&dets[i], &dets[j]) > iou_thresh {
                suppressed[j] = true;
            }
        }
    }
    keep
}

/// Decodes one SCRFD FPN stride (`8`, `16`, or `32`) with 2 anchors per cell.
fn decode_scrfd_stride(
    stride: usize,
    scores: &[f32],
    bboxes: &[f32],
    kps: &[f32],
    input_size: usize,
    det_scale: f32,
    score_thresh: f32,
    out: &mut Vec<ScrfdDetection>,
) {
    let fh = input_size / stride;
    let fw = input_size / stride;
    let num_anchors = 2_usize;
    let s = stride as f32;
    let expected = fh * fw * num_anchors;
    if scores.len() < expected || bboxes.len() < expected * 4 || kps.len() < expected * 10 {
        return;
    }
    for row in 0..fh {
        for col in 0..fw {
            let cx = col as f32 * s;
            let cy = row as f32 * s;
            let cell_idx = (row * fw + col) * num_anchors;
            for a in 0..num_anchors {
                let idx = cell_idx + a;
                let score = scores[idx];
                if score < score_thresh {
                    continue;
                }
                let bo = idx * 4;
                let x1 = (cx - bboxes[bo] * s) / det_scale;
                let y1 = (cy - bboxes[bo + 1] * s) / det_scale;
                let x2 = (cx + bboxes[bo + 2] * s) / det_scale;
                let y2 = (cy + bboxes[bo + 3] * s) / det_scale;

                let ko = idx * 10;
                let mut landmarks = [Point2D { x: 0.0, y: 0.0 }; 5];
                for (k, lm) in landmarks.iter_mut().enumerate() {
                    lm.x = (cx + kps[ko + k * 2] * s) / det_scale;
                    lm.y = (cy + kps[ko + k * 2 + 1] * s) / det_scale;
                }

                out.push(ScrfdDetection {
                    x1,
                    y1,
                    x2,
                    y2,
                    score,
                    landmarks,
                });
            }
        }
    }
}

/// Checks whether the `buffalo_l` ONNX files exist in `models_dir`.
pub fn models_present(models_dir: &Path) -> bool {
    models_dir.join("det_10g.onnx").is_file() && models_dir.join("w600k_r50.onnx").is_file()
}

/// Checks whether Ultra-Light-Fast-Generic-Face-Detector-1MB (`version-RFB-320.onnx`) exists.
pub fn ultra_light_present(models_dir: &Path) -> bool {
    models_dir.join("version-RFB-320.onnx").is_file()
}

/// Checks whether a user-exported Baidu PyramidBox ONNX model exists (`pyramidbox.onnx`).
pub fn pyramidbox_present(models_dir: &Path) -> bool {
    models_dir.join("pyramidbox.onnx").is_file()
}

fn run_arcface_session(
    session: &mut Session,
    input_name: &str,
    aligned: &RgbImage,
) -> Result<Vec<f32>, String> {
    let s = REC_INPUT_SIZE as usize;
    let plane = s * s;
    let mut blob = vec![0.0_f32; 3 * plane];
    for y in 0..s {
        for x in 0..s {
            let p = aligned.get_pixel(x as u32, y as u32).0;
            let off = y * s + x;
            blob[off] = (f32::from(p[0]) - 127.5) / 127.5;
            blob[plane + off] = (f32::from(p[1]) - 127.5) / 127.5;
            blob[2 * plane + off] = (f32::from(p[2]) - 127.5) / 127.5;
        }
    }
    let input_tensor = Tensor::from_array(([1usize, 3, s, s], blob))
        .map_err(|e| format!("ArcFace tensor creation failed: {e}"))?;
    let outputs = session
        .run(ort::inputs![input_name => input_tensor])
        .map_err(|e| format!("ArcFace inference failed: {e}"))?;
    let (_, data) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("ArcFace output extraction failed: {e}"))?;
    Ok(l2_normalize(data.to_vec()))
}

fn luma8x8_descriptor(img: &RgbImage) -> Vec<f32> {
    let small = image::DynamicImage::ImageRgb8(img.clone())
        .resize_exact(8, 8, FilterType::Triangle)
        .into_luma8();
    let raw: Vec<f32> = small.as_raw().iter().map(|&p| f32::from(p)).collect();
    let mean = raw.iter().sum::<f32>() / raw.len() as f32;
    l2_normalize(raw.into_iter().map(|v| v - mean).collect())
}

/// Masks out the lower face (`y >= 64`) on an aligned 112×112 crop with neutral gray
/// to isolate the periocular region (eyes, eyebrows, upper nose bridge) in the ArcFace frame.
fn mask_lower_face_for_periocular(aligned: &RgbImage) -> RgbImage {
    let mut masked = aligned.clone();
    for y in 64..masked.height() {
        for x in 0..masked.width() {
            masked.put_pixel(x, y, image::Rgb([128, 128, 128]));
        }
    }
    masked
}

fn save_avatar_and_build_crop(
    rgb: &RgbImage,
    media_id: &str,
    idx: usize,
    face_cache_dir: &Path,
    x0: u32,
    y0: u32,
    bw: u32,
    bh: u32,
    recognizer: Option<&mut (Session, String)>,
    arcface_version: &'static str,
    local_version: &'static str,
) -> Result<FaceCrop, String> {
    let (img_w, img_h) = (rgb.width(), rgb.height());
    let inner = image::imageops::crop_imm(rgb, x0, y0, bw, bh).to_image();
    let aligned_112 =
        image::imageops::resize(&inner, REC_INPUT_SIZE, REC_INPUT_SIZE, FilterType::Triangle);
    let liveness = evaluate_liveness(&aligned_112, None, None);

    let pad_x = bw / 5;
    let pad_y = bh / 5;
    let px0 = x0.saturating_sub(pad_x);
    let py0 = y0.saturating_sub(pad_y);
    let px1 = (x0 + bw + pad_x).min(img_w);
    let py1 = (y0 + bh + pad_y).min(img_h);
    let avatar_raw = image::imageops::crop_imm(
        rgb,
        px0,
        py0,
        px1.saturating_sub(px0).max(1),
        py1.saturating_sub(py0).max(1),
    )
    .to_image();
    let avatar = image::DynamicImage::ImageRgb8(avatar_raw)
        .thumbnail(MAX_ALIGNED_FACE_DIM, MAX_ALIGNED_FACE_DIM);
    let crop_path: PathBuf = face_cache_dir.join(format!("{media_id}_{idx}.jpg"));
    let _ = avatar.save_with_format(&crop_path, image::ImageFormat::Jpeg);

    if liveness.verdict == LivenessVerdict::NonLiving {
        return Ok(FaceCrop {
            bounds: FaceBox {
                x: x0,
                y: y0,
                width: bw,
                height: bh,
            },
            crop_path,
            descriptor: Vec::new(),
            periocular_descriptor: None,
            quality_score: 0.0,
            is_core: false,
            yaw_angle: None,
            model_version: local_version,
            entity_type: LivenessVerdict::NonLiving,
        });
    }

    let (descriptor, periocular_descriptor, model_version) = match recognizer {
        Some((sess, input_name)) => {
            let global_emb = run_arcface_session(sess, input_name, &aligned_112)?;
            let peri_crop = mask_lower_face_for_periocular(&aligned_112);
            let peri_emb = run_arcface_session(sess, input_name, &peri_crop)?;
            (global_emb, Some(peri_emb), arcface_version)
        }
        None => (luma8x8_descriptor(&inner), None, local_version),
    };

    let gray = image::DynamicImage::ImageRgb8(aligned_112).into_luma8();
    let lap_var = laplacian_variance(
        gray.as_raw(),
        REC_INPUT_SIZE as usize,
        REC_INPUT_SIZE as usize,
    );
    let (quality_score, raw_core) = compute_face_quality(bw, bh, lap_var, None);
    let is_core = raw_core && liveness.verdict == LivenessVerdict::Living;

    Ok(FaceCrop {
        bounds: FaceBox {
            x: x0,
            y: y0,
            width: bw,
            height: bh,
        },
        crop_path,
        descriptor,
        periocular_descriptor,
        quality_score,
        is_core,
        yaw_angle: None,
        model_version,
        entity_type: liveness.verdict,
    })
}

/// Decodes Ultra-Light-Fast-Generic-Face-Detector-1MB normalized outputs:
/// `scores` `[N, 2]` (bg, face) and `boxes` `[N, 4]` (`x1, y1, x2, y2` in `[0, 1]`).
pub fn decode_ultra_light_outputs(
    scores: &[f32],
    boxes: &[f32],
    img_w: f32,
    img_h: f32,
    score_thresh: f32,
) -> Vec<ScrfdDetection> {
    let n = (scores.len() / 2).min(boxes.len() / 4);
    let mut dets = Vec::new();
    let empty_lm = [Point2D { x: 0.0, y: 0.0 }; 5];
    for i in 0..n {
        let face_score = scores[i * 2 + 1];
        if face_score < score_thresh {
            continue;
        }
        let b = i * 4;
        let x1 = (boxes[b] * img_w).clamp(0.0, img_w);
        let y1 = (boxes[b + 1] * img_h).clamp(0.0, img_h);
        let x2 = (boxes[b + 2] * img_w).clamp(0.0, img_w);
        let y2 = (boxes[b + 3] * img_h).clamp(0.0, img_h);
        if x2 <= x1 || y2 <= y1 {
            continue;
        }
        dets.push(ScrfdDetection {
            x1,
            y1,
            x2,
            y2,
            score: face_score,
            landmarks: empty_lm,
        });
    }
    nms(dets, DEFAULT_NMS_IOU_THRESH)
}

/// Ultra-Light-Fast-Generic-Face-Detector-1MB (`version-RFB-320.onnx`, ~1.2 MB) runner.
/// Pairs with ArcFace `w600k_r50.onnx` if present, otherwise falls back to `pixel_luma8x8_v1`.
pub struct UltraLightEngine {
    detector: Session,
    det_input_name: String,
    recognizer: Option<(Session, String)>,
}

impl UltraLightEngine {
    pub fn load(ultra_light_dir: &Path, arcface_dir: Option<&Path>) -> Result<Self, String> {
        let det_path = ultra_light_dir.join("version-RFB-320.onnx");
        if !det_path.is_file() {
            return Err(format!(
                "Missing version-RFB-320.onnx in {}",
                ultra_light_dir.display()
            ));
        }
        let env = crate::shared_ort_env()?;
        let (detector, det_ep) = build_session(env, &det_path)?;
        let det_input_name = detector
            .inputs()
            .first()
            .map(|i| i.name().to_owned())
            .unwrap_or_else(|| "input".to_owned());

        let recognizer = arcface_dir
            .map(|d| d.join("w600k_r50.onnx"))
            .filter(|p| p.is_file())
            .and_then(|rec_path| match build_session(env, &rec_path) {
                Ok((sess, _)) => {
                    let name = sess
                        .inputs()
                        .first()
                        .map(|i| i.name().to_owned())
                        .unwrap_or_else(|| "input.1".to_owned());
                    Some((sess, name))
                }
                Err(err) => {
                    tracing::warn!(error = %err, "ArcFace load failed for Ultra-Light; using local descriptor");
                    None
                }
            });

        tracing::info!(
            task = "faces_init",
            provider = det_ep,
            has_arcface = recognizer.is_some(),
            "loaded Ultra-Light RFB-320 engine"
        );
        Ok(Self {
            detector,
            det_input_name,
            recognizer,
        })
    }

    pub fn detect(
        &mut self,
        rgb: &RgbImage,
        score_thresh: f32,
    ) -> Result<Vec<ScrfdDetection>, String> {
        let (orig_w, orig_h) = (rgb.width(), rgb.height());
        if orig_w == 0 || orig_h == 0 {
            return Ok(Vec::new());
        }
        let resized =
            image::imageops::resize(rgb, ULTRA_LIGHT_W, ULTRA_LIGHT_H, FilterType::Triangle);
        let (w, h) = (ULTRA_LIGHT_W as usize, ULTRA_LIGHT_H as usize);
        let plane = w * h;
        let mut blob = vec![0.0_f32; 3 * plane];
        for y in 0..h {
            for x in 0..w {
                let p = resized.get_pixel(x as u32, y as u32).0;
                let off = y * w + x;
                blob[off] = (f32::from(p[0]) - 127.0) / 128.0;
                blob[plane + off] = (f32::from(p[1]) - 127.0) / 128.0;
                blob[2 * plane + off] = (f32::from(p[2]) - 127.0) / 128.0;
            }
        }
        let input_tensor = Tensor::from_array(([1usize, 3, h, w], blob))
            .map_err(|e| format!("Ultra-Light tensor creation failed: {e}"))?;
        let outputs = self
            .detector
            .run(ort::inputs![self.det_input_name.as_str() => input_tensor])
            .map_err(|e| format!("Ultra-Light inference failed: {e}"))?;

        let mut scores: Option<Vec<f32>> = None;
        let mut boxes: Option<Vec<f32>> = None;
        for (_, val) in outputs.iter() {
            let Ok((shape, data)) = val.try_extract_tensor::<f32>() else {
                continue;
            };
            match shape.last().copied() {
                Some(2) => scores = Some(data.to_vec()),
                Some(4) => boxes = Some(data.to_vec()),
                _ => {}
            }
        }
        let (Some(sc), Some(bx)) = (scores, boxes) else {
            return Err(
                "Unexpected Ultra-Light ONNX output shapes (expected [1,N,2] and [1,N,4])".into(),
            );
        };
        Ok(decode_ultra_light_outputs(
            &sc,
            &bx,
            orig_w as f32,
            orig_h as f32,
            score_thresh,
        ))
    }

    pub fn detect_and_embed(
        &mut self,
        media_id: &str,
        path: &Path,
        face_cache_dir: &Path,
        score_thresh: f32,
    ) -> Result<Vec<FaceCrop>, String> {
        let Some(rgb) = decode_rgb_max_dim(path, 1024) else {
            return Ok(Vec::new());
        };
        self.detect_and_embed_rgb(media_id, &rgb, face_cache_dir, score_thresh)
    }

    pub fn detect_and_embed_rgb(
        &mut self,
        media_id: &str,
        rgb: &RgbImage,
        face_cache_dir: &Path,
        score_thresh: f32,
    ) -> Result<Vec<FaceCrop>, String> {
        let dets = self.detect(rgb, score_thresh)?;
        if dets.is_empty() {
            return Ok(Vec::new());
        }
        let _ = std::fs::create_dir_all(face_cache_dir);
        let (img_w, img_h) = (rgb.width(), rgb.height());
        let mut crops = Vec::with_capacity(dets.len());
        for (idx, d) in dets.into_iter().enumerate() {
            let x0 = d.x1.max(0.0).floor() as u32;
            let y0 = d.y1.max(0.0).floor() as u32;
            let x1 = d.x2.min(img_w as f32).ceil() as u32;
            let y1 = d.y2.min(img_h as f32).ceil() as u32;
            let bw = x1.saturating_sub(x0).max(1);
            let bh = y1.saturating_sub(y0).max(1);
            crops.push(save_avatar_and_build_crop(
                rgb,
                media_id,
                idx,
                face_cache_dir,
                x0,
                y0,
                bw,
                bh,
                self.recognizer.as_mut(),
                ULTRA_LIGHT_ARCFACE_MODEL_VERSION,
                ULTRA_LIGHT_LOCAL_MODEL_VERSION,
            )?);
        }
        Ok(crops)
    }
}

/// Baidu PyramidBox (*PyramidBox: A Context-assisted Single Shot Face Detector*, ECCV 2018)
/// ONNX adapter. Requires a user-exported `models/pyramidbox/pyramidbox.onnx` (via `paddle2onnx`)
/// that outputs post-NMS `[N, 6]` (`[class, score, x1, y1, x2, y2]`) or `[N, 5]` boxes.
pub struct PyramidBoxEngine {
    detector: Session,
    det_input_name: String,
    recognizer: Option<(Session, String)>,
}

impl PyramidBoxEngine {
    pub fn load(pyramidbox_dir: &Path, arcface_dir: Option<&Path>) -> Result<Self, String> {
        let det_path = pyramidbox_dir.join("pyramidbox.onnx");
        if !det_path.is_file() {
            return Err(format!(
                "Missing {} — Baidu distributes PyramidBox in PaddlePaddle format. Export it with `paddle2onnx` to models/pyramidbox/pyramidbox.onnx.",
                det_path.display()
            ));
        }
        let env = crate::shared_ort_env()?;
        let (detector, det_ep) = build_session(env, &det_path)?;
        let det_input_name = detector
            .inputs()
            .first()
            .map(|i| i.name().to_owned())
            .unwrap_or_else(|| "image".to_owned());

        let recognizer = arcface_dir
            .map(|d| d.join("w600k_r50.onnx"))
            .filter(|p| p.is_file())
            .and_then(|rec_path| match build_session(env, &rec_path) {
                Ok((sess, _)) => {
                    let name = sess
                        .inputs()
                        .first()
                        .map(|i| i.name().to_owned())
                        .unwrap_or_else(|| "input.1".to_owned());
                    Some((sess, name))
                }
                Err(_) => None,
            });

        tracing::info!(
            task = "faces_init",
            provider = det_ep,
            has_arcface = recognizer.is_some(),
            "loaded PyramidBox ONNX engine"
        );
        Ok(Self {
            detector,
            det_input_name,
            recognizer,
        })
    }

    pub fn detect_and_embed(
        &mut self,
        media_id: &str,
        path: &Path,
        face_cache_dir: &Path,
        score_thresh: f32,
    ) -> Result<Vec<FaceCrop>, String> {
        let Some(rgb) = decode_rgb_max_dim(path, 1280) else {
            return Ok(Vec::new());
        };
        self.detect_and_embed_rgb(media_id, &rgb, face_cache_dir, score_thresh)
    }

    pub fn detect_and_embed_rgb(
        &mut self,
        media_id: &str,
        rgb: &RgbImage,
        face_cache_dir: &Path,
        score_thresh: f32,
    ) -> Result<Vec<FaceCrop>, String> {
        let (orig_w, orig_h) = (rgb.width(), rgb.height());
        if orig_w == 0 || orig_h == 0 {
            return Ok(Vec::new());
        }
        // PyramidBox (VGG-16 / S3FD backbone) uses BGR order with ImageNet/VOC mean [104, 117, 123].
        let s = PYRAMIDBOX_INPUT_SIZE as usize;
        let resized = image::imageops::resize(
            rgb,
            PYRAMIDBOX_INPUT_SIZE,
            PYRAMIDBOX_INPUT_SIZE,
            FilterType::Triangle,
        );
        let plane = s * s;
        let mut blob = vec![0.0_f32; 3 * plane];
        for y in 0..s {
            for x in 0..s {
                let p = resized.get_pixel(x as u32, y as u32).0;
                let off = y * s + x;
                blob[off] = f32::from(p[2]) - 104.0; // B
                blob[plane + off] = f32::from(p[1]) - 117.0; // G
                blob[2 * plane + off] = f32::from(p[0]) - 123.0; // R
            }
        }
        let input_tensor = Tensor::from_array(([1usize, 3, s, s], blob))
            .map_err(|e| format!("PyramidBox tensor creation failed: {e}"))?;
        let outputs = self
            .detector
            .run(ort::inputs![self.det_input_name.as_str() => input_tensor])
            .map_err(|e| format!("PyramidBox inference failed: {e}"))?;

        let (shape, data) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("PyramidBox output extraction failed: {e}"))?;
        let cols = shape.last().copied().unwrap_or(0) as usize;
        let empty_lm = [Point2D { x: 0.0, y: 0.0 }; 5];
        let mut dets = Vec::new();
        if cols == 6 || cols == 5 {
            let offset = if cols == 6 { 1 } else { 0 };
            for row in data.chunks_exact(cols) {
                let score = row[offset];
                if score < score_thresh {
                    continue;
                }
                let mut x1 = row[offset + 1];
                let mut y1 = row[offset + 2];
                let mut x2 = row[offset + 3];
                let mut y2 = row[offset + 4];
                if x2 <= 1.5 && y2 <= 1.5 {
                    x1 *= orig_w as f32;
                    x2 *= orig_w as f32;
                    y1 *= orig_h as f32;
                    y2 *= orig_h as f32;
                } else {
                    x1 *= orig_w as f32 / PYRAMIDBOX_INPUT_SIZE as f32;
                    x2 *= orig_w as f32 / PYRAMIDBOX_INPUT_SIZE as f32;
                    y1 *= orig_h as f32 / PYRAMIDBOX_INPUT_SIZE as f32;
                    y2 *= orig_h as f32 / PYRAMIDBOX_INPUT_SIZE as f32;
                }
                x1 = x1.clamp(0.0, orig_w as f32);
                y1 = y1.clamp(0.0, orig_h as f32);
                x2 = x2.clamp(0.0, orig_w as f32);
                y2 = y2.clamp(0.0, orig_h as f32);
                if x2 > x1 && y2 > y1 {
                    dets.push(ScrfdDetection {
                        x1,
                        y1,
                        x2,
                        y2,
                        score,
                        landmarks: empty_lm,
                    });
                }
            }
        } else {
            return Err(format!(
                "Unsupported PyramidBox ONNX output shape {:?} (expected post-NMS [N,6] or [N,5] boxes)",
                shape
            ));
        }

        let dets = nms(dets, DEFAULT_NMS_IOU_THRESH);
        if dets.is_empty() {
            return Ok(Vec::new());
        }
        let _ = std::fs::create_dir_all(face_cache_dir);
        let mut crops = Vec::with_capacity(dets.len());
        for (idx, d) in dets.into_iter().enumerate() {
            let x0 = d.x1.max(0.0).floor() as u32;
            let y0 = d.y1.max(0.0).floor() as u32;
            let x1 = d.x2.min(orig_w as f32).ceil() as u32;
            let y1 = d.y2.min(orig_h as f32).ceil() as u32;
            let bw = x1.saturating_sub(x0).max(1);
            let bh = y1.saturating_sub(y0).max(1);
            crops.push(save_avatar_and_build_crop(
                rgb,
                media_id,
                idx,
                face_cache_dir,
                x0,
                y0,
                bw,
                bh,
                self.recognizer.as_mut(),
                PYRAMIDBOX_ARCFACE_MODEL_VERSION,
                PYRAMIDBOX_LOCAL_MODEL_VERSION,
            )?);
        }
        Ok(crops)
    }
}

pub struct OnnxFaceEngine {
    detector: Session,
    recognizer: Session,
    det_input_name: String,
    rec_input_name: String,
    provider_label: &'static str,
}

fn build_session(env: &Environment, model_path: &Path) -> Result<(Session, &'static str), String> {
    let (sess, ep) = crate::gpu_pipeline::build_session_cascade(env, model_path, None)?;
    Ok((sess, ep.as_str()))
}

impl OnnxFaceEngine {
    pub fn load(models_dir: &Path) -> Result<Self, String> {
        let det_path = models_dir.join("det_10g.onnx");
        let rec_path = models_dir.join("w600k_r50.onnx");
        if !det_path.is_file() || !rec_path.is_file() {
            return Err(format!(
                "Missing buffalo_l ONNX models in {} (expected det_10g.onnx and w600k_r50.onnx)",
                models_dir.display()
            ));
        }
        let env = crate::shared_ort_env()?;
        let (detector, det_ep) = build_session(env, &det_path)?;
        let (recognizer, rec_ep) = build_session(env, &rec_path)?;
        let det_input_name = detector
            .inputs()
            .first()
            .map(|i| i.name().to_owned())
            .unwrap_or_else(|| "input.1".to_owned());
        let rec_input_name = recognizer
            .inputs()
            .first()
            .map(|i| i.name().to_owned())
            .unwrap_or_else(|| "input.1".to_owned());
        let provider_label = if det_ep == "DirectML" && rec_ep == "DirectML" {
            "DirectML"
        } else {
            "CPU"
        };
        tracing::info!(
            task = "faces_init",
            provider = provider_label,
            det_input = %det_input_name,
            rec_input = %rec_input_name,
            "loaded SCRFD + ArcFace ONNX engine"
        );
        Ok(Self {
            detector,
            recognizer,
            det_input_name,
            rec_input_name,
            provider_label,
        })
    }

    pub fn provider(&self) -> &'static str {
        self.provider_label
    }

    /// Runs SCRFD human face detection with 5-point landmarks, aligns each face to 112×112,
    /// checks quality (resolution, Laplacian blur, yaw), and extracts 512-d L2-normalized ArcFace embeddings.
    pub fn detect_and_embed(
        &mut self,
        media_id: &str,
        path: &Path,
        face_cache_dir: &Path,
        score_thresh: f32,
    ) -> Result<Vec<FaceCrop>, String> {
        let Some(rgb) = decode_rgb_max_dim(path, 1280) else {
            return Ok(Vec::new());
        };
        self.detect_and_embed_rgb(media_id, &rgb, face_cache_dir, score_thresh)
    }

    pub fn detect_and_embed_rgb(
        &mut self,
        media_id: &str,
        rgb: &RgbImage,
        face_cache_dir: &Path,
        score_thresh: f32,
    ) -> Result<Vec<FaceCrop>, String> {
        let dets = self.detect(rgb, score_thresh)?;
        if dets.is_empty() {
            return Ok(Vec::new());
        }

        let _ = std::fs::create_dir_all(face_cache_dir);
        let (img_w, img_h) = (rgb.width(), rgb.height());
        let mut crops = Vec::with_capacity(dets.len());

        for (idx, d) in dets.into_iter().enumerate() {
            let Some(tfm) = SimilarityTransform::fit(&d.landmarks, &ARCFACE_DST_LANDMARKS) else {
                continue;
            };
            let aligned = warp_face_rgb(rgb, &tfm, REC_INPUT_SIZE);
            let yaw = estimate_yaw_degrees(&d.landmarks);
            let liveness = evaluate_liveness(&aligned, Some(&d.landmarks), Some(yaw));

            let x0 = d.x1.max(0.0).floor() as u32;
            let y0 = d.y1.max(0.0).floor() as u32;
            let x1 = d.x2.min(img_w as f32).ceil() as u32;
            let y1 = d.y2.min(img_h as f32).ceil() as u32;
            let bw = x1.saturating_sub(x0).max(1);
            let bh = y1.saturating_sub(y0).max(1);

            let crop_path: PathBuf = face_cache_dir.join(format!("{media_id}_{idx}.jpg"));

            if liveness.verdict == LivenessVerdict::NonLiving {
                crops.push(FaceCrop {
                    bounds: FaceBox {
                        x: x0,
                        y: y0,
                        width: bw,
                        height: bh,
                    },
                    crop_path,
                    descriptor: Vec::new(),
                    periocular_descriptor: None,
                    quality_score: 0.0,
                    is_core: false,
                    yaw_angle: Some(yaw),
                    model_version: ARCFACE_MODEL_VERSION,
                    entity_type: LivenessVerdict::NonLiving,
                });
                continue;
            }

            let embedding = self.embed_aligned(&aligned)?;
            let peri_crop = mask_lower_face_for_periocular(&aligned);
            let peri_embedding = self.embed_aligned(&peri_crop)?;

            // Quality gate on aligned grayscale crop (sharpness) + original face box size + landmark yaw.
            let gray = image::DynamicImage::ImageRgb8(aligned.clone()).into_luma8();
            let lap_var = laplacian_variance(
                gray.as_raw(),
                REC_INPUT_SIZE as usize,
                REC_INPUT_SIZE as usize,
            );
            let (quality_score, raw_core) = compute_face_quality(bw, bh, lap_var, Some(yaw));
            let is_core = raw_core && liveness.verdict == LivenessVerdict::Living;

            // Save padded portrait crop for the People UI avatar.
            let pad_x = bw / 5;
            let pad_y = bh / 5;
            let px0 = x0.saturating_sub(pad_x);
            let py0 = y0.saturating_sub(pad_y);
            let px1 = (x0 + bw + pad_x).min(img_w);
            let py1 = (y0 + bh + pad_y).min(img_h);
            let avatar_raw = image::imageops::crop_imm(
                rgb,
                px0,
                py0,
                px1.saturating_sub(px0).max(1),
                py1.saturating_sub(py0).max(1),
            )
            .to_image();
            let avatar = image::DynamicImage::ImageRgb8(avatar_raw)
                .thumbnail(MAX_ALIGNED_FACE_DIM, MAX_ALIGNED_FACE_DIM);
            let _ = avatar.save_with_format(&crop_path, image::ImageFormat::Jpeg);

            crops.push(FaceCrop {
                bounds: FaceBox {
                    x: x0,
                    y: y0,
                    width: bw,
                    height: bh,
                },
                crop_path,
                descriptor: embedding,
                periocular_descriptor: Some(peri_embedding),
                quality_score,
                is_core,
                yaw_angle: Some(yaw),
                model_version: ARCFACE_MODEL_VERSION,
                entity_type: liveness.verdict,
            });
        }
        Ok(crops)
    }

    fn detect(&mut self, rgb: &RgbImage, score_thresh: f32) -> Result<Vec<ScrfdDetection>, String> {
        let (orig_w, orig_h) = (rgb.width(), rgb.height());
        if orig_w == 0 || orig_h == 0 {
            return Ok(Vec::new());
        }
        let s_size = DET_INPUT_SIZE as usize;
        let det_scale =
            (DET_INPUT_SIZE as f32 / orig_w as f32).min(DET_INPUT_SIZE as f32 / orig_h as f32);
        let new_w = (orig_w as f32 * det_scale)
            .round()
            .clamp(1.0, DET_INPUT_SIZE as f32) as u32;
        let new_h = (orig_h as f32 * det_scale)
            .round()
            .clamp(1.0, DET_INPUT_SIZE as f32) as u32;

        let resized = image::imageops::resize(rgb, new_w, new_h, FilterType::Triangle);

        // Top-left aligned RGB NCHW canvas normalized with (px - 127.5) / 128.0.
        let plane = s_size * s_size;
        let mut blob = vec![-127.5_f32 / 128.0; 3 * plane];
        for y in 0..new_h as usize {
            for x in 0..new_w as usize {
                let p = resized.get_pixel(x as u32, y as u32).0;
                let off = y * s_size + x;
                blob[off] = (f32::from(p[0]) - 127.5) / 128.0;
                blob[plane + off] = (f32::from(p[1]) - 127.5) / 128.0;
                blob[2 * plane + off] = (f32::from(p[2]) - 127.5) / 128.0;
            }
        }

        let input_tensor = Tensor::from_array(([1usize, 3, s_size, s_size], blob))
            .map_err(|e| format!("SCRFD tensor creation failed: {e}"))?;
        let outputs = self
            .detector
            .run(ort::inputs![self.det_input_name.as_str() => input_tensor])
            .map_err(|e| format!("SCRFD inference failed: {e}"))?;

        // Match output tensors by shape rather than numeric node name:
        // stride 8 -> 12800 rows, stride 16 -> 3200 rows, stride 32 -> 800 rows.
        let mut buckets: [(Option<Vec<f32>>, Option<Vec<f32>>, Option<Vec<f32>>); 3] =
            [(None, None, None), (None, None, None), (None, None, None)];
        for (_, value) in outputs.iter() {
            let Ok((shape, data)) = value.try_extract_tensor::<f32>() else {
                continue;
            };
            if shape.len() != 2 {
                continue;
            }
            let rows = shape[0] as usize;
            let cols = shape[1] as usize;
            let slot = match rows {
                12800 => 0,
                3200 => 1,
                800 => 2,
                _ => continue,
            };
            match cols {
                1 => buckets[slot].0 = Some(data.to_vec()),
                4 => buckets[slot].1 = Some(data.to_vec()),
                10 => buckets[slot].2 = Some(data.to_vec()),
                _ => {}
            }
        }

        let mut dets = Vec::new();
        for (slot, stride) in [8_usize, 16, 32].into_iter().enumerate() {
            if let (Some(ref sc), Some(ref bb), Some(ref kp)) = buckets[slot] {
                decode_scrfd_stride(
                    stride,
                    sc,
                    bb,
                    kp,
                    s_size,
                    det_scale,
                    score_thresh,
                    &mut dets,
                );
            }
        }
        Ok(nms(dets, DEFAULT_NMS_IOU_THRESH))
    }

    pub fn embed_aligned(&mut self, aligned: &RgbImage) -> Result<Vec<f32>, String> {
        run_arcface_session(&mut self.recognizer, &self.rec_input_name, aligned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similarity_transform_recovers_arcface_landmarks() {
        let scale = 2.0_f32;
        let tx = 15.0_f32;
        let ty = -10.0_f32;
        let src: [Point2D; 5] = ARCFACE_DST_LANDMARKS.map(|(x, y)| Point2D {
            x: (x - tx) / scale,
            y: (y - ty) / scale,
        });
        let tfm = SimilarityTransform::fit(&src, &ARCFACE_DST_LANDMARKS).unwrap();
        for i in 0..5 {
            let (u, v) = tfm.apply(src[i]);
            assert!((u - ARCFACE_DST_LANDMARKS[i].0).abs() < 1e-3);
            assert!((v - ARCFACE_DST_LANDMARKS[i].1).abs() < 1e-3);
            let (sx, sy) = tfm.inverse(u, v).unwrap();
            assert!((sx - src[i].x).abs() < 1e-3);
            assert!((sy - src[i].y).abs() < 1e-3);
        }
    }

    #[test]
    fn yaw_estimation_distinguishes_frontal_and_profile() {
        let frontal = [
            Point2D { x: 40.0, y: 50.0 },
            Point2D { x: 80.0, y: 50.0 },
            Point2D { x: 60.0, y: 70.0 },
            Point2D { x: 44.0, y: 90.0 },
            Point2D { x: 76.0, y: 90.0 },
        ];
        assert!(estimate_yaw_degrees(&frontal).abs() < 1.0);

        let profile = [
            Point2D { x: 40.0, y: 50.0 },
            Point2D { x: 80.0, y: 50.0 },
            Point2D { x: 82.0, y: 70.0 },
            Point2D { x: 46.0, y: 90.0 },
            Point2D { x: 78.0, y: 90.0 },
        ];
        assert!(estimate_yaw_degrees(&profile).abs() > 40.0);
    }

    #[test]
    fn nms_suppresses_overlapping_lower_score_box() {
        let lm = [Point2D { x: 0.0, y: 0.0 }; 5];
        let a = ScrfdDetection {
            x1: 10.0,
            y1: 10.0,
            x2: 110.0,
            y2: 110.0,
            score: 0.92,
            landmarks: lm,
        };
        let b = ScrfdDetection {
            x1: 12.0,
            y1: 12.0,
            x2: 112.0,
            y2: 112.0,
            score: 0.78,
            landmarks: lm,
        };
        let c = ScrfdDetection {
            x1: 200.0,
            y1: 200.0,
            x2: 300.0,
            y2: 300.0,
            score: 0.85,
            landmarks: lm,
        };
        let kept = nms(vec![b, a, c], 0.40);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].score, 0.92);
        assert_eq!(kept[1].score, 0.85);
    }

    #[test]
    fn loads_buffalo_l_and_outputs_512d_unit_embedding_when_present() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("models")
            .join("buffalo_l");
        if !models_present(&dir) {
            return;
        }
        let mut engine = OnnxFaceEngine::load(&dir).expect("load buffalo_l ONNX engine");
        // Verify SCRFD detector runs cleanly end-to-end with dynamic output-shape mapping.
        let blank_scene = RgbImage::new(640, 480);
        let dets = engine
            .detect(&blank_scene, DEFAULT_SCRFD_SCORE_THRESH)
            .expect("run SCRFD detection");
        assert!(dets.is_empty(), "blank image should have zero human faces");
        // Verify ArcFace recognizer returns a unit-normalized 512-d embedding.
        let blank = RgbImage::new(REC_INPUT_SIZE, REC_INPUT_SIZE);
        let emb = engine.embed_aligned(&blank).expect("extract embedding");
        assert_eq!(emb.len(), 512);
        let norm: f32 = emb.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-4, "expected unit norm, got {norm}");
    }

    #[test]
    fn ultra_light_decode_parses_normalized_boxes() {
        let scores = vec![0.95_f32, 0.05, 0.10, 0.90];
        let boxes = vec![0.0_f32, 0.0, 0.5, 0.5, 0.25, 0.2, 0.75, 0.8];
        let dets = decode_ultra_light_outputs(&scores, &boxes, 1000.0, 500.0, 0.70);
        assert_eq!(dets.len(), 1);
        assert!((dets[0].x1 - 250.0).abs() < 1e-2);
        assert!((dets[0].y1 - 100.0).abs() < 1e-2);
        assert!((dets[0].x2 - 750.0).abs() < 1e-2);
        assert!((dets[0].y2 - 400.0).abs() < 1e-2);
    }

    #[test]
    fn loads_ultra_light_rfb_320_when_present() {
        let ul_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("models")
            .join("ultra_light");
        if !ultra_light_present(&ul_dir) {
            return;
        }
        let mut engine = UltraLightEngine::load(&ul_dir, None).expect("load Ultra-Light RFB-320");
        let blank = RgbImage::new(640, 480);
        let dets = engine
            .detect(&blank, DEFAULT_ULTRA_LIGHT_SCORE_THRESH)
            .expect("run Ultra-Light detection");
        assert!(dets.is_empty(), "blank image should have zero faces");
    }
}
