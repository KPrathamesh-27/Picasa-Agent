use photoagent_catalogue::{Catalogue, MediaQuery};
use photoagent_scanner::ScannedMedia;
use std::{
    path::PathBuf,
    time::{Duration, Instant, UNIX_EPOCH},
};
use uuid::Uuid;

fn percentile_ms(samples: &mut [f64], p: f64) -> f64 {
    samples.sort_by(|a, b| a.total_cmp(b));
    let idx = ((samples.len() as f64 - 1.0) * p).round() as usize;
    samples[idx.min(samples.len() - 1)]
}

fn main() {
    let total_files = 100_000usize;
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("bench_100k.sqlite");
    let root = PathBuf::from(r"D:\BenchPhotos");

    let media: Vec<ScannedMedia> = (0..total_files)
        .map(|i| {
            let folder = format!("2024/Event_{:03}", i / 200);
            let fname = if i % 17 == 0 {
                format!("trip_photo_{i:06}.jpg")
            } else {
                format!("IMG_{i:06}.jpg")
            };
            let path = root.join(&folder).join(&fname);
            let id = Uuid::new_v5(&Uuid::NAMESPACE_URL, path.to_string_lossy().as_bytes());
            let mod_t = UNIX_EPOCH + Duration::from_secs(1_700_000_000 + i as u64);
            ScannedMedia {
                id,
                root_path: root.clone(),
                path,
                filename: fname,
                size_bytes: 2_500_000 + (i as i64 % 500_000),
                mime_type: "image/jpeg".to_owned(),
                width: Some(4000),
                height: Some(3000),
                created_at: Some(mod_t),
                modified_at: Some(mod_t),
            }
        })
        .collect();

    let mut cat = Catalogue::open(&db_path).expect("open");
    let t_insert = Instant::now();
    cat.add_scan(&root, &media).expect("add_scan 100k");
    let insert_ms = t_insert.elapsed().as_secs_f64() * 1000.0;
    println!(
        "100k bulk add_scan: {:.1}ms ({:.0} rows/sec)",
        insert_ms,
        total_files as f64 / (insert_ms / 1000.0)
    );

    // Tag 2,000 rows for tag filter benchmark
    let tag_items: Vec<(String, Vec<String>)> = media
        .iter()
        .take(2_000)
        .map(|m| {
            (
                m.id.to_string(),
                vec!["Travel".to_owned(), "2024".to_owned()],
            )
        })
        .collect();
    cat.save_ai_tags_batch(&tag_items).expect("save tags");

    // Incremental rescan of 10,000 unchanged files (simulated against 10k subset root)
    let root_10k = PathBuf::from(r"D:\Bench10k");
    let media_10k: Vec<ScannedMedia> = media
        .iter()
        .take(10_000)
        .enumerate()
        .map(|(i, m)| {
            let p = root_10k.join(format!("f_{:02}/{}.jpg", i / 500, i));
            ScannedMedia {
                id: Uuid::new_v5(&Uuid::NAMESPACE_URL, p.to_string_lossy().as_bytes()),
                root_path: root_10k.clone(),
                path: p,
                ..m.clone()
            }
        })
        .collect();
    cat.add_scan(&root_10k, &media_10k).expect("seed 10k");
    let t_rescan = Instant::now();
    cat.add_scan(&root_10k, &media_10k)
        .expect("rescan 10k unchanged");
    println!(
        "10k unchanged incremental rescan: {:.1}ms",
        t_rescan.elapsed().as_secs_f64() * 1000.0
    );
    drop(cat);

    // Cold startup to first rendered grid frame (open + roots + folders + first 100 rows)
    let t_cold = Instant::now();
    let ro = Catalogue::open_read_only(&db_path).expect("open ro");
    let _roots = ro.roots().expect("roots");
    let _folders = ro.folders().expect("folders");
    let first_page = ro
        .media_query(&MediaQuery {
            limit: Some(100),
            ..Default::default()
        })
        .expect("first page");
    println!(
        "Cold startup to first 100-item grid frame (110k-row DB): {:.2}ms (rows={})",
        t_cold.elapsed().as_secs_f64() * 1000.0,
        first_page.len()
    );

    // Paginated keyset query latency (25 iterations)
    let mut page0_ms = Vec::with_capacity(25);
    let mut deep_ms = Vec::with_capacity(25);
    let mut search_ms = Vec::with_capacity(25);
    let mut tag_ms = Vec::with_capacity(25);

    let mid = &first_page[first_page.len() - 1];
    for _ in 0..25 {
        let t0 = Instant::now();
        let _ = ro
            .media_query(&MediaQuery {
                limit: Some(100),
                ..Default::default()
            })
            .unwrap();
        page0_ms.push(t0.elapsed().as_secs_f64() * 1000.0);

        let t1 = Instant::now();
        let _ = ro
            .media_query(&MediaQuery {
                cursor_sort_at: Some(mid.sort_at),
                cursor_id: Some(mid.id.clone()),
                limit: Some(100),
                ..Default::default()
            })
            .unwrap();
        deep_ms.push(t1.elapsed().as_secs_f64() * 1000.0);

        let t2 = Instant::now();
        let _ = ro
            .media_query(&MediaQuery {
                search: Some("trip".into()),
                limit: Some(100),
                ..Default::default()
            })
            .unwrap();
        search_ms.push(t2.elapsed().as_secs_f64() * 1000.0);

        let t3 = Instant::now();
        let _ = ro
            .media_query(&MediaQuery {
                tag: Some("Travel".into()),
                limit: Some(100),
                ..Default::default()
            })
            .unwrap();
        tag_ms.push(t3.elapsed().as_secs_f64() * 1000.0);
    }

    println!(
        "Page 0 (LIMIT 100): p50={:.2}ms p95={:.2}ms",
        percentile_ms(&mut page0_ms, 0.50),
        percentile_ms(&mut page0_ms, 0.95)
    );
    println!(
        "Keyset Page (LIMIT 100): p50={:.2}ms p95={:.2}ms",
        percentile_ms(&mut deep_ms, 0.50),
        percentile_ms(&mut deep_ms, 0.95)
    );
    println!(
        "Search 'trip' (LIMIT 100): p50={:.2}ms p95={:.2}ms",
        percentile_ms(&mut search_ms, 0.50),
        percentile_ms(&mut search_ms, 0.95)
    );
    println!(
        "AI Tag 'Travel' (LIMIT 100): p50={:.2}ms p95={:.2}ms",
        percentile_ms(&mut tag_ms, 0.50),
        percentile_ms(&mut tag_ms, 0.95)
    );

    // Concurrent 3-reader + 1-writer SQLite WAL stress benchmark
    let writer_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let wf_w = std::sync::Arc::clone(&writer_flag);
    let db_w = db_path.clone();
    let root_stream = dir.path().join("stream_100k");
    let writer = std::thread::spawn(move || {
        let mut wcat = Catalogue::open(&db_w).expect("open writer");
        let mut batch = Vec::with_capacity(2000);
        for b in 0..5 {
            batch.clear();
            for i in 0..2000 {
                let idx = b * 2000 + i;
                batch.push(ScannedMedia {
                    id: Uuid::new_v4(),
                    root_path: root_stream.clone(),
                    path: root_stream.join(format!("s_{idx:06}.jpg")),
                    filename: format!("s_{idx:06}.jpg"),
                    size_bytes: 500_000,
                    mime_type: "image/jpeg".into(),
                    width: Some(1920),
                    height: Some(1080),
                    created_at: None,
                    modified_at: None,
                });
            }
            wcat.add_scan_batch(&root_stream, &batch)
                .expect("stream batch");
        }
        wf_w.store(true, std::sync::atomic::Ordering::Release);
    });

    let mut readers = Vec::new();
    for _ in 0..3 {
        let db_r = db_path.clone();
        let wf_r = std::sync::Arc::clone(&writer_flag);
        readers.push(std::thread::spawn(move || {
            let rcat = Catalogue::open_read_only(&db_r).expect("open ro");
            let mut lats = Vec::new();
            while !wf_r.load(std::sync::atomic::Ordering::Acquire) {
                let t = Instant::now();
                let _ = rcat
                    .media_query(&MediaQuery {
                        limit: Some(100),
                        ..Default::default()
                    })
                    .expect("concurrent ro query");
                lats.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            lats
        }));
    }
    writer.join().expect("writer join");
    let mut all_lats = Vec::new();
    for r in readers {
        all_lats.extend(r.join().expect("reader join"));
    }
    let wal_bytes = std::fs::metadata(db_path.with_extension("sqlite-wal"))
        .map(|m| m.len())
        .unwrap_or(0);
    if !all_lats.is_empty() {
        println!(
            "Concurrent 3-RO + 1-RW (10k batch writes): queries={} p50={:.2}ms p95={:.2}ms wal_bytes={}",
            all_lats.len(),
            percentile_ms(&mut all_lats, 0.50),
            percentile_ms(&mut all_lats, 0.95),
            wal_bytes
        );
    }
}
