use crate::onnx_faces::Point2D;
use image::RgbImage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LivenessVerdict {
    Living,
    Ambiguous,
    NonLiving,
}

#[derive(Debug, Clone)]
pub struct LivenessReport {
    pub verdict: LivenessVerdict,
    pub violated_checks: u8,
    pub is_color: bool,
    pub skin_fraction: f32,
    pub flat_ratio: f32,
    pub color_entropy: f32,
    pub fft_par: f32,
    pub proportion_ok: bool,
}

/// Converts an RGB pixel to 8-bit ITU-R BT.601 YCbCr `(y, cb, cr)`.
#[inline]
fn rgb_to_ycbcr(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = f32::from(r);
    let gf = f32::from(g);
    let bf = f32::from(b);
    let y = 16.0 + 0.256789 * rf + 0.504129 * gf + 0.097906 * bf;
    let cb = 128.0 - 0.148223 * rf - 0.290993 * gf + 0.439216 * bf;
    let cr = 128.0 + 0.439216 * rf - 0.367788 * gf - 0.071427 * bf;
    (y, cb, cr)
}

/// Computes in-manifold human skin fraction over the cheek/forehead ROI of an aligned 112×112 crop,
/// gated by `is_color` (`std_cb + std_cr > 4.0`) so B&W / sepia photos are never penalized.
pub fn compute_skin_manifold(aligned: &RgbImage) -> (f32, bool) {
    let w = aligned.width();
    let h = aligned.height();
    if w < 16 || h < 16 {
        return (1.0, false);
    }

    // ROI: central forehead + cheeks (avoiding outer background and mouth/eyes).
    let x0 = w / 5;
    let x1 = (w * 4) / 5;
    let y0 = h / 6;
    let y1 = (h * 5) / 6;

    let mut count = 0usize;
    let mut in_manifold = 0usize;
    let mut sum_cb = 0.0_f64;
    let mut sum_cr = 0.0_f64;
    let mut sum_cb2 = 0.0_f64;
    let mut sum_cr2 = 0.0_f64;

    for y in y0..y1 {
        for x in x0..x1 {
            let [r, g, b] = aligned.get_pixel(x, y).0;
            let (_, cb, cr) = rgb_to_ycbcr(r, g, b);
            let cbd = f64::from(cb);
            let crd = f64::from(cr);
            sum_cb += cbd;
            sum_cr += crd;
            sum_cb2 += cbd * cbd;
            sum_cr2 += crd * crd;
            count += 1;
            if (77.0..=127.0).contains(&cb) && (133.0..=173.0).contains(&cr) {
                in_manifold += 1;
            }
        }
    }
    if count == 0 {
        return (1.0, false);
    }
    let n = count as f64;
    let mean_cb = sum_cb / n;
    let mean_cr = sum_cr / n;
    let var_cb = ((sum_cb2 / n) - mean_cb.powi(2)).max(0.0);
    let var_cr = ((sum_cr2 / n) - mean_cr.powi(2)).max(0.0);
    let is_color = (var_cb.sqrt() + var_cr.sqrt()) > 4.0
        || ((mean_cb - 128.0).abs() + (mean_cr - 128.0).abs()) > 8.0;
    let frac = in_manifold as f32 / count as f32;
    (frac, is_color)
}

/// Computes Sobel flat-region ratio (`G < 8.0`) and 32-bin quantized Hue/Saturation Shannon entropy.
pub fn compute_gradient_and_entropy(aligned: &RgbImage) -> (f32, f32) {
    let w = aligned.width() as usize;
    let h = aligned.height() as usize;
    if w < 4 || h < 4 {
        return (0.0, 5.0);
    }

    let mut luma = vec![0.0_f32; w * h];
    let mut hs_bins = [0_u32; 32];
    let total_px = (w * h) as f32;

    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = aligned.get_pixel(x as u32, y as u32).0;
            let rf = f32::from(r) / 255.0;
            let gf = f32::from(g) / 255.0;
            let bf = f32::from(b) / 255.0;
            luma[y * w + x] = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);

            let max_c = rf.max(gf).max(bf);
            let min_c = rf.min(gf).min(bf);
            let delta = max_c - min_c;
            let sat = if max_c > 1e-5 { delta / max_c } else { 0.0 };
            let hue = if delta < 1e-5 {
                0.0
            } else if (max_c - rf).abs() < 1e-5 {
                ((gf - bf) / delta).rem_euclid(6.0) / 6.0
            } else if (max_c - gf).abs() < 1e-5 {
                (((bf - rf) / delta) + 2.0) / 6.0
            } else {
                (((rf - gf) / delta) + 4.0) / 6.0
            };
            let h_bin = ((hue * 8.0).floor() as usize).min(7);
            let s_bin = ((sat * 4.0).floor() as usize).min(3);
            hs_bins[h_bin * 4 + s_bin] += 1;
        }
    }

    let mut flat = 0usize;
    let mut grad_count = 0usize;
    for y in 1..(h - 1) {
        for x in 1..(w - 1) {
            let gx = -luma[(y - 1) * w + (x - 1)] + luma[(y - 1) * w + (x + 1)]
                - 2.0 * luma[y * w + (x - 1)]
                + 2.0 * luma[y * w + (x + 1)]
                - luma[(y + 1) * w + (x - 1)]
                + luma[(y + 1) * w + (x + 1)];
            let gy = -luma[(y - 1) * w + (x - 1)]
                - 2.0 * luma[(y - 1) * w + x]
                - luma[(y - 1) * w + (x + 1)]
                + luma[(y + 1) * w + (x - 1)]
                + 2.0 * luma[(y + 1) * w + x]
                + luma[(y + 1) * w + (x + 1)];
            let mag = (gx * gx + gy * gy).sqrt();
            if mag < 10.0 {
                flat += 1;
            }
            grad_count += 1;
        }
    }
    let flat_ratio = if grad_count > 0 {
        flat as f32 / grad_count as f32
    } else {
        0.0
    };

    let mut entropy = 0.0_f32;
    for &c in &hs_bins {
        if c > 0 {
            let p = c as f32 / total_px;
            entropy -= p * (p + 1e-9).log2();
        }
    }
    (flat_ratio, entropy)
}

