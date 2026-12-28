use std::{path::Path, process::Command, time::Instant};

fn gen_fixture(args: &[&str], out: &Path) -> bool {
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .arg(out)
        .status();
    matches!(status, Ok(s) if s.success())
}

fn main() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = dir.path().join("cache");
    std::fs::create_dir_all(&cache).unwrap();

    let fixtures: Vec<(&str, Vec<&str>, &str)> = vec![
        (
            "1080p_h264_aac",
            vec![
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=3:size=1920x1080:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=3",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ],
            "sample_1080p.mp4",
        ),
        (
            "4k_h264",
            vec![
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=3840x2160:rate=24",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-preset",
                "ultrafast",
            ],
            "sample_4k.mp4",
        ),
        (
            "long_gop_h264",
            vec![
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=4:size=1280x720:rate=30",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-g",
                "300",
            ],
            "sample_long_gop.mp4",
        ),
        (
            "short_sub1s",
            vec![
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=0.4:size=640x480:rate=25",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ],
            "sample_short.mp4",
        ),
        (
            "webm_vp9_opus",
            vec![
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=640x360:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "libvpx-vp9",
                "-b:v",
                "400k",
                "-c:a",
                "libopus",
            ],
            "sample.webm",
        ),
    ];

    for (label, args, name) in &fixtures {
        let p = dir.path().join(name);
        if !gen_fixture(args, &p) {
            println!("[SKIP] {label}: ffmpeg fixture generation failed");
            continue;
        }
        let t0 = Instant::now();
        let meta = photoagent_metadata::extract_video_metadata(&p);
        let meta_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = Instant::now();
        let mf_res = photoagent_thumbnails::video_mf::extract_video_frame_mf(&p);
        let mf_ms = t1.elapsed().as_secs_f64() * 1000.0;

        let t2 = Instant::now();
        let thumb_res = photoagent_thumbnails::generate_video(&p, &cache, label, 1);
        let thumb_ms = t2.elapsed().as_secs_f64() * 1000.0;

        println!(
            "[{label}] meta={meta_ms:.1}ms dur={:?}ms dims={:?}x{:?} vcodec={:?} acodec={:?} fps={:?} | mf_frame={} ({mf_ms:.1}ms) | generate_video={} ({thumb_ms:.1}ms)",
            meta.duration_ms,
            meta.width,
            meta.height,
            meta.video_codec,
            meta.audio_codec,
            meta.fps,
            mf_res.is_some(),
            thumb_res.is_ok(),
        );
    }

    // Corrupt/truncated file check
    let corrupt = dir.path().join("corrupt.mp4");
    std::fs::write(&corrupt, b"ftypisom\x00\x00\x00\x01corrupt_garbage_data").unwrap();
    let c_meta = photoagent_metadata::extract_video_metadata(&corrupt);
    let c_thumb = photoagent_thumbnails::generate_video(&corrupt, &cache, "corrupt", 1);
    println!(
        "[corrupt_mp4] meta_none={} thumb_err={}",
        c_meta.duration_ms.is_none() && c_meta.video_codec.is_none(),
        c_thumb.is_err()
    );
}
