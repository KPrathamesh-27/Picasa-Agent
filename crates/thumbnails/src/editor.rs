use crate::{apply_exif_orientation, simd_resize_rgb8, ThumbnailError};
use image::{codecs::jpeg::JpegEncoder, ImageReader, Rgb, RgbImage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const EDIT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct EditParams {
    pub rotate_steps: i32,
    pub flip_h: bool,
    pub flip_v: bool,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub fill_light: f32,
    pub grayscale: bool,
    pub auto_contrast: bool,
    pub auto_color: bool,
}

impl EditParams {
    pub fn is_identity(&self) -> bool {
        self.rotate_steps.rem_euclid(4) == 0
            && !self.flip_h
            && !self.flip_v
            && self.brightness.abs() < 1e-4
            && self.contrast.abs() < 1e-4
            && self.saturation.abs() < 1e-4
            && self.temperature.abs() < 1e-4
            && self.highlights.abs() < 1e-4
            && self.shadows.abs() < 1e-4
            && self.fill_light.abs() < 1e-4
            && !self.grayscale
            && !self.auto_contrast
            && !self.auto_color
    }

    pub fn fingerprint(&self) -> String {
        let json = serde_json::to_string(self).unwrap_or_default();
        let mut h = Sha256::new();
        h.update(EDIT_SCHEMA_VERSION.to_le_bytes());
        h.update(json.as_bytes());
        format!("{:x}", h.finalize())
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned())
    }

    pub fn from_json(s: &str) -> Option<Self> {
        serde_json::from_str(s).ok()
    }
}

