# ADR-001: Decode-Once Pipeline & Stage Observability

- **Status:** Proposed (Contract before Part 2 & 3 refactor)
- **Date:** 2026-12-27

## Context
Live profiling on a 27k–28k mixed library (`photoagent.log.2026-12-27`, GTX 1050 3 GB) showed:
1. Duplicate Scan appeared stuck at `30% (0.1s)` because `run_duplicate_scan` emitted no progress inside `into_par_iter()` and decoded full-res originals via `image::open` whenever thumbnails were not yet generated.
2. AI Organiser CLIP ran sequentially (`B=1`, single thread) at `~3.0 img/s` (`1884/27037` in `627.7s`), while `gpu_bench --release` proved the same hardware decodes JPEGs at `144.9 img/s` (`zune-jpeg`) and runs CLIP at `20.0 img/s`.
3. `thumbnails`, `dHash`, and `CLIP` each independently decoded full-resolution images when the thumbnail cache was incomplete.

## Decision
1. **Observability First (Part 2):**
   - Emit structured `tracing` stage metrics (`discovery`, `decode`, `dhash`, `sha256`, `gpu_detect`, `gpu_embed`, `db_commit`, `cluster`) with `items_done`, `total`, `items_per_sec`, `p50_ms`, `p95_ms`, `p99_ms`, `queue_depth`, and `error_count`.
   - Run a 2-second heartbeat + slow-file watchdog logging any in-flight file taking `> 2000ms` and emitting throttled (`>= 200ms`) UI progress updates.
   - Gate ONNX Runtime operator profiling behind `PHOTOAGENT_ORT_PROFILE=1` to verify zero silent CPU fallback on Conv/MatMul nodes.
2. **Decode-Once & Micro-Batched Inference (Part 3):**
   - Compute `dHash` inside `thumbnails::generate_from_bytes` from the already-decoded `RgbImage` and persist `perceptual_hash` in `record_thumbnails_batch`.
   - Skip `compute_dhash` in `run_duplicate_scan` when `perceptual_hash` is already stored; decode remaining images via `zune-jpeg` with bounded HDD concurrency and 200ms progress updates.
   - Wire `gpu_pipeline::stream_micro_batches` + `run_clip_batch` into `generate_organise_plan` with 500-item incremental DB commits.

## Consequences
- Eliminates redundant full-resolution JPEG decodes across thumbnailing, duplicate hashing, and CLIP tagging.
- Prevents UI stalls and silent HDD contention without altering SQLite schema compatibility or losing crash-safe batch commits.
