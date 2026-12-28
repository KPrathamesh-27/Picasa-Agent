# Picasa-Agent (`PhotoAgent`)

[![CI](https://github.com/KPrathamesh-27/Picasa-Agent/actions/workflows/ci.yml/badge.svg)](https://github.com/KPrathamesh-27/Picasa-Agent/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021-orange.svg)](Cargo.toml)
[![Tauri 2](https://img.shields.io/badge/Tauri-2.0-24C8DB.svg)](src-tauri/tauri.conf.json)
[![Platform](https://img.shields.io/badge/Platform-Windows%2011-0078D6.svg)](#prerequisites)

A local-first, high-performance desktop photo and video manager built with **Rust + Tauri 2 + SQLite (WAL) + React + TypeScript**, inspired by classic Picasa workflows and engineered to scale cleanly to **100k–500k+ media libraries** on modest hardware (tested on Intel i5-9300HF, 8 GB RAM, GTX 1050 3 GB).

---

## Why Picasa-Agent?

- **100% Local & Private:** Zero cloud uploads. Every index, thumbnail, CLIP tag, OCR index, and face cluster stays on your machine.
- **Built for Large Libraries:** 3-connection SQLite WAL read pool, 5-sort keyset pagination, bounded 5-page (`<= 500` items) virtualized React grid (`@tanstack/react-virtual`), and SQLite-backed `SelectionDescriptor` bulk operations.
- **GPU-Accelerated On-Device AI:** Automatic `TensorRT -> CUDA -> DirectML -> CPU` execution provider cascade with VRAM budgeting for CLIP ViT-B/32 visual tagging and opt-in SCRFD/Ultra-Light + ArcFace face clustering.
- **Crash-Safe AI Organiser:** 5-stage Folder Structure Designer (**Analyse → Generate → Customise → Preview → Execute**) backed by an append-only JSONL journal, SHA-256 verification, startup recovery, and one-click rollback.

---

## Measured Performance (`v0.1.0-rc1`)

Measured on Windows 11 (`i5-9300HF`, `7.91 GB` RAM, `GTX 1050 3 GB`):

| Workload | Result |
|---|---|
| **100k Library Plan** (`analyse` + `generate` + `plan`) | `89.3ms` + `261.9ms` + `2,064.9ms` p50 (`120.6 MB` Peak RSS) |
| **500k Library Plan** (`analyse` + `generate` + `plan`) | `451.7ms` + `1,433.9ms` + `10,435.8ms` p50 (`604.8 MB` Peak RSS) |
| **Real-Disk SHA-256 Verification** (`10 × 10 MB`) | `225.6 MB/s` p50 |
| **Real-Disk Journaled Execution** (small / large) | `55.1 files/s` (`32 KB`) / `93.8 MB/s` (`10 MB`) |
| **Automated Test Suite** | `64` Rust workspace tests + `14` Vitest tests passing |

See [`docs/RELEASE_CANDIDATE_REPORT.md`](docs/RELEASE_CANDIDATE_REPORT.md) for full 5-run `p50`/`p95` distributions.

---

## Download / Install

- **Prebuilt Windows Installer:** Download the latest `.exe` / `.msi` from [GitHub Releases](https://github.com/KPrathamesh-27/Picasa-Agent/releases).
- **Optional Local AI Models:** Place ONNX models under `models/` per [`models/README.md`](models/README.md) (excluded from git due to GitHub's 100 MB file limit).

---

## Workspace Structure

```text
crates/
├── filesystem/           # Discovery, SHA-256, verified atomic staging, path/reparse validation
├── metadata/             # EXIF & basic media metadata extraction
├── scanner/              # Bounded streaming root scanner
├── thumbnails/           # Sharded disk cache, SIMD resize, FFmpeg video frames
├── catalogue/            # SQLite WAL, v1->v9 migrations, keyset pagination, read pool
├── intelligence/         # GPU pipeline (ort), CLIP tagger, OCR, face detection/embeddings
├── clustering/           # Constrained LLR + multi-prototype face clustering
├── duplicate_detection/  # Exact SHA-256 + 4x16-bit multi-index dHash clustering
├── organiser/            # Library analysis, 5-strategy tree designer, journaled executor
└── backup_engine/        # Incremental verified backup plans & manifests
src-tauri/                # Tauri 2 host, ResourceCoordinator, watcher, typed commands
src/                      # React 18 + TypeScript + Vite UI
docs/                     # Architecture, Organiser decisions, RC report, v2 gap analysis
```

---

## Build From Source

### Prerequisites

- **Node.js 20+**
- **Rust (stable MSVC toolchain)** with `cargo` on `PATH`
- **Microsoft Edge WebView2 Runtime** (preinstalled on Windows 11)
- **FFmpeg** on `PATH` (optional, for video frame thumbnails)

### Commands

```powershell
npm install
npm run tauri dev      # Development mode
npm run tauri build    # Production Windows installer (.exe / .msi)
```

### Tests & Benchmarks

```powershell
cargo test --workspace
npm test
npx tsc --noEmit
npm run build
cargo run -p photoagent-organiser --example organiser_bench --release
```

---

## Documentation

- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — System boundaries, data flow, and core invariants.
- [`docs/ORGANISER_DECISIONS.md`](docs/ORGANISER_DECISIONS.md) — AI Organiser strategies, confidence calibration, and journal durability.
- [`docs/RELEASE_CANDIDATE_REPORT.md`](docs/RELEASE_CANDIDATE_REPORT.md) — Machine specs, 5-run benchmark distributions, and RC sign-off.
- [`docs/V2_GAP_ANALYSIS.md`](docs/V2_GAP_ANALYSIS.md) — PhotoAgent v2 roadmap (editor, video playback, OSM map, collage, import, semantic search).

---

## License

Licensed under the [MIT License](LICENSE).