fn clamp_u8(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Applies deterministic non-destructive adjustments:
/// Rotate -> Flip -> Auto Color -> Auto Contrast -> Temperature/Tone/Saturation/Grayscale.
pub fn apply_edits(src: &RgbImage, params: &EditParams) -> RgbImage {
    let mut img = match params.rotate_steps.rem_euclid(4) {
        1 => image::imageops::rotate90(src),
        2 => image::imageops::rotate180(src),
        3 => image::imageops::rotate270(src),
        _ => src.clone(),
    };
    if params.flip_h {
        img = image::imageops::flip_horizontal(&img);
    }
    if params.flip_v {
        img = image::imageops::flip_vertical(&img);
    }
    if params.is_identity() {
        return img;
    }

    // Optional Auto Color (gray-world channel gain) & Auto Contrast (1%-99% percentile-like min/max stretch)
    let (mut r_gain, mut g_gain, mut b_gain) = (1.0_f32, 1.0_f32, 1.0_f32);
    let (mut lo_luma, mut hi_luma) = (0.0_f32, 255.0_f32);

    if params.auto_color || params.auto_contrast {
        let mut hist_r = [0u32; 256];
        let mut hist_l = [0u32; 256];
        let (mut sum_r, mut sum_g, mut sum_b) = (0u64, 0u64, 0u64);
        let px_count = (img.width() as u64 * img.height() as u64).max(1);
        for p in img.pixels() {
            let [r, g, b] = p.0;
            sum_r += u64::from(r);
            sum_g += u64::from(g);
            sum_b += u64::from(b);
            hist_r[r as usize] += 1;
            let l = ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b)) >> 8) as usize;
            hist_l[l.min(255)] += 1;
        }
        if params.auto_color {
            let ar = (sum_r as f32 / px_count as f32).max(1.0);
            let ag = (sum_g as f32 / px_count as f32).max(1.0);
            let ab = (sum_b as f32 / px_count as f32).max(1.0);
            let avg = (ar + ag + ab) / 3.0;
            r_gain = (avg / ar).clamp(0.75, 1.35);
            g_gain = (avg / ag).clamp(0.75, 1.35);
            b_gain = (avg / ab).clamp(0.75, 1.35);
        }
        if params.auto_contrast {
            let lo_thresh = (px_count / 100) as u32;
            let hi_thresh = (px_count - px_count / 100) as u32;
            let mut acc = 0u32;
            for (i, &c) in hist_l.iter().enumerate() {
                acc += c;
                if acc >= lo_thresh {
                    lo_luma = i as f32;
                    break;
                }
            }
            acc = 0;
            for (i, &c) in hist_l.iter().enumerate() {
                acc += c;
                if acc >= hi_thresh {
                    hi_luma = i as f32;
                    break;
                }
            }
            if hi_luma - lo_luma < 16.0 {
                lo_luma = 0.0;
                hi_luma = 255.0;
            }
        }
    }

    let contrast_factor = 1.0 + params.contrast.clamp(-0.9, 1.0);
    let bright_offset = params.brightness.clamp(-1.0, 1.0) * 64.0;
    let temp = params.temperature.clamp(-1.0, 1.0) * 28.0;
    let sat = 1.0 + params.saturation.clamp(-1.0, 1.0);
    let sh_boost =
        params.shadows.clamp(-1.0, 1.0) * 45.0 + params.fill_light.clamp(0.0, 1.0) * 55.0;
    let hi_adj = params.highlights.clamp(-1.0, 1.0) * 45.0;
    let span = (hi_luma - lo_luma).max(1.0);

    for p in img.pixels_mut() {
        let mut r = f32::from(p.0[0]) * r_gain;
        let mut g = f32::from(p.0[1]) * g_gain;
        let mut b = f32::from(p.0[2]) * b_gain;

        if params.auto_contrast {
            r = ((r - lo_luma) / span) * 255.0;
            g = ((g - lo_luma) / span) * 255.0;
            b = ((b - lo_luma) / span) * 255.0;
        }

        r += temp;
        b -= temp;

        let luma = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 255.0);
        let shadow_w = (1.0 - luma / 140.0).clamp(0.0, 1.0);
        let high_w = ((luma - 120.0) / 135.0).clamp(0.0, 1.0);
        let tone_delta = bright_offset + sh_boost * shadow_w + hi_adj * high_w;

        r = (r - 128.0) * contrast_factor + 128.0 + tone_delta;
        g = (g - 128.0) * contrast_factor + 128.0 + tone_delta;
        b = (b - 128.0) * contrast_factor + 128.0 + tone_delta;

        let l_after = 0.299 * r + 0.587 * g + 0.114 * b;
        if params.grayscale {
            r = l_after;
            g = l_after;
            b = l_after;
        } else if (sat - 1.0).abs() > 1e-4 {
            r = l_after + (r - l_after) * sat;
            g = l_after + (g - l_after) * sat;
            b = l_after + (b - l_after) * sat;
        }

        *p = Rgb([clamp_u8(r), clamp_u8(g), clamp_u8(b)]);
    }
    img
}

/// Computes a fast, content-sensitive source fingerprint:
/// `"{size_bytes}:{modified_epoch_secs}:{head_tail_sha256_16}"` covering file size,
/// mtime, and SHA-256 of the first 64 KiB + last 64 KiB.
pub fn compute_source_fingerprint(path: &Path) -> Result<String, ThumbnailError> {
    let meta = fs::metadata(path)?;
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 65_536];
    let n1 = f.read(&mut buf)?;
    hasher.update(&buf[..n1]);
    if size > 65_536 {
        let tail_start = size.saturating_sub(65_536);
        f.seek(SeekFrom::Start(tail_start))?;
        let n2 = f.read(&mut buf)?;
        hasher.update(&buf[..n2]);
    }
    let digest = format!("{:x}", hasher.finalize());
    Ok(format!("{size}:{mtime}:{}", &digest[..16]))
}

/// Validates that `src` still matches `expected_fingerprint` before applying an edit recipe.
pub fn validate_source_fingerprint(
    src: &Path,
    expected_fingerprint: &str,
) -> Result<(), ThumbnailError> {
    if expected_fingerprint.is_empty() {
        return Ok(());
    }
    let actual = compute_source_fingerprint(src)?;
    if actual != expected_fingerprint {
        return Err(ThumbnailError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "Source file changed since edit was created (expected fingerprint {expected_fingerprint}, got {actual})"
            ),
        )));
    }
    Ok(())
}