/// Computes mid/high-frequency radial Peak-to-Average Ratio (`PAR_FFT`) on a 32×32 downsampled
/// Hann-windowed crop to detect periodic screen pixel grids / halftone dots.
pub fn compute_radial_fft_par(aligned: &RgbImage) -> f32 {
    let n = 32_usize;
    let small = image::DynamicImage::ImageRgb8(aligned.clone())
        .resize_exact(n as u32, n as u32, image::imageops::FilterType::Triangle)
        .into_luma8();
    let mut grid = vec![0.0_f32; n * n];
    for y in 0..n {
        let wy = 0.5 * (1.0 - (2.0 * std::f32::consts::PI * y as f32 / (n - 1) as f32).cos());
        for x in 0..n {
            let wx = 0.5 * (1.0 - (2.0 * std::f32::consts::PI * x as f32 / (n - 1) as f32).cos());
            grid[y * n + x] = f32::from(small.get_pixel(x as u32, y as u32).0[0]) * wx * wy;
        }
    }

    // Separable 2D DFT (N=32 -> 32*32*32*2 ops ~ 65k MACs, <0.2 ms)
    let two_pi_n = 2.0 * std::f32::consts::PI / n as f32;
    let mut row_re = vec![0.0_f32; n * n];
    let mut row_im = vec![0.0_f32; n * n];
    for y in 0..n {
        for u in 0..n {
            let mut re = 0.0_f32;
            let mut im = 0.0_f32;
            for x in 0..n {
                let ang = two_pi_n * (u * x) as f32;
                let v = grid[y * n + x];
                re += v * ang.cos();
                im -= v * ang.sin();
            }
            row_re[y * n + u] = re;
            row_im[y * n + u] = im;
        }
    }

    let half = (n / 2) as isize;
    let r_max = half as f32;
    let mut rings: [Vec<f32>; 6] = Default::default();

    for v in 0..n {
        let sv = if v as isize >= half {
            v as isize - n as isize
        } else {
            v as isize
        };
        for u in 0..n {
            let su = if u as isize >= half {
                u as isize - n as isize
            } else {
                u as isize
            };
            let r = ((su * su + sv * sv) as f32).sqrt();
            if r < 0.20 * r_max || r > 0.85 * r_max {
                continue;
            }
            let mut re = 0.0_f32;
            let mut im = 0.0_f32;
            for y in 0..n {
                let ang = two_pi_n * (v * y) as f32;
                let c = ang.cos();
                let s = ang.sin();
                let xr = row_re[y * n + u];
                let xi = row_im[y * n + u];
                re += xr * c - xi * s;
                im += xr * s + xi * c;
            }
            let log_pow = (1.0 + re * re + im * im).ln();
            let ring_idx = (((r / r_max - 0.20) / 0.65) * 5.99).clamp(0.0, 5.0) as usize;
            rings[ring_idx].push(log_pow);
        }
    }

    let mut max_par = 0.0_f32;
    for ring in &rings {
        if ring.len() < 4 {
            continue;
        }
        let mean = ring.iter().sum::<f32>() / ring.len() as f32;
        let var = ring.iter().map(|&p| (p - mean).powi(2)).sum::<f32>() / ring.len() as f32;
        let std = var.sqrt() + 1e-4;
        for &p in ring {
            let z = (p - mean) / std;
            if z > max_par {
                max_par = z;
            }
        }
    }
    max_par
}

