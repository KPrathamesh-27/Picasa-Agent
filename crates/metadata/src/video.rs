use std::path::Path;

#[derive(Debug, Clone, Default)]
pub struct VideoMetadata {
    pub duration_ms: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub fps: Option<f64>,
    pub capture_at: Option<i64>,
    pub gps_lat: Option<f64>,
    pub gps_lon: Option<f64>,
}

/// Extract video metadata using Windows Media Foundation (with optional ffprobe fallback).
/// Never fabricates unknown values: unsupported/missing fields remain `None`.
pub fn extract_video_metadata(path: &Path) -> VideoMetadata {
    let mut out = VideoMetadata::default();

    #[cfg(windows)]
    {
        if let Some(mf) = extract_via_media_foundation(path) {
            out = mf;
        }
    }

    if out.duration_ms.is_none() || out.video_codec.is_none() || out.capture_at.is_none() {
        if let Some(fp) = extract_via_ffprobe(path) {
            if out.duration_ms.is_none() {
                out.duration_ms = fp.duration_ms;
            }
            if out.width.is_none() {
                out.width = fp.width;
            }
            if out.height.is_none() {
                out.height = fp.height;
            }
            if out.video_codec.is_none() {
                out.video_codec = fp.video_codec;
            }
            if out.audio_codec.is_none() {
                out.audio_codec = fp.audio_codec;
            }
            if out.fps.is_none() {
                out.fps = fp.fps;
            }
            if out.capture_at.is_none() {
                out.capture_at = fp.capture_at;
            }
            if out.gps_lat.is_none() {
                out.gps_lat = fp.gps_lat;
            }
            if out.gps_lon.is_none() {
                out.gps_lon = fp.gps_lon;
            }
        }
    }

    out
}

#[cfg(windows)]
fn mf_video_codec_name(guid: &windows::core::GUID) -> Option<String> {
    use windows::Win32::Media::MediaFoundation::*;
    if *guid == MFVideoFormat_H264 || *guid == MFVideoFormat_H264_ES {
        Some("H.264".to_owned())
    } else if *guid == MFVideoFormat_HEVC || *guid == MFVideoFormat_HEVC_ES {
        Some("HEVC".to_owned())
    } else if *guid == MFVideoFormat_AV1 {
        Some("AV1".to_owned())
    } else if *guid == MFVideoFormat_VP90 {
        Some("VP9".to_owned())
    } else if *guid == MFVideoFormat_VP80 {
        Some("VP8".to_owned())
    } else if *guid == MFVideoFormat_MJPG {
        Some("MJPEG".to_owned())
    } else if *guid == MFVideoFormat_MP4V {
        Some("MPEG-4".to_owned())
    } else if *guid == MFVideoFormat_WMV3 {
        Some("WMV3".to_owned())
    } else if *guid == MFVideoFormat_WVC1 {
        Some("VC-1".to_owned())
    } else {
        None
    }
}

#[cfg(windows)]
fn mf_audio_codec_name(guid: &windows::core::GUID) -> Option<String> {
    use windows::Win32::Media::MediaFoundation::*;
    if *guid == MFAudioFormat_AAC {
        Some("AAC".to_owned())
    } else if *guid == MFAudioFormat_MP3 {
        Some("MP3".to_owned())
    } else if *guid == MFAudioFormat_Opus {
        Some("Opus".to_owned())
    } else if *guid == MFAudioFormat_FLAC {
        Some("FLAC".to_owned())
    } else if *guid == MFAudioFormat_PCM || *guid == MFAudioFormat_Float {
        Some("PCM".to_owned())
    } else if *guid == MFAudioFormat_Dolby_AC3 {
        Some("AC-3".to_owned())
    } else {
        None
    }
}

