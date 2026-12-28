# Picasa-Agent (`PhotoAgent`)

A local-first, high-performance Windows desktop photo and video manager built with **Rust + Tauri 2 + SQLite (WAL) + React + TypeScript**, inspired by classic Picasa workflows and designed to scale to 100k–500k+ media libraries.

Repository: <https://github.com/KPrathamesh-27/Picasa-Agent.git>

---

## Core Capabilities

- **Fast Local Indexing & Bounded Gallery:** Streaming directory discovery, 3-connection SQLite WAL read pool + single writer, 5-sort keyset pagination (`date_desc`, `date_asc`, `name_asc`, `size_desc`, `type_asc`), virtualized React grid (`@tanstack/react-virtual`) with bounded 5-page (`<= 500` items) retention, and compact `SelectionDescriptor` bulk album ops.
- **Thumbnails & Metadata:** `zune-jpeg` reduced-IDCT decode, `fast_image_resize` SIMD scaling, 2-level sharded disk cache, EXIF extraction (`kamadak-exif`), and FFmpeg video keyframe thumbnails.
- **On-Device AI (Opt-In & Local):**
  - GPU-accelerated CLIP ViT-B/32 visual classification & tagging (`TensorRT -> CUDA -> DirectML -> CPU` cascade with VRAM budgeting).
  - Face detection (`SCRFD` / `Ultra-Light` / `PyramidBox`) + Stage-0 liveness gate + `ArcFace` 512-d embeddings + constrained LLR clustering.
  - Exact SHA-256 + 4×16-bit multi-index `dHash` near-duplicate detection.
- **AI Organiser (Folder Structure Designer):**
  - 5-stage workflow: **Analyse → Generate → Customise Tree → Preview → Execute**.
  - 5 deterministic strategies (`fully_ai_generated`, `date_first`, `category_first`, `date_and_category`, `event_and_location_first`).
  - Crash-safe append-only JSONL execution journal (`Pending → Completed`), SHA-256 verification, startup recovery, and journal-backed rollback.
- **Verified Backups:** Manifest-backed incremental backups with size/SHA-256 verification.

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

## Prerequisites

- **Node.js 20+**
- **Rust (stable MSVC toolchain)** with `cargo` on `PATH`
- **Microsoft Edge WebView2 Runtime** (standard on Windows 11)
- **FFmpeg** on `PATH` (optional, for video thumbnails)
- **Local ONNX models:** See [`models/README.md`](models/README.md) (`*.onnx` binaries are gitignored).

---

## Quick Start & Verification

```powershell
# Install frontend dependencies
npm install

# Run desktop app in development mode
npm run tauri dev

# Build production desktop installer
npm run tauri build
```

### Run Tests & Benchmarks

```powershell
# Rust workspace tests (64 tests across 12 crates)
cargo test --workspace

# Frontend unit tests, typecheck, and bundle
npm test
npx tsc --noEmit
npm run build

# AI Organiser 100k/500k + real-disk release benchmark
cargo run -p photoagent-organiser --example organiser_bench --release
```

---

## Documentation

- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — System boundaries, data flow, and core invariants.
- [`docs/ORGANISER_DECISIONS.md`](docs/ORGANISER_DECISIONS.md) — AI Organiser strategies, confidence calibration, and journal durability.
- [`docs/RELEASE_CANDIDATE_REPORT.md`](docs/RELEASE_CANDIDATE_REPORT.md) — Machine specs, 5-run benchmark distributions, and RC sign-off.
- [`docs/V2_GAP_ANALYSIS.md`](docs/V2_GAP_ANALYSIS.md) — PhotoAgent v2 audit and Milestone B–I roadmap.