/// Renders a cached <=1400px preview JPEG under `preview_dir` without touching `src`.
pub fn render_edit_preview(
    src: &Path,
    preview_dir: &Path,
    media_id: &str,
    params: &EditParams,
) -> Result<PathBuf, ThumbnailError> {
    fs::create_dir_all(preview_dir)?;
    let key = format!("{}_{}", media_id, &params.fingerprint()[..16]);
    let dest = preview_dir.join(format!("{key}.jpg"));
    if dest.exists() {
        return Ok(dest);
    }
    let raw = fs::read(src)?;
    let img = ImageReader::new(std::io::Cursor::new(&raw))
        .with_guessed_format()?
        .decode()?;
    let oriented = apply_exif_orientation(simd_resize_rgb8(img, 1400), &raw);
    let edited = apply_edits(&oriented, params);
    let tmp = preview_dir.join(format!(".{key}.jpg.tmp"));
    let f = File::create(&tmp)?;
    let mut w = BufWriter::new(f);
    JpegEncoder::new_with_quality(&mut w, 88).encode_image(&edited)?;
    drop(w);
    fs::rename(&tmp, &dest)?;
    Ok(dest)
}

fn unique_export_path(dest_dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let base = dest_dir.join(format!("{stem}_edited.{ext}"));
    if !base.exists() {
        return base;
    }
    for i in 1..10_000 {
        let cand = dest_dir.join(format!("{stem}_edited ({i}).{ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    base
}

/// Exports a full-resolution edited copy to `dest_dir` with collision protection.
/// Never modifies or overwrites `src`.
pub fn export_edited_copy(
    src: &Path,
    dest_dir: &Path,
    params: &EditParams,
    jpeg_quality: u8,
) -> Result<PathBuf, ThumbnailError> {
    fs::create_dir_all(dest_dir)?;
    let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("photo");
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let l = e.to_ascii_lowercase();
            if l == "png" {
                "png"
            } else {
                "jpg"
            }
        })
        .unwrap_or("jpg");
    let dest = unique_export_path(dest_dir, stem, ext);
    let raw = fs::read(src)?;
    let img = ImageReader::new(std::io::Cursor::new(&raw))
        .with_guessed_format()?
        .decode()?
        .into_rgb8();
    let oriented = apply_exif_orientation(img, &raw);
    let edited = apply_edits(&oriented, params);
    let tmp = dest.with_extension(format!("{ext}.photoagent-tmp"));
    if ext == "png" {
        edited.save_with_format(&tmp, image::ImageFormat::Png)?;
    } else {
        let f = File::create(&tmp)?;
        let mut w = BufWriter::new(f);
        JpegEncoder::new_with_quality(&mut w, jpeg_quality.clamp(50, 100)).encode_image(&edited)?;
    }
    fs::rename(&tmp, &dest)?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotate_flip_and_tone_edits_are_deterministic_and_leave_original_untouched() {
        let mut src = RgbImage::new(4, 2);
        src.put_pixel(0, 0, Rgb([100, 120, 140]));
        let params = EditParams {
            rotate_steps: 1,
            flip_h: true,
            brightness: 0.2,
            grayscale: true,
            ..Default::default()
        };
        let out1 = apply_edits(&src, &params);
        let out2 = apply_edits(&src, &params);
        assert_eq!(out1.dimensions(), (2, 4));
        assert_eq!(out1.as_raw(), out2.as_raw());
    }

    #[test]
    fn export_edited_copy_avoids_collisions_and_preserves_original() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("sample.png");
        RgbImage::from_pixel(8, 8, Rgb([10, 20, 30]))
            .save(&src)
            .unwrap();
        let orig_bytes = fs::read(&src).unwrap();

        let p = EditParams {
            contrast: 0.25,
            ..Default::default()
        };
        let e1 = export_edited_copy(&src, dir.path(), &p, 92).unwrap();
        let e2 = export_edited_copy(&src, dir.path(), &p, 92).unwrap();
        assert_ne!(e1, e2);
        assert!(e1.exists() && e2.exists());
        assert_eq!(fs::read(&src).unwrap(), orig_bytes);
    }

    #[test]
    fn repeated_rotations_flips_extremes_tones_formats_and_fingerprint_validation() {
        // 1. 4x90° rotation and 2x flip return exact original pixels
        let mut base = RgbImage::new(4, 3);
        for y in 0..3 {
            for x in 0..4 {
                base.put_pixel(x, y, Rgb([(x * 50) as u8, (y * 70) as u8, 120]));
            }
        }
        let mut cur = base.clone();
        let rot90 = EditParams {
            rotate_steps: 1,
            ..Default::default()
        };
        for _ in 0..4 {
            cur = apply_edits(&cur, &rot90);
        }
        assert_eq!(cur.dimensions(), base.dimensions());
        assert_eq!(cur.as_raw(), base.as_raw());

        let flip = EditParams {
            flip_h: true,
            flip_v: true,
            ..Default::default()
        };
        let f2 = apply_edits(&apply_edits(&base, &flip), &flip);
        assert_eq!(f2.as_raw(), base.as_raw());

        // 2. Extreme brightness/contrast + highlights/shadows + temperature
        let mut tone_src = RgbImage::new(2, 1);
        tone_src.put_pixel(0, 0, Rgb([20, 20, 20])); // shadow
        tone_src.put_pixel(1, 0, Rgb([230, 230, 230])); // highlight
        let warm_sh = apply_edits(
            &tone_src,
            &EditParams {
                shadows: 0.8,
                highlights: -0.8,
                temperature: 1.0,
                ..Default::default()
            },
        );
        assert!(warm_sh.get_pixel(0, 0).0[0] > 20); // shadow lifted
        assert!(warm_sh.get_pixel(1, 0).0[0] < 230); // highlight pulled down
        assert!(warm_sh.get_pixel(0, 0).0[0] > warm_sh.get_pixel(0, 0).0[2]); // warm R > B

        let extreme = apply_edits(
            &tone_src,
            &EditParams {
                brightness: 1.0,
                contrast: 1.0,
                ..Default::default()
            },
        );
        assert_eq!(extreme.get_pixel(1, 0).0, [255, 255, 255]);

        // 3. Multi-format (JPEG, PNG, WebP, TIFF) + large image (4000x3000) + fingerprint check
        let dir = tempfile::tempdir().unwrap();
        for ext in ["jpg", "png", "webp", "tiff"] {
            let p = dir.path().join(format!("fmt.{ext}"));
            RgbImage::from_pixel(16, 12, Rgb([40, 80, 120]))
                .save(&p)
                .unwrap();
            let fp = compute_source_fingerprint(&p).unwrap();
            assert!(validate_source_fingerprint(&p, &fp).is_ok());
            let out = export_edited_copy(
                &p,
                dir.path(),
                &EditParams {
                    saturation: 0.3,
                    ..Default::default()
                },
                90,
            )
            .unwrap();
            assert!(out.exists());
        }

        // Fingerprint mismatch when source file is replaced
        let target = dir.path().join("replace.png");
        RgbImage::from_pixel(8, 8, Rgb([1, 2, 3]))
            .save(&target)
            .unwrap();
        let fp_before = compute_source_fingerprint(&target).unwrap();
        RgbImage::from_pixel(8, 8, Rgb([200, 100, 50]))
            .save(&target)
            .unwrap();
        assert!(validate_source_fingerprint(&target, &fp_before).is_err());

        // Large image (4000x3000) preview & export
        let large_src = dir.path().join("large_4k.jpg");
        RgbImage::from_pixel(4000, 3000, Rgb([90, 110, 130]))
            .save(&large_src)
            .unwrap();
        let prev = render_edit_preview(
            &large_src,
            dir.path(),
            "large1",
            &EditParams {
                auto_contrast: true,
                ..Default::default()
            },
        )
        .unwrap();
        let (pw, ph) = image::image_dimensions(&prev).unwrap();
        assert!(pw <= 1400 && ph <= 1400);
    }
}
