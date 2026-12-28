use image::{Rgb, RgbImage};
use photoagent_catalogue::{Catalogue, MediaQuery};
use photoagent_filesystem::{import_from_folder, sha256_file};
use photoagent_intelligence::{
    clip_tagger::{clip_models_present, encode_clip_query_text, ClipTagger},
    gpu_pipeline::{PowerProfile, VramBudget},
};
use photoagent_scanner::ScannedMedia;
use photoagent_thumbnails::{
    export_html_gallery, prepare_share_export, render_collage, CollageLayout, CollageOptions,
    CollagePaper, HtmlGalleryItem,
};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};
use uuid::Uuid;

/// Build a minimal JPEG with EXIF Orientation=6 (90 deg CW) on a 40x20 landscape raster
/// so after EXIF orientation it becomes 20x40 portrait.
fn write_exif_rotated_jpeg(path: &Path) {
    let mut img = RgbImage::new(40, 20);
    for y in 0..20 {
        for x in 0..40 {
            let color = if x < 20 { [220, 40, 40] } else { [40, 90, 220] };
            img.put_pixel(x, y, Rgb(color));
        }
    }
    let mut jpg = Vec::new();
    {
        let mut cur = std::io::Cursor::new(&mut jpg);
        img.write_to(&mut cur, image::ImageFormat::Jpeg).unwrap();
    }
    // Insert APP1 EXIF header (Orientation = 6) right after SOI (FF D8)
    let app1: [u8; 34] = [
        0xFF, 0xE1, 0x00, 0x20, b'E', b'x', b'i', b'f', 0x00, 0x00, b'I', b'I', 0x2A, 0x00, 0x08,
        0x00, 0x00, 0x00, 0x01, 0x00, 0x12, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x06, 0x00,
        0x00, 0x00, 0x00, 0x00,
    ];
    let mut out = Vec::with_capacity(jpg.len() + app1.len());
    out.extend_from_slice(&jpg[..2]);
    out.extend_from_slice(&app1);
    out.extend_from_slice(&jpg[2..]);
    fs::write(path, out).unwrap();
}

fn current_rss_mb() -> f64 {
    #[cfg(windows)]
    {
        use std::process::Command;
        let pid = std::process::id();
        if let Ok(out) = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!("(Get-Process -Id {pid}).WorkingSet64 / 1MB"),
            ])
            .output()
        {
            let s = String::from_utf8_lossy(&out.stdout)
                .trim()
                .replace(',', ".");
            if let Ok(v) = s.parse::<f64>() {
                return v;
            }
        }
    }
    0.0
}

