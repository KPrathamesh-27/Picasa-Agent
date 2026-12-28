pub mod video;
pub use video::*;

use std::{fs, io::BufReader, path::Path, time::SystemTime};
#[derive(Debug, Clone)]
pub struct BasicMetadata {
    pub size_bytes: i64,
    pub created_at: Option<SystemTime>,
    pub modified_at: Option<SystemTime>,
    pub mime_type: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
}
#[derive(Debug, Clone, Default)]
pub struct ExifMetadata {
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub capture_at: Option<i64>,
    pub orientation: Option<i64>,
    pub gps_lat: Option<f64>,
    pub gps_lon: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub lens_model: Option<String>,
    pub focal_length_mm: Option<f64>,
    pub aperture_f: Option<f64>,
    pub shutter_speed: Option<String>,
    pub iso: Option<i64>,
}

fn parse_exif_datetime(raw: &str) -> Option<i64> {
    // Format: "YYYY:MM:DD HH:MM:SS"
    let clean = raw.trim().trim_matches('"');
    let mut parts = clean.split([':', ' ', '-', 'T']);
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    let hour: u32 = parts.next()?.parse().ok()?;
    let min: u32 = parts.next()?.parse().ok()?;
    let sec: u32 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days since 1970-01-01 (Howard Hinnant's civil-from-days inverse)
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + i64::from(hour) * 3_600 + i64::from(min) * 60 + i64::from(sec))
}

fn parse_gps_coord(field: &exif::Field, is_negative: bool) -> Option<f64> {
    let exif::Value::Rational(ref vals) = field.value else {
        return None;
    };
    if vals.len() < 3 {
        return None;
    }
    let deg = vals[0].to_f64();
    let min = vals[1].to_f64();
    let sec = vals[2].to_f64();
    let mut coord = deg + min / 60.0 + sec / 3600.0;
    if is_negative {
        coord = -coord;
    }
    if coord.is_finite() {
        Some(coord)
    } else {
        None
    }
}