#[cfg(windows)]
fn extract_via_media_foundation(path: &Path) -> Option<VideoMetadata> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    thread_local! {
        static MF_INIT: bool = unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok()
        };
    }

    if !MF_INIT.with(|ok| *ok) {
        return None;
    }

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut attrs = None;
        if MFCreateAttributes(&mut attrs, 1).is_ok() {
            if let Some(ref a) = attrs {
                let _ = a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
            }
        }
        let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), attrs.as_ref()).ok()?;
        let mut meta = VideoMetadata::default();

        // Duration in 100-ns units
        if let Ok(prop) =
            reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
        {
            let dur_100ns = prop.Anonymous.Anonymous.Anonymous.uhVal;
            if dur_100ns > 0 {
                meta.duration_ms = Some((dur_100ns / 10_000) as i64);
            }
        }

        // Video stream attributes
        if let Ok(vtype) =
            reader.GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, 0)
        {
            if let Ok(packed_size) = vtype.GetUINT64(&MF_MT_FRAME_SIZE) {
                let w = (packed_size >> 32) as i64;
                let h = (packed_size & 0xFFFF_FFFF) as i64;
                if w > 0 && h > 0 {
                    meta.width = Some(w);
                    meta.height = Some(h);
                }
            }
            if let Ok(packed_fps) = vtype.GetUINT64(&MF_MT_FRAME_RATE) {
                let num = (packed_fps >> 32) as f64;
                let den = (packed_fps & 0xFFFF_FFFF) as f64;
                if num > 0.0 && den > 0.0 {
                    let fps = (num / den * 100.0).round() / 100.0;
                    if fps.is_finite() && fps > 0.0 && fps < 1000.0 {
                        meta.fps = Some(fps);
                    }
                }
            }
            if let Ok(subtype) = vtype.GetGUID(&MF_MT_SUBTYPE) {
                meta.video_codec = mf_video_codec_name(&subtype);
            }
        }

        // Audio stream attributes
        if let Ok(atype) =
            reader.GetNativeMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32, 0)
        {
            if let Ok(subtype) = atype.GetGUID(&MF_MT_SUBTYPE) {
                meta.audio_codec = mf_audio_codec_name(&subtype);
            }
        }

        Some(meta)
    }
}

static FFPROBE_AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

pub fn is_ffprobe_available() -> bool {
    *FFPROBE_AVAILABLE.get_or_init(|| {
        let mut cmd = std::process::Command::new("ffprobe");
        cmd.arg("-version");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd.output().map(|o| o.status.success()).unwrap_or(false)
    })
}

fn parse_iso6709_location(raw: &str) -> Option<(f64, f64)> {
    // Example: "+19.0760+072.8777/" or "+37.7749-122.4194+010.00/"
    let s = raw.trim().trim_end_matches('/');
    let mut split_idx = None;
    for (i, ch) in s.char_indices().skip(1) {
        if ch == '+' || ch == '-' {
            split_idx = Some(i);
            break;
        }
    }
    let idx = split_idx?;
    let lat: f64 = s[..idx].parse().ok()?;
    let rest = &s[idx..];
    let end_lon = rest[1..]
        .find(['+', '-'])
        .map(|p| p + 1)
        .unwrap_or(rest.len());
    let lon: f64 = rest[..end_lon].parse().ok()?;
    if lat.is_finite()
        && lon.is_finite()
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lon)
    {
        Some((lat, lon))
    } else {
        None
    }
}

fn extract_via_ffprobe(path: &Path) -> Option<VideoMetadata> {
    if !is_ffprobe_available() {
        return None;
    }
    let mut cmd = std::process::Command::new("ffprobe");
    cmd.args([
        "-v",
        "quiet",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ])
    .arg(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    // Lightweight key-value extraction without adding serde_json to metadata crate
    let mut meta = VideoMetadata::default();
    if let Some(dur) = extract_json_str(&text, "\"duration\"")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d > 0.0)
    {
        meta.duration_ms = Some((dur * 1000.0).round() as i64);
    }
    if let Some(loc) = extract_json_str(&text, "\"location\"") {
        if let Some((lat, lon)) = parse_iso6709_location(&loc) {
            meta.gps_lat = Some(lat);
            meta.gps_lon = Some(lon);
        }
    }
    if let Some(ct) = extract_json_str(&text, "\"creation_time\"") {
        meta.capture_at = super::parse_exif_datetime(&ct);
    }
    Some(meta)
}

fn extract_json_str(haystack: &str, key: &str) -> Option<String> {
    let pos = haystack.find(key)?;
    let after_key = &haystack[pos + key.len()..];
    let colon = after_key.find(':')?;
    let after_colon = after_key[colon + 1..].trim_start();
    if !after_colon.starts_with('"') {
        return None;
    }
    let inner = &after_colon[1..];
    let end = inner.find('"')?;
    Some(inner[..end].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_iso6709_coordinates() {
        let (lat, lon) = parse_iso6709_location("+19.0760+072.8777/").unwrap();
        assert!((lat - 19.0760).abs() < 1e-4);
        assert!((lon - 72.8777).abs() < 1e-4);
        assert!(parse_iso6709_location("not-a-coord").is_none());
    }

    #[test]
    fn missing_video_file_returns_empty_metadata_without_fabricating() {
        let meta = extract_video_metadata(Path::new("nonexistent_video_12345.mp4"));
        assert!(meta.duration_ms.is_none());
        assert!(meta.video_codec.is_none());
        assert!(meta.fps.is_none());
    }
}
