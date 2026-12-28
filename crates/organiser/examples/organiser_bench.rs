use photoagent_filesystem::sha256_file;
use photoagent_organiser::{
    analyse_library, build_immutable_plan, execute_plan_with_journal, generate_folder_tree,
    recover_journal, rollback_journal, OrganisationStrategy, OrganiseConfig, OrganiseInput,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

#[cfg(windows)]
fn peak_rss_mb() -> f64 {
    #[repr(C)]
    #[allow(non_snake_case)]
    struct ProcessMemoryCounters {
        cb: u32,
        PageFaultCount: u32,
        PeakWorkingSetSize: usize,
        WorkingSetSize: usize,
        QuotaPeakPagedPoolUsage: usize,
        QuotaPagedPoolUsage: usize,
        QuotaPeakNonPagedPoolUsage: usize,
        QuotaNonPagedPoolUsage: usize,
        PagefileUsage: usize,
        PeakPagefileUsage: usize,
    }
    #[link(name = "psapi")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(
            process: isize,
            ppsmem_counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
    unsafe {
        let mut pmc: ProcessMemoryCounters = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            return pmc.PeakWorkingSetSize as f64 / (1024.0 * 1024.0);
        }
    }
    0.0
}

#[cfg(not(windows))]
fn peak_rss_mb() -> f64 {
    0.0
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn stats_p50_p95(mut vals: Vec<f64>) -> (f64, f64) {
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    (percentile(&vals, 0.50), percentile(&vals, 0.95))
}

fn make_synthetic(count: usize) -> Vec<OrganiseInput> {
    let root = PathBuf::from("D:/SyntheticLib");
    let cats = [
        "Travel",
        "Nature",
        "Food",
        "Screenshots",
        "Documents",
        "Other",
    ];
    (0..count)
        .map(|i| OrganiseInput {
            media_id: format!("m-{i:06}"),
            root_id: "r1".into(),
            root_path: root.clone(),
            source_path: root.join(format!("DCIM/img_{i}.jpg")),
            filename: format!("img_{i}.jpg"),
            mime_type: if i % 10 == 0 {
                "video/mp4".into()
            } else {
                "image/jpeg".into()
            },
            size_bytes: 2_500_000,
            category: if i % 7 == 0 {
                None
            } else {
                Some(cats[i % cats.len()].to_owned())
            },
            confidence: if i % 7 == 0 { None } else { Some(0.82) },
            capture_at: Some(1_700_000_000 + (i as i64) * 300),
            gps_lat: if i % 5 == 0 { Some(19.99) } else { None },
            gps_lon: if i % 5 == 0 { Some(73.79) } else { None },
            ..Default::default()
        })
        .collect()
}

fn bench_real_files(label: &str, file_count: usize, file_size: usize, iters: usize) {
    let mut hash_mb_s = Vec::with_capacity(iters);
    let mut exec_files_s = Vec::with_capacity(iters);
    let mut exec_mb_s = Vec::with_capacity(iters);
    let mut rec_ms = Vec::with_capacity(iters);

    for iter in 0..iters {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("RealCopy");
        let jdir = tmp.path().join("journals");
        let src_dir = root.join("DCIM/2025/Camera");
        fs::create_dir_all(&src_dir).unwrap();

        let mut inputs = Vec::with_capacity(file_count);
        let payload = vec![(iter as u8).wrapping_add(7); file_size];
        for i in 0..file_count {
            let fname = format!("{i:03}_photo_🌅.jpg");
            let p = src_dir.join(&fname);
            fs::write(&p, &payload).unwrap();
            inputs.push(OrganiseInput {
                media_id: format!("rm-{i:03}"),
                root_id: "rr".into(),
                root_path: root.clone(),
                source_path: p,
                filename: fname,
                mime_type: "image/jpeg".into(),
                size_bytes: file_size as u64,
                category: Some("Travel".into()),
                confidence: Some(0.9),
                capture_at: Some(1_700_000_000 + (i as i64) * 60),
                ..Default::default()
            });
        }
        let total_mb = (file_count * file_size) as f64 / (1024.0 * 1024.0);
        let cfg = OrganiseConfig {
            strategy: OrganisationStrategy::CategoryFirst,
            ..Default::default()
        };
        let tree = generate_folder_tree("real", "rr", &inputs, &cfg, None);
        let plan = build_immutable_plan(&tree, &inputs, &root, &cfg);

        let th0 = Instant::now();
        for m in &plan.moves {
            let _ = sha256_file(Path::new(&m.source_path)).unwrap();
        }
        let hs = th0.elapsed().as_secs_f64().max(1e-6);
        hash_mb_s.push(total_mb / hs);

        let te0 = Instant::now();
        let cancel = AtomicBool::new(false);
        let res = execute_plan_with_journal(
            &plan,
            &jdir,
            &cancel,
            |_, _, _, _| Ok(()),
            None::<fn(&str, photoagent_organiser::MoveState) -> Result<(), String>>,
        )
        .unwrap();
        let es = te0.elapsed().as_secs_f64().max(1e-6);
        exec_files_s.push(res.completed as f64 / es);
        exec_mb_s.push(total_mb / es);

        let tr0 = Instant::now();
        let rec = recover_journal(Path::new(&res.journal_path), |_, _, _, _| Ok(())).unwrap();
        rec_ms.push(tr0.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(rec.completed, file_count);

        let rb = rollback_journal(Path::new(&res.journal_path), |_, _, _| Ok(())).unwrap();
        assert_eq!(rb.completed, file_count);
    }

    let (h50, h95) = stats_p50_p95(hash_mb_s);
    let (ef50, ef95) = stats_p50_p95(exec_files_s);
    let (em50, em95) = stats_p50_p95(exec_mb_s);
    let (r50, r95) = stats_p50_p95(rec_ms);
    println!(
        "REAL_DISK[{label}] ({file_count} x {} KB, {iters} runs): hash_MB/s p50={h50:.1} p95={h95:.1} | exec_files/s p50={ef50:.1} p95={ef95:.1} | exec_MB/s p50={em50:.2} p95={em95:.2} | recovery_ms p50={r50:.2} p95={r95:.2}",
        file_size / 1024
    );
}

fn main() {
    const ITERS: usize = 5;
    for count in [100_000usize, 500_000usize] {
        let inputs = make_synthetic(count);
        let cfg = OrganiseConfig {
            strategy: OrganisationStrategy::FullyAiGenerated,
            ..Default::default()
        };
        let mut a_ms = Vec::with_capacity(ITERS);
        let mut g_ms = Vec::with_capacity(ITERS);
        let mut p_ms = Vec::with_capacity(ITERS);
        for _ in 0..ITERS {
            let t0 = Instant::now();
            let rep = analyse_library(&inputs);
            a_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(rep.total_files, count);

            let t1 = Instant::now();
            let tree = generate_folder_tree("bench", "r1", &inputs, &cfg, None);
            g_ms.push(t1.elapsed().as_secs_f64() * 1000.0);

            let t2 = Instant::now();
            let plan = build_immutable_plan(&tree, &inputs, Path::new("D:/SyntheticLib"), &cfg);
            p_ms.push(t2.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(plan.moves.len(), count);
        }
        let (a50, a95) = stats_p50_p95(a_ms);
        let (g50, g95) = stats_p50_p95(g_ms);
        let (p50, p95) = stats_p50_p95(p_ms);
        println!(
            "SYNTHETIC[{count}] ({ITERS} runs, warm): analyse_ms p50={a50:.1} p95={a95:.1} | generate_ms p50={g50:.1} p95={g95:.1} | plan_ms p50={p50:.1} p95={p95:.1} | peak_rss={:.1} MB",
            peak_rss_mb()
        );
    }

    bench_real_files("small", 100, 32 * 1024, ITERS);
    bench_real_files("large", 10, 10 * 1024 * 1024, ITERS);
    println!("FINAL_PEAK_RSS={:.1} MB", peak_rss_mb());
}