fn main() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("acceptance_lib");
    fs::create_dir_all(&root).unwrap();

    // ---------------- G: Creative Export ----------------
    let mut src_imgs = Vec::new();
    let exif_jpg = root.join("exif_orient6.jpg");
    write_exif_rotated_jpeg(&exif_jpg);
    src_imgs.push(exif_jpg.clone());

    for (i, rgb) in [
        (30, 160, 220),
        (240, 180, 40),
        (40, 180, 70),
        (180, 60, 180),
    ]
    .into_iter()
    .enumerate()
    {
        let p = root.join(format!("sample_{i}.jpg"));
        RgbImage::from_pixel(320, 240, Rgb([rgb.0, rgb.1, rgb.2]))
            .save(&p)
            .unwrap();
        src_imgs.push(p);
    }

    let orig_exif_sha = sha256_file(&exif_jpg).unwrap();
    let g_out = dir.path().join("collages");
    for layout in [
        CollageLayout::Grid,
        CollageLayout::Mosaic,
        CollageLayout::Pile,
    ] {
        for paper in [
            CollagePaper::Letter,
            CollagePaper::A4,
            CollagePaper::Square,
            CollagePaper::Wide16x9,
        ] {
            let t0 = Instant::now();
            let opts = CollageOptions {
                layout,
                paper,
                ..Default::default()
            };
            let out_p = render_collage(&src_imgs, &g_out, "acc_collage", "jpg", &opts).unwrap();
            let dims = image::image_dimensions(&out_p).unwrap();
            println!(
                "[G-Collage] layout={layout:?} paper={paper:?} dims={}x{} file={} time={:.1}ms",
                dims.0,
                dims.1,
                out_p.file_name().unwrap().to_string_lossy(),
                t0.elapsed().as_secs_f64() * 1000.0
            );
        }
    }

    // Export standalone HTML gallery, verify offline relative links & move resilience
    let gal_dir = dir.path().join("html_gallery");
    let gal_items: Vec<HtmlGalleryItem> = src_imgs
        .iter()
        .map(|p| HtmlGalleryItem {
            path: p.clone(),
            caption: p.file_name().unwrap().to_string_lossy().into_owned(),
        })
        .collect();
    let t_gal = Instant::now();
    let gal_res = export_html_gallery(
        &gal_items,
        &gal_dir,
        "Offline Test",
        1600,
        || true,
        |_, _| {},
    )
    .unwrap();
    println!(
        "[G-HTML] exported={} time={:.1}ms cancelled={}",
        gal_res.exported_count,
        t_gal.elapsed().as_secs_f64() * 1000.0,
        gal_res.cancelled
    );
    let moved_gal = dir.path().join("html_gallery_moved");
    fs::rename(&gal_dir, &moved_gal).unwrap();
    let html_body = fs::read_to_string(moved_gal.join("index.html")).unwrap();
    assert!(!html_body.contains("http://") && !html_body.contains("https://"));
    assert!(moved_gal.join("media/photo_0001.jpg").exists());
    assert!(moved_gal.join("thumbs/photo_0001.jpg").exists());
    assert_eq!(
        sha256_file(&exif_jpg).unwrap(),
        orig_exif_sha,
        "original media modified!"
    );

    // ---------------- H: Import & Share Export ----------------
    let import_src = dir.path().join("import_source");
    let import_dst = dir.path().join("import_dest");
    fs::create_dir_all(&import_src).unwrap();
    for (i, p) in src_imgs.iter().enumerate() {
        fs::copy(p, import_src.join(format!("cam_{i}.jpg"))).unwrap();
    }
    // Add duplicate + video stub
    fs::copy(&src_imgs[0], import_src.join("cam_dup.jpg")).unwrap();
    fs::write(
        import_src.join("clip.mp4"),
        b"fake-mp4-container-bytes-for-import",
    )
    .unwrap();

    let t_imp = Instant::now();
    let rep1 = import_from_folder(
        &import_src,
        &import_dst,
        &HashSet::new(),
        || true,
        |_, _| {},
    )
    .unwrap();
    let imp_ms = t_imp.elapsed().as_secs_f64() * 1000.0;
    // Simulate interrupted manifest: repeat WITHOUT adding existing_hashes (tests dest_dir scan idempotency)
    let rep2 = import_from_folder(
        &import_src,
        &import_dst,
        &HashSet::new(),
        || true,
        |_, _| {},
    )
    .unwrap();
    println!(
        "[H-Import] run1(imported={}, skipped_dup={}, time={:.1}ms) run2_repeat(imported={}, skipped_dup={})",
        rep1.imported_count, rep1.skipped_duplicates, imp_ms, rep2.imported_count, rep2.skipped_duplicates
    );
    assert_eq!(rep1.imported_count, 6); // 5 unique images + 1 mp4
    assert_eq!(rep1.skipped_duplicates, 1);
    assert_eq!(rep2.imported_count, 0);
    assert_eq!(rep2.skipped_duplicates, 7);

    let share_dir = dir.path().join("share_out");
    let shared = prepare_share_export(&src_imgs, &share_dir, 1600).unwrap();
    println!("[H-Share] prepared_resized_jpegs={}", shared.len());

    // ---------------- I: Real CLIP Semantic Search & Smart Albums ----------------
    let clip_dir = PathBuf::from("models/clip_vit_b32");
    assert!(
        clip_models_present(&clip_dir),
        "CLIP models missing in models/clip_vit_b32"
    );
    let mut tagger = ClipTagger::load(&clip_dir).unwrap();
    let mut budget = VramBudget::detect(PowerProfile::Turbo);

    let db_path = dir.path().join("acc_cat.sqlite");
    let mut cat = Catalogue::open(&db_path).unwrap();

    // Generate 3 visually distinct semantic images
    let beach = root.join("ocean_sky.jpg");
    let dark_doc = root.join("text_page.jpg");
    let green_forest = root.join("forest.jpg");
    RgbImage::from_pixel(224, 224, Rgb([40, 150, 235]))
        .save(&beach)
        .unwrap();
    let mut doc_img = RgbImage::from_pixel(224, 224, Rgb([245, 245, 245]));
    for y in (20..200).step_by(12) {
        for x in 20..180 {
            doc_img.put_pixel(x, y, Rgb([20, 20, 20]));
        }
    }
    doc_img.save(&dark_doc).unwrap();
    RgbImage::from_pixel(224, 224, Rgb([30, 140, 45]))
        .save(&green_forest)
        .unwrap();

    let files = vec![beach.clone(), dark_doc.clone(), green_forest.clone()];
    let scanned: Vec<ScannedMedia> = files
        .iter()
        .map(|p| ScannedMedia {
            id: Uuid::new_v4(),
            root_path: root.clone(),
            path: p.clone(),
            filename: p.file_name().unwrap().to_string_lossy().into_owned(),
            size_bytes: fs::metadata(p).unwrap().len() as i64,
            mime_type: "image/jpeg".to_owned(),
            width: Some(224),
            height: Some(224),
            created_at: None,
            modified_at: None,
        })
        .collect();
    cat.add_scan(&root, &scanned).unwrap();

    let rgbs: Vec<RgbImage> = files
        .iter()
        .map(|p| image::open(p).unwrap().into_rgb8())
        .collect();
    let t_clip = Instant::now();
    let preds = tagger
        .classify_batch_with_embeddings(&rgbs, &mut budget)
        .unwrap();
    let clip_ms = t_clip.elapsed().as_secs_f64() * 1000.0;
    let emb_rows: Vec<(String, Vec<f32>)> = scanned
        .iter()
        .zip(preds.iter())
        .map(|(s, (_, emb))| (s.id.to_string(), emb.clone()))
        .collect();
    cat.upsert_media_embeddings("clip-vit-b32", &emb_rows)
        .unwrap();

    // Smart Album test
    let sa = cat
        .create_smart_album(
            "All Images",
            &MediaQuery {
                media_kind: Some("image".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();
    drop(cat);

    // Reopen SQLite (restart check) and run relevant & irrelevant semantic queries
    let cat2 = Catalogue::open(&db_path).unwrap();
    let t_q1 = Instant::now();
    let q_doc =
        encode_clip_query_text(&clip_dir, "a black and white document page with text lines")
            .unwrap();
    let hits_doc = cat2
        .semantic_search("clip-vit-b32", &q_doc, 10, 0.15)
        .unwrap();
    let q1_ms = t_q1.elapsed().as_secs_f64() * 1000.0;

    let q_irrel = encode_clip_query_text(&clip_dir, "astronaut riding a dinosaur on mars").unwrap();
    let hits_irrel = cat2
        .semantic_search("clip-vit-b32", &q_irrel, 10, 0.25)
        .unwrap();

    let wrong_model = cat2
        .semantic_search("other-model-v2", &q_doc, 10, 0.0)
        .unwrap();
    let smart_albums = cat2.list_smart_albums().unwrap();
    assert_eq!(smart_albums[0].id, sa.id);
    assert!(wrong_model.is_empty(), "model consistency filter failed");

    println!(
        "[I-Semantic] clip_3imgs={:.1}ms query_doc={:.1}ms hits_doc={} top={}({:.3}) hits_irrel_ge0.25={} rss={:.1}MB",
        clip_ms,
        q1_ms,
        hits_doc.len(),
        hits_doc.first().map(|h| h.media.filename.as_str()).unwrap_or("none"),
        hits_doc.first().map(|h| h.score).unwrap_or(0.0),
        hits_irrel.len(),
        current_rss_mb()
    );
}
