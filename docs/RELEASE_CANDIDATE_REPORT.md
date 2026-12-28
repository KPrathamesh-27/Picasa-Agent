# AI Organiser — Release Candidate Acceptance Report

**Date:** 2026-12-27  
**Status:** Release Candidate (Feature-frozen; Milestone 1–5 backend, SQLite, filesystem, and mocked-WebView UI verified)

---

## 1. Machine Specifications

- **CPU:** Intel(R) Core(TM) i5-9300HF CPU @ 2.40GHz (4 cores / 8 logical processors)
- **System RAM:** 7.91 GB
- **GPU:** NVIDIA GeForce GTX 1050 (3072 MB)
- **OS:** Microsoft Windows 11 Home Single Language (10.0.26300)
- **Volumes:** `C:\` (86.95 GB free), `D:\` (52.91 GB free), `E:\` (232.89 GB free), `F:\` (196.25 GB free)

---

## 2. Reproducible Verification Commands

```powershell
# Backend unit + integration + cross-volume + RC disposable E2E tests
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
cargo test --workspace

# 5-iteration release benchmark (100k/500k synthetic + small/large real-disk I/O)
cargo run -p photoagent-organiser --example organiser_bench --release

# Frontend unit tests, typecheck, and production bundle
npm test
npx tsc --noEmit
npm run build
```

---

## 3. Automated Test Summary

| Suite | Result | Scope |
|---|---|---|
| `cargo test --workspace` | **64 passed, 0 failed** | All 12 workspace crates (`organiser`: 14, `catalogue`: 11 unit + 4 integration including `organiser_rc_e2e`, `filesystem`: 4, `backup_engine`: 2, `clustering`: 9, `desktop`: 2, `duplicate_detection`: 2, `intelligence`: 14, `metadata`: 2, `scanner`: 1, `thumbnails`: 3) |
| `vitest run` | **5 files / 14 tests passed, 0 failed** | `organiserTree`, `navigation`, `pagedWindow`, `library`, `ProcessesView` |
| `tsc --noEmit` & `npm run build` | **0 errors** | Production bundle built (`dist/`) |
| Live WebView QA (`http://localhost:1420`) | **6/6 checks passed, 0 console errors** | Verified Stage A–D flow, keyboard tree navigation, isolated filter, regeneration warning, and approval gate (via `window.__TAURI_INTERNALS__` mock) |

---

## 4. Multi-Iteration Benchmark Distributions (5 Runs Each)

> **Warm vs. Cold Note:** Synthetic runs operate on in-memory `OrganiseInput` slices (warm CPU cache across iterations). Real-disk runs create fresh temporary files per iteration, though OS standby page cache is **not** flushed between runs (non-admin Windows environment).

### 4.1 Synthetic Planning & Peak RSS (`organiser_bench --release`)

| Library Size | `analyse_library` p50 / p95 | `generate_folder_tree` p50 / p95 | `build_immutable_plan` p50 / p95 | Peak RSS (`PeakWorkingSetSize`) |
|---|---:|---:|---:|---:|
| **100,000** | `89.3ms` / `102.7ms` | `261.9ms` / `284.0ms` | `2,064.9ms` / `2,148.5ms` | `120.6 MB` |
| **500,000** | `451.7ms` / `571.3ms` | `1,433.9ms` / `2,155.4ms` | `10,435.8ms` / `10,637.7ms` | `604.8 MB` |

### 4.2 Real-Disk Execution, Hashing & Recovery (`organiser_bench --release`)

| Workload | SHA-256 p50 / p95 | Execution p50 / p95 | Recovery p50 / p95 |
|---|---:|---:|---:|
| **Small files** (`100 × 32 KB`, Unicode) | `42.2` / `111.0 MB/s` | `55.1` / `56.3 files/s` (`1.72` / `1.76 MB/s`) | `10.55ms` / `11.44ms` |
| **Large files** (`10 × 10 MB`, Unicode) | `225.6` / `227.1 MB/s` | `9.4` / `9.5 files/s` (`93.80` / `95.39 MB/s`) | `9.42ms` / `11.38ms` |

---

## 5. Disposable Library End-to-End Sign-Off

Test: `crates/catalogue/tests/organiser_rc_e2e.rs` (`rc_full_disposable_library_workflow_e2e`)

Verified against a real SQLite `Catalogue` and real disk files through the full lifecycle:
`Analyse → Generate → Edit (CreateFolder + MoveFiles) → Protect → Exclude → Preview → Execute (injected crash at FilesystemCommitted) → Restart (reopen fresh Catalogue) → Recover → Undo (rollback_journal)`.

- Excluded file remained untouched at its original path.
- Protected folder and its assigned file survived untouched.
- Every media ID retained its `album_items`, `tags`, `is_favourite`, `rating`, and `classifications` across crash recovery and rollback.
- Every file's `SHA-256` matched its original digest after recovery and after rollback.

---

## 6. Known Limitations & Post-RC Profiling Targets

1. **500k Peak RSS (`604.8 MB`):** Driven by holding 500k `OrganiseInput` + `PlannedFileMove` strings (`source_path`, `dest_path`, `media_id`) simultaneously in memory. Post-RC profiling should target interned/shared `root_path` prefixes and streaming plan execution.
2. **Native Tauri GUI Integration:** Backend SQLite + filesystem + organiser integration is verified by `organiser_rc_e2e`, and the React UI is verified against a typed Tauri mock in Chrome DevTools; interactive end-to-end clicking inside the compiled `photoagent-desktop` native Tauri window remains manual/unautomated.
3. **Windows Durability Scope:** Journal writes use `flush()` + `File::sync_all()` (`FlushFileBuffers`), and cross-volume staging preserves `modified`, `accessed`, and `created` timestamps; NTFS ACLs/ADS and hardware write-cache power-loss immunity are not guaranteed (see [ORGANISER_DECISIONS.md](file:///c:/Users/kprat/OneDrive/Documents/Modern_Picasa/docs/ORGANISER_DECISIONS.md)).
