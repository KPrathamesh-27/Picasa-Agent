use image::RgbImage;
use photoagent_intelligence::gpu_pipeline::{
    build_cpu_session, build_session_cascade, cosine_similarity, run_arcface_batch, run_clip_batch,
    similarity_graph_fp16, stream_micro_batches, PowerProfile, VramBudget,
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn make_test_crops(n: usize, w: u32, h: u32) -> Vec<RgbImage> {
    (0..n)
        .map(|idx| {
            let mut img = RgbImage::new(w, h);
            for (x, y, px) in img.enumerate_pixels_mut() {
                *px = image::Rgb([
                    ((x.wrapping_mul(7) + idx as u32 * 13) % 255) as u8,
                    ((y.wrapping_mul(11) + idx as u32 * 5) % 255) as u8,
                    (((x + y) * 3) % 255) as u8,
                ]);
            }
            img
        })
        .collect()
}

fn main() {
    let mut budget = VramBudget::detect(PowerProfile::Turbo);
    println!(
        "VRAM Budget: total={} MB, working_limit={} MB (60%), auto_batch={}",
        budget.total_vram_mb, budget.working_limit_mb, budget.batch_size
    );

    let env = ort::init()
        .with_name("photoagent-gpu-bench")
        .build()
        .expect("init ort");

    // 1. Parallel JPEG decode benchmark (200 synthetic 1024x768 JPEGs if no CLI dir given)
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut paths = Vec::new();
    if let Some(dir_arg) = std::env::args().nth(1) {
        for entry in std::fs::read_dir(&dir_arg).expect("read dir") {
            if let Ok(e) = entry {
                let p = e.path();
                if p.extension()
                    .and_then(|x| x.to_str())
                    .map(|x| matches!(x.to_ascii_lowercase().as_str(), "jpg" | "jpeg"))
                    .unwrap_or(false)
                {
                    paths.push(p);
                }
            }
        }
        paths.truncate(200);
    }
    if paths.is_empty() {
        let base = make_test_crops(1, 1024, 768).pop().unwrap();
        for i in 0..120 {
            let p = tmp.path().join(format!("img_{i:03}.jpg"));
            base.save(&p).unwrap();
            paths.push(p);
        }
    }
    let t_dec = Instant::now();
    let mut decoded_count = 0usize;
    stream_micro_batches(
        &paths,
        640,
        budget.batch_size,
        Duration::from_millis(50),
        |batch| {
            decoded_count += batch.len();
        },
    );
    let dec_secs = t_dec.elapsed().as_secs_f64();
    println!(
        "Stage 1+2 Parallel zune-jpeg decode ({} imgs -> <=640px): {:.2}s ({:.1} img/s)",
        decoded_count,
        dec_secs,
        decoded_count as f64 / dec_secs.max(1e-6)
    );

    // 2. ArcFace (w600k_r50.onnx): CPU B=1 vs GPU B=1 vs GPU B=auto
    let arcface_path = Path::new("models/buffalo_l/w600k_r50.onnx");
    if arcface_path.is_file() {
        let crops = make_test_crops(128, 112, 112);
        let mut cpu_sess = build_cpu_session(&env, arcface_path).expect("cpu arcface");
        let rec_in = cpu_sess
            .inputs()
            .first()
            .map(|i| i.name().to_owned())
            .unwrap_or_else(|| "input.1".to_owned());

        let mut cpu_b1 = VramBudget {
            batch_size: 1,
            ..budget.clone()
        };
        let t_cpu = Instant::now();
        let cpu_embs =
            run_arcface_batch(&mut cpu_sess, &rec_in, &crops[..32], &mut cpu_b1).expect("cpu run");
        let cpu_s = t_cpu.elapsed().as_secs_f64();
        println!(
            "ArcFace CPU (B=1, 32 faces): {:.2}s ({:.1} faces/s)",
            cpu_s,
            32.0 / cpu_s.max(1e-6)
        );

        let trt_cache = Path::new("models/trt_cache");
        let (mut gpu_sess, ep) =
            build_session_cascade(&env, arcface_path, Some(trt_cache)).expect("gpu arcface");
        println!("ArcFace Cascade EP: {}", ep.as_str());

        #[cfg(windows)]
        {
            if let Ok(b) = ort::session::Session::builder(&env) {
                if let Ok(mut b) =
                    b.with_execution_providers([ort::ep::DirectML::default().build()])
                {
                    if let Ok(mut dml_sess) = b.commit_from_file(arcface_path) {
                        let mut dml_b1 = VramBudget {
                            batch_size: 1,
                            ..budget.clone()
                        };
                        let t_d1 = Instant::now();
                        let _ =
                            run_arcface_batch(&mut dml_sess, &rec_in, &crops[..32], &mut dml_b1)
                                .expect("dml b=1");
                        let d1_s = t_d1.elapsed().as_secs_f64();
                        println!(
                            "ArcFace DirectML (B=1, 32 faces): {:.2}s ({:.1} faces/s)",
                            d1_s,
                            32.0 / d1_s.max(1e-6)
                        );

                        let t_db = Instant::now();
                        let _ = run_arcface_batch(&mut dml_sess, &rec_in, &crops, &mut budget)
                            .expect("dml batched");
                        let db_s = t_db.elapsed().as_secs_f64();
                        println!(
                            "ArcFace DirectML (B={}, {} faces): {:.2}s ({:.1} faces/s)",
                            budget.batch_size,
                            crops.len(),
                            db_s,
                            crops.len() as f64 / db_s.max(1e-6)
                        );
                    }
                }
            }
        }

        let mut gpu_b1 = VramBudget {
            batch_size: 1,
            ..budget.clone()
        };
        let t_g1 = Instant::now();
        let _ =
            run_arcface_batch(&mut gpu_sess, &rec_in, &crops[..32], &mut gpu_b1).expect("gpu b=1");
        let g1_s = t_g1.elapsed().as_secs_f64();
        println!(
            "ArcFace {} (B=1, 32 faces): {:.2}s ({:.1} faces/s)",
            ep.as_str(),
            g1_s,
            32.0 / g1_s.max(1e-6)
        );

        let t_gb = Instant::now();
        let gpu_embs =
            run_arcface_batch(&mut gpu_sess, &rec_in, &crops, &mut budget).expect("gpu batched");
        let gb_s = t_gb.elapsed().as_secs_f64();
        println!(
            "ArcFace {} (B={}, {} faces): {:.2}s ({:.1} faces/s)",
            ep.as_str(),
            budget.batch_size,
            crops.len(),
            gb_s,
            crops.len() as f64 / gb_s.max(1e-6)
        );

        // Numerical equivalence check (CPU FP32 vs GPU batched)
        let min_cos = cpu_embs
            .iter()
            .zip(gpu_embs.iter())
            .map(|(a, b)| cosine_similarity(a, b))
            .fold(1.0_f32, f32::min);
        println!(
            "Numerical equivalence (min cosine CPU vs {}): {:.6}",
            ep.as_str(),
            min_cos
        );
        assert!(min_cos >= 0.999, "Cosine drift exceeded 1e-3: {min_cos}");
    } else {
        println!("Skipping ArcFace bench (models/buffalo_l/w600k_r50.onnx not found)");
    }

    // 3. CLIP ViT-B/32 batched benchmark (DirectML FP32 when vision_model.onnx is present)
    let mut budget = VramBudget::detect(PowerProfile::Turbo);
    budget.batch_size = 1;
    let clip_fp32 = Path::new("models/clip_vit_b32/vision_model.onnx");
    let clip_int8 = Path::new("models/clip_vit_b32/vision_model_quantized.onnx");
    if clip_fp32.is_file() {
        let (mut clip_sess, clip_ep) =
            build_session_cascade(&env, clip_fp32, None).expect("clip gpu");
        let clip_in = clip_sess
            .inputs()
            .first()
            .map(|i| i.name().to_owned())
            .unwrap_or_else(|| "pixel_values".to_owned());
        let t_clip = Instant::now();
        let mut count = 0usize;
        stream_micro_batches(
            &paths[..paths.len().min(120)],
            224,
            budget.batch_size,
            Duration::from_millis(500),
            |batch| {
                let (_, imgs): (Vec<_>, Vec<_>) = batch.into_iter().unzip();
                count += imgs.len();
                let _ = run_clip_batch(&mut clip_sess, &clip_in, &imgs, &mut budget)
                    .expect("clip gpu batch");
            },
        );
        let cs = t_clip.elapsed().as_secs_f64();
        println!(
            "CLIP ViT-B/32 {} FP32 end-to-end (max_dim=224, wait=500ms, B={}, {} imgs): {:.2}s ({:.1} img/s)",
            clip_ep.as_str(),
            budget.batch_size,
            count,
            cs,
            count as f64 / cs.max(1e-6)
        );
    } else if clip_int8.is_file() {
        let imgs = make_test_crops(64, 224, 224);
        let mut clip_sess = build_cpu_session(&env, clip_int8).expect("clip cpu");
        let clip_in = clip_sess
            .inputs()
            .first()
            .map(|i| i.name().to_owned())
            .unwrap_or_else(|| "pixel_values".to_owned());
        let t_clip = Instant::now();
        let _ = run_clip_batch(&mut clip_sess, &clip_in, &imgs, &mut budget).expect("clip batch");
        let cs = t_clip.elapsed().as_secs_f64();
        println!(
            "CLIP ViT-B/32 CPU int8 (B={}, 64 imgs): {:.2}s ({:.1} img/s)",
            budget.batch_size,
            cs,
            imgs.len() as f64 / cs.max(1e-6)
        );
    }

    // 4. FP16 Similarity Graph benchmark (2,000 x 512-d vectors)
    let vecs: Vec<Vec<f32>> = (0..2000)
        .map(|i| {
            let mut v = vec![0.0_f32; 512];
            v[i % 512] = 1.0;
            v
        })
        .collect();
    let t_sim = Instant::now();
    let edges = similarity_graph_fp16(&vecs, 0.99);
    println!(
        "FP16 E*E^T similarity (2000x512): {:.1}ms, edges={}",
        t_sim.elapsed().as_secs_f64() * 1000.0,
        edges.len()
    );
}
