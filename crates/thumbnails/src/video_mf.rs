use std::path::Path;

/// Extract a single decoded RGB8 frame from a video using Windows Media Foundation.
/// Returns `(rgb_image, source_width, source_height)` or `None` if MF cannot decode the codec.
#[cfg(windows)]
pub fn extract_video_frame_mf(path: &Path) -> Option<(image::RgbImage, u32, u32)> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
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
        if MFCreateAttributes(&mut attrs, 2).is_ok() {
            if let Some(ref a) = attrs {
                let _ = a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
                let _ = a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);
            }
        }
        let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), attrs.as_ref()).ok()?;

        // Configure output to uncompressed RGB32 (BGRX)
        let out_type = MFCreateMediaType().ok()?;
        out_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .ok()?;
        out_type
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
            .ok()?;
        reader
            .SetCurrentMediaType(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                None,
                &out_type,
            )
            .ok()?;

        let current_type = reader
            .GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)
            .ok()?;
        let packed_size = current_type.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
        let width = (packed_size >> 32) as u32;
        let height = (packed_size & 0xFFFF_FFFF) as u32;
        if width == 0 || height == 0 {
            return None;
        }

        // Helper to read the first valid decoded video sample
        let read_first_sample = |max_reads: usize| -> Option<IMFSample> {
            for _ in 0..max_reads {
                let mut flags = 0u32;
                let mut sample = None;
                if reader
                    .ReadSample(
                        MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                        0,
                        None,
                        Some(&mut flags),
                        None,
                        Some(&mut sample),
                    )
                    .is_err()
                {
                    break;
                }
                if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    break;
                }
                if let Some(s) = sample {
                    return Some(s);
                }
            }
            None
        };

        // Seek to ~10% of duration (capped at 1s..10s) to avoid black intro frames
        let mut seeked = false;
        if let Ok(prop) =
            reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
        {
            let dur_100ns = prop.Anonymous.Anonymous.Anonymous.uhVal;
            if dur_100ns > 10_000_000 {
                let target = (dur_100ns / 10).min(100_000_000) as i64;
                let mut seek_pos = PROPVARIANT::default();
                (*seek_pos.Anonymous.Anonymous).vt = windows::Win32::System::Variant::VT_I8;
                (*seek_pos.Anonymous.Anonymous).Anonymous.hVal = target;
                seeked = reader
                    .SetCurrentPosition(&windows::core::GUID::zeroed(), &seek_pos)
                    .is_ok();
            }
        }

        let mut sample_opt = read_first_sample(8);
        if sample_opt.is_none() && seeked {
            // Fallback to frame 0 for unusual GOPs or truncated tails
            let mut zero_pos = PROPVARIANT::default();
            (*zero_pos.Anonymous.Anonymous).vt = windows::Win32::System::Variant::VT_I8;
            (*zero_pos.Anonymous.Anonymous).Anonymous.hVal = 0;
            if reader
                .SetCurrentPosition(&windows::core::GUID::zeroed(), &zero_pos)
                .is_ok()
            {
                sample_opt = read_first_sample(12);
            }
        }
        let sample = sample_opt?;
        let buffer = sample.ConvertToContiguousBuffer().ok()?;

        let mut data_ptr: *mut u8 = std::ptr::null_mut();
        let mut cur_len = 0u32;
        buffer.Lock(&mut data_ptr, None, Some(&mut cur_len)).ok()?;

        let expected_min = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        let rgb_res = if !data_ptr.is_null() && (cur_len as usize) >= expected_min {
            let stride = cur_len as usize / height as usize;
            let slice = std::slice::from_raw_parts(data_ptr, cur_len as usize);
            let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
            for y in 0..height as usize {
                let row = &slice[y * stride..y * stride + (width as usize) * 4];
                for px in row.chunks_exact(4) {
                    // MFVideoFormat_RGB32 is BGRX in memory
                    rgb.push(px[2]);
                    rgb.push(px[1]);
                    rgb.push(px[0]);
                }
            }
            image::RgbImage::from_raw(width, height, rgb).map(|img| (img, width, height))
        } else {
            None
        };

        let _ = buffer.Unlock();
        rgb_res
    }
}

#[cfg(not(windows))]
pub fn extract_video_frame_mf(_path: &Path) -> Option<(image::RgbImage, u32, u32)> {
    None
}
