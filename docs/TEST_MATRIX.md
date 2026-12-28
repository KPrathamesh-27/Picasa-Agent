# Test Matrix

## Rust Workspace (`cargo test --workspace`)

| Crate | Scope | Existing Verified Tests | Key Invariants Covered |
|---|---|---|---|
| `photoagent-filesystem` | Unit | 3 | Root-overlap detection, supported extensions, excluded system/cache dirs |
| `photoagent-metadata` | Unit | 2 | EXIF datetime parsing, PNG dimensions & MIME |
| `photoagent-scanner` | Unit | 1 | Read-only scan without mutating source bytes |
| `photoagent-thumbnails` | Unit | 3 | Cache key invalidation, JPEG DCT downscale, LRU eviction |
| `photoagent-catalogue` | Unit + E2E | 5 unit + 3 integration (`milestone1_e2e`, `milestone6_hardening`) | v1→v9 migration, WAL/FK/integrity + `VACUUM INTO`, folder `substr` prefix (no `LIKE` wildcards), `organise -> rescan` album preservation, face append |
| `photoagent-duplicate-detection` | Unit | 2 | Exact SHA-256 + 4×16-bit multi-index `dHash` (dist ≤ 6) |
| `photoagent-intelligence` | Unit | 14 | Stage-0 liveness (anime/FFT/monochrome), quality gate, SCRFD/UltraLight/ArcFace/CLIP model smoke tests |
| `photoagent-clustering` | Unit | 7 | `same_media_id` cannot-link, mirror downgrade, age-time veto, margin check, incremental attach |
| `photoagent-organiser` | Unit | 2 | Custom folder preservation, generic-folder bucketing, move + rollback |
| `photoagent-backup-engine` | Unit | 2 | Deterministic collision naming, incremental SHA-256 copy + skip |

## Frontend (`npm run build && npm test`)

| Suite | Command | Scope |
|---|---|---|
| TypeScript + Vite bundle | `npm run build` | `tsc --noEmit` + production bundle (`dist/`) |
| Frontend Unit Tests | `npm test` (`vitest run`) | `src/lib/navigation.test.ts` (2), `src/library.test.ts` (3) |
| Browser QA | Chrome DevTools (`localhost:1420`) | 0 console errors, 0 uncaught rejections, `CSS1Compat`, `1440px` / `768px` / `500px` responsive checks |

## Performance Benchmarks (`--release`)

| Benchmark | Command | Target Threshold |
|---|---|---|
| Catalogue 100k Scale | `cargo run -p photoagent-catalogue --example catalogue_bench --release` | `add_scan` ≥ 5,000 rows/s, 10k rescan `< 200 ms`, keyset `LIMIT 100` `p95 < 10 ms` |
| GPU & Decode Pipeline | `cargo run -p photoagent-intelligence --example gpu_bench --release -- "<folder>"` | Active EP ≠ CPU (when GPU present), `zune-jpeg` ≥ 80 img/s (SSD), ArcFace ≥ 40 faces/s, cosine ≥ `0.999` |
