# Worklog

## 2026-12-27 — Audit Fixes, GPU Pipeline, Milestone 6 Hardening & Release Packaging

### Changes
- **Audit Fixes:**
  - Replaced O(n²) `find_duplicate_groups` with 4×16-bit multi-index hashing (`max_hamming_dist <= 7`); deduplicated `sha256_file` into `photoagent-filesystem`.
  - Added `watcher_paused` (`WatcherPauseGuard`) around `organiser` moves/rollbacks and updated `record_executed_organise_moves` to create destination `folders` rows.
  - Fixed `LIKE` wildcard bug (`_` / `%`) in `media_query` & `media_missing_thumbnails_prioritized` using `substr(...)`.
  - Added v9 migration (`folders.file_count`, `folders.total_bytes`), eliminated N+1 in `list_duplicate_groups`, chunked `run_intelligence_classification` (500/batch), and removed 5 unused functions.
- **GPU Pipeline (`crates/intelligence/src/gpu_pipeline.rs`):**
  - Added `build_session_cascade` (`TensorRT -> CUDA -> DirectML -> CPU` with DLL check to avoid silent CPU fallback), `VramBudget` (80% cap + OOM/DirectML batch halving), `zune-jpeg` parallel decode (`stream_micro_batches`), `run_arcface_batch` (`IoBinding`), and `run_clip_batch`.
  - Added `examples/gpu_bench.rs`.
- **UI & Release Hardening:**
  - Replaced single `intelProgress` toast with stacked `.bg-tasks-tray` + per-task `cancel_intelligence_task`.
  - Guarded non-Tauri `invoke`/`listen` calls, added theme-aware startup splash in `index.html`, generated multi-size `src-tauri/icons/icon.ico` + `icon.png`.
  - Added `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`, `CREATE_NO_WINDOW` on child processes, and bundled `models/` in `tauri.conf.json`.
  - Skipped CLIP on videos (tagged `["Video", "<Year>"]`) and appended `<Year>` to photo AI tags.

### Verified Test Results & Benchmarks
- `cargo test --workspace`: **44 passed, 0 failed** (43 workspace tests + `milestone6_hardening` v1→v9 migration/integrity/backup test).
- `npm run build` + `npm test`: **passed** (`5/5` Vitest tests) + Chrome QA pass (**0 console errors**, **0 uncaught rejections**, `CSS1Compat`).
- `catalogue_bench --release` (user run, 100k+10k rows):
  - `100k bulk add_scan`: `8,122.8 ms` (`12,311 rows/sec`)
  - `10k unchanged incremental rescan`: `47.4 ms`
  - `Cold startup to first 100-item grid frame`: `150.95 ms`
  - `Keyset Page (LIMIT 100)`: `p50 = 1.89 ms`, `p95 = 3.21 ms`
- `gpu_bench --release` (user run on `D:\IMAGES\4-9-24\New folder`, GTX 1050 3 GB):
  - `zune-jpeg` parallel decode: `144.9 img/s` (`0.83s` for 120 imgs)
  - `ArcFace DirectML (B=1)`: `61.0 faces/s` (vs `10.2 faces/s` CPU, min cosine `0.999999`)
  - `CLIP ViT-B/32 CPU int8`: `20.0 img/s`
- `npm run tauri build`: built `PhotoAgent_0.1.0_x64_en-US.msi` (`359.68 MiB`) and `PhotoAgent_0.1.0_x64-setup.exe` (`284.28 MiB`).

## 2026-12-27 — Part 2 & 3: Decode-Once dHash, Micro-Batched CLIP & 2s Watchdog (ADR-001)

### Changes
- **Decode-Once `dHash` ([thumbnails/src/lib.rs](file:///c:/Users/kprat/OneDrive/Documents/Modern_Picasa/crates/thumbnails/src/lib.rs), [catalogue/src/lib.rs](file:///c:/Users/kprat/OneDrive/Documents/Modern_Picasa/crates/catalogue/src/lib.rs), [duplicate_detection/src/lib.rs](file:///c:/Users/kprat/OneDrive/Documents/Modern_Picasa/crates/duplicate_detection/src/lib.rs)):**
  - Computed `perceptual_hash` (`dHash`) directly from the already-decoded thumbnail in `generate_from_bytes` and persisted it in `record_thumbnails_batch`.
  - Added `compute_dhash_rgb` so `run_duplicate_scan` hashes `zune-jpeg` decoded frames directly without full-res `image::open` when `perceptual_hash` is missing.
- **2s Heartbeat + Slow-File Watchdog & Micro-Batched CLIP ([main.rs](file:///c:/Users/kprat/OneDrive/Documents/Modern_Picasa/src-tauri/src/main.rs), [clip_tagger.rs](file:///c:/Users/kprat/OneDrive/Documents/Modern_Picasa/crates/intelligence/src/clip_tagger.rs), [gpu_pipeline.rs](file:///c:/Users/kprat/OneDrive/Documents/Modern_Picasa/crates/intelligence/src/gpu_pipeline.rs)):**
  - Added `StageWatchdog` to `run_duplicate_scan` (reading from `read_catalogue`) emitting throttled progress every 250ms, structured `pipeline_stage` heartbeats every 2s, and `pipeline_watchdog` warnings for any file taking `> 2000ms`.
  - Added `ClipTagger::classify_batch` and wired `stream_micro_batches` + 500-item SQLite checkpoints into `generate_organise_plan`.
  - Added `PHOTOAGENT_ORT_PROFILE=1` toggle in `build_session_cascade` and `build_cpu_session`.

### Verification
- `cargo test --workspace`: **44 passed, 0 failed**, 0 warnings.