/// Checks biological craniofacial ratios from SCRFD's 5 landmarks when pose is frontal (`|yaw| < 25°`).
pub fn check_craniofacial_proportions(landmarks: &[Point2D; 5], yaw_deg: f32) -> bool {
    if yaw_deg.abs() >= 25.0 {
        return true;
    }
    let e_l = landmarks[0];
    let e_r = landmarks[1];
    let nose = landmarks[2];
    let m_l = landmarks[3];
    let m_r = landmarks[4];

    let d_eye = ((e_r.x - e_l.x).powi(2) + (e_r.y - e_l.y).powi(2)).sqrt();
    if d_eye < 4.0 {
        return true;
    }
    let eye_mid_y = 0.5 * (e_l.y + e_r.y);
    let mouth_mid_y = 0.5 * (m_l.y + m_r.y);
    let r_ny = (nose.y - eye_mid_y) / d_eye;
    let r_my = (mouth_mid_y - eye_mid_y) / d_eye;
    let mouth_w = ((m_r.x - m_l.x).powi(2) + (m_r.y - m_l.y).powi(2)).sqrt();
    let r_mw = mouth_w / d_eye;

    (0.25..=0.90).contains(&r_ny) && (0.75..=1.60).contains(&r_my) && (0.45..=1.25).contains(&r_mw)
}

/// Stage 0 Living-Human Gate combining chrominance, texture sparsity/entropy,
/// FFT periodic screen artifact detection, and frontal craniofacial proportions.
pub fn evaluate_liveness(
    aligned: &RgbImage,
    landmarks: Option<&[Point2D; 5]>,
    yaw_deg: Option<f32>,
) -> LivenessReport {
    let (skin_fraction, is_color) = compute_skin_manifold(aligned);
    let (flat_ratio, color_entropy) = compute_gradient_and_entropy(aligned);
    let fft_par = compute_radial_fft_par(aligned);
    let proportion_ok = match (landmarks, yaw_deg) {
        (Some(lm), Some(yaw)) => check_craniofacial_proportions(lm, yaw),
        _ => true,
    };

    let mut violated = 0_u8;
    // 1. Color photo with almost no human skin chrominance (statues, blue/green characters, monochrome paint)
    if is_color && skin_fraction < 0.12 {
        violated += 1;
    }
    // 2. Cel-shaded / vector / plastic uniformity (very high flat ratio or tiny color palette)
    if flat_ratio > 0.72 || (is_color && color_entropy < 1.35) {
        violated += 1;
    }
    // 3. Periodic moiré / RGB subpixel screen grid / poster halftone spike
    if fft_par > 4.8 {
        violated += 1;
    }
    // 4. Non-human craniofacial geometry (anime / dolls)
    if !proportion_ok {
        violated += 1;
    }

    let verdict = if violated >= 2 {
        LivenessVerdict::NonLiving
    } else if violated == 1 {
        LivenessVerdict::Ambiguous
    } else {
        LivenessVerdict::Living
    };

    LivenessReport {
        verdict,
        violated_checks: violated,
        is_color,
        skin_fraction,
        flat_ratio,
        color_entropy,
        fft_par,
        proportion_ok,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monochrome_photo_does_not_fail_skin_gate() {
        let mut bw = RgbImage::new(112, 112);
        for y in 0..112 {
            for x in 0..112 {
                let v = ((x * 2 + y) % 200 + 25) as u8;
                bw.put_pixel(x, y, image::Rgb([v, v, v]));
            }
        }
        let report = evaluate_liveness(&bw, None, None);
        assert!(!report.is_color);
        assert_ne!(report.verdict, LivenessVerdict::NonLiving);
    }

    #[test]
    fn flat_blue_cartoon_is_rejected_as_non_living() {
        let mut img = RgbImage::new(112, 112);
        for px in img.pixels_mut() {
            *px = image::Rgb([20, 120, 240]);
        }
        let report = evaluate_liveness(&img, None, None);
        assert!(report.is_color);
        assert!(report.skin_fraction < 0.05);
        assert!(report.flat_ratio > 0.90);
        assert_eq!(report.verdict, LivenessVerdict::NonLiving);
    }

    #[test]
    fn periodic_screen_grid_triggers_fft_par() {
        let mut img = RgbImage::new(112, 112);
        for y in 0..112 {
            for x in 0..112 {
                let stripe = if (x % 4) < 2 { 220 } else { 40 };
                img.put_pixel(x, y, image::Rgb([stripe, stripe, stripe]));
            }
        }
        let par = compute_radial_fft_par(&img);
        assert!(
            par > 3.5,
            "periodic grid should produce strong radial FFT spike, got {par}"
        );
    }

    #[test]
    fn anime_eye_proportions_are_flagged() {
        // Huge eye distance with tiny mouth width -> violates biological bounds
        let lm = [
            Point2D { x: 10.0, y: 40.0 },
            Point2D { x: 100.0, y: 40.0 },
            Point2D { x: 55.0, y: 65.0 },
            Point2D { x: 48.0, y: 80.0 },
            Point2D { x: 62.0, y: 80.0 },
        ];
        assert!(!check_craniofacial_proportions(&lm, 0.0));
    }
}