pub fn extract_exif(path: &Path) -> ExifMetadata {
    let mut out = ExifMetadata::default();
    if let Ok((w, h)) = image::image_dimensions(path) {
        out.width = Some(i64::from(w));
        out.height = Some(i64::from(h));
    }
    let Ok(file) = fs::File::open(path) else {
        return out;
    };
    let mut reader = BufReader::new(file);
    let Ok(exif_data) = exif::Reader::new().read_from_container(&mut reader) else {
        return out;
    };
    if let Some(f) = exif_data.get_field(exif::Tag::Make, exif::In::PRIMARY) {
        let s = f
            .display_value()
            .to_string()
            .trim_matches('"')
            .trim()
            .to_owned();
        if !s.is_empty() {
            out.camera_make = Some(s);
        }
    }
    if let Some(f) = exif_data.get_field(exif::Tag::Model, exif::In::PRIMARY) {
        let s = f
            .display_value()
            .to_string()
            .trim_matches('"')
            .trim()
            .to_owned();
        if !s.is_empty() {
            out.camera_model = Some(s);
        }
    }
    if let Some(f) = exif_data
        .get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY)
        .or_else(|| exif_data.get_field(exif::Tag::DateTime, exif::In::PRIMARY))
    {
        out.capture_at = parse_exif_datetime(&f.display_value().to_string());
    }
    if let Some(f) = exif_data.get_field(exif::Tag::Orientation, exif::In::PRIMARY) {
        out.orientation = f.value.get_uint(0).map(i64::from);
    }
    let lat_neg = exif_data
        .get_field(exif::Tag::GPSLatitudeRef, exif::In::PRIMARY)
        .map(|f| f.display_value().to_string().contains('S'))
        .unwrap_or(false);
    let lon_neg = exif_data
        .get_field(exif::Tag::GPSLongitudeRef, exif::In::PRIMARY)
        .map(|f| f.display_value().to_string().contains('W'))
        .unwrap_or(false);
    if let Some(f) = exif_data.get_field(exif::Tag::GPSLatitude, exif::In::PRIMARY) {
        out.gps_lat = parse_gps_coord(f, lat_neg);
    }
    if let Some(f) = exif_data.get_field(exif::Tag::GPSLongitude, exif::In::PRIMARY) {
        out.gps_lon = parse_gps_coord(f, lon_neg);
    }
    if let Some(f) = exif_data.get_field(exif::Tag::LensModel, exif::In::PRIMARY) {
        let s = f
            .display_value()
            .to_string()
            .trim_matches('"')
            .trim()
            .to_owned();
        if !s.is_empty() {
            out.lens_model = Some(s);
        }
    }
    if let Some(f) = exif_data.get_field(exif::Tag::FocalLength, exif::In::PRIMARY) {
        if let exif::Value::Rational(ref vals) = f.value {
            if let Some(v) = vals
                .first()
                .map(|r| r.to_f64())
                .filter(|v| v.is_finite() && *v > 0.0)
            {
                out.focal_length_mm = Some((v * 10.0).round() / 10.0);
            }
        }
    }
    if let Some(f) = exif_data.get_field(exif::Tag::FNumber, exif::In::PRIMARY) {
        if let exif::Value::Rational(ref vals) = f.value {
            if let Some(v) = vals
                .first()
                .map(|r| r.to_f64())
                .filter(|v| v.is_finite() && *v > 0.0)
            {
                out.aperture_f = Some((v * 10.0).round() / 10.0);
            }
        }
    }
    if let Some(f) = exif_data.get_field(exif::Tag::ExposureTime, exif::In::PRIMARY) {
        let s = f.display_value().with_unit(f).to_string().trim().to_owned();
        if !s.is_empty() {
            out.shutter_speed = Some(s);
        }
    }
    if let Some(f) = exif_data.get_field(exif::Tag::PhotographicSensitivity, exif::In::PRIMARY) {
        if let Some(iso) = f.value.get_uint(0) {
            out.iso = Some(i64::from(iso));
        }
    }
    out
}
pub fn mime_for_path(path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "heic" | "heif" => "image/heif",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
    .to_owned()
}
pub fn extract(path: &Path) -> std::io::Result<BasicMetadata> {
    let f = fs::metadata(path)?;
    let mime = mime_for_path(path);
    let dims = image::image_dimensions(path)
        .ok()
        .map(|(w, h)| (i64::from(w), i64::from(h)));
    Ok(BasicMetadata {
        size_bytes: f.len() as i64,
        created_at: f.created().ok(),
        modified_at: f.modified().ok(),
        mime_type: mime,
        width: dims.map(|x| x.0),
        height: dims.map(|x| x.1),
    })
}

/// Hardware-accelerated Windows WIC scaled decode into `<= max_dim` RGB24.
#[cfg(windows)]
pub fn try_decode_wic_small(bytes: &[u8], max_dim: u32) -> Option<image::RgbImage> {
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
            (
                max_dim,
                ((u64::from(orig_h) * u64::from(max_dim)) / u64::from(orig_w)).max(1) as u32,
            )
        } else {
            (
                ((u64::from(orig_w) * u64::from(max_dim)) / u64::from(orig_h)).max(1) as u32,
                max_dim,
            )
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
        image::RgbImage::from_raw(nw, nh, pixels)
    }
}

#[cfg(not(windows))]
pub fn try_decode_wic_small(_bytes: &[u8], _max_dim: u32) -> Option<image::RgbImage> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_dimensions_and_mime_for_png() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.png");
        image::RgbImage::new(32, 16).save(&path).unwrap();
        let meta = extract(&path).unwrap();
        assert_eq!(meta.mime_type, "image/png");
        assert_eq!(meta.width, Some(32));
        assert_eq!(meta.height, Some(16));
        assert!(meta.size_bytes > 0);
    }

    #[test]
    fn parses_exif_datetime_string() {
        assert_eq!(
            parse_exif_datetime("2025:06:15 12:30:00"),
            Some(1_749_990_600)
        );
        assert_eq!(parse_exif_datetime("invalid"), None);
    }
}
