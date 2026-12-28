# PhotoAgent v2 — Repository Audit & Gap Analysis

**Date:** 2026-12-28  
**Milestone:** A (Read-Only Repository Audit & Gap Analysis)  
**Baseline Machine:** Intel Core i5-9300HF (4C/8T), 7.91 GB RAM, NVIDIA GTX 1050 (3072 MB), Windows 11 (`10.0.26300`)

---

## 1. Baseline Test Verification

| Check | Result | Notes |
|---|---|---|
| `cargo test --workspace` | **64 passed, 0 failed** | All 12 workspace crates (`backup_engine`: 2, `catalogue`: 11 unit + 4 integration, `clustering`: 9, `desktop`: 2, `duplicate_detection`: 2, `filesystem`: 4, `intelligence`: 14, `metadata`: 2, `organiser`: 14, `scanner`: 1, `thumbnails`: 3) |
| `npm test` (`vitest run`) | **5 files / 14 tests passed, 0 failed** | `organiserTree`, `navigation`, `pagedWindow`, `library`, `ProcessesView` |
| `npx tsc --noEmit` | **0 errors** | TypeScript strict check clean |

---

## 2. Existing Repository Architecture & Reusable Abstractions

### 2.1 Rust Workspace (`crates/*` + `src-tauri`)
- **`crates/filesystem`:** `discover`, `discover_with_options`, `sha256_file`, `copy_file_verified`, `stage_copy_verified`, `validate_move_paths`, `destination_exists_ci`, `is_reparse_point_or_symlink`, `available_disk_bytes`, `drive_is_hdd`.
- **`crates/scanner`:** Streaming filesystem scanner feeding `Catalogue::add_scan` in bounded batches.
- **`crates/metadata`:** `extract_exif` (`kamadak-exif`: `camera_make`, `camera_model`, `capture_at`, `orientation`, `gps_lat`, `gps_lon`, `width`, `height`), `mime_for_path`.
- **`crates/thumbnails`:** `cache_key`, 2-level sharded `cache_path`, `simd_resize_rgb8` (`fast_image_resize`), EXIF orientation normalization, `compute_dhash_rgb`, `is_ffmpeg_available` + FFmpeg video keyframe extraction (`CREATE_NO_WINDOW`), LRU cache eviction.
- **`crates/catalogue`:** SQLite WAL (`synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`), single writer `Mutex<Catalogue>` + 3-connection `read_pool`, forward-only `schema_migrations` v1→v9, keyset pagination across 5 sort orders (`date_desc`, `date_asc`, `name_asc`, `size_desc`, `type_asc`), `SelectionDescriptor` (`explicit` / `all_matching` with exclusions), `stream_organise_inputs`, idempotent `record_single_organise_move` / `record_single_organise_rollback`.
- **`crates/intelligence` & `crates/clustering` & `crates/duplicate_detection`:** `gpu_pipeline` (`TensorRT -> CUDA -> DirectML -> CPU`), CLIP ViT-B/32 tagging, Windows OCR, Stage-0 liveness + SCRFD/UltraLight/PyramidBox + ArcFace 512-d embeddings, constrained LLR clustering, exact SHA-256 + 4×16-bit multi-index `dHash` duplicate clustering.
- **`crates/organiser` & `crates/backup_engine`:** Read-only `analyse_library`, deterministic 5-strategy `generate_folder_tree`, `TreeMutationOp` editor, `build_immutable_plan`, crash-safe JSONL journaled executor & rollback, manifest-backed verified backup.
- **`src-tauri`:** `ResourceCoordinator` (GPU/HDD/SSD semaphores), `ModelSessionRegistry`, `BackgroundTaskSupervisor`, `WatcherPauseGuard`, `notify` 1.5s debounced watcher, typed Tauri v2 commands.

### 2.2 Frontend (`src/*`)
- **`src/main.tsx`:** Virtualized grid (`@tanstack/react-virtual`), bounded 5-page (`<= 500` items) sliding `PagedWindowState`, compact `SelectionState`, `FolderTree`, `BreadcrumbBar`, `ProcessesView`, `IntelligencePanel`, `BackupManager`.
- **`src/components/PhotoViewer.tsx`:** Full-screen lightbox with zoom (`1x–5x`), drag-pan, keyboard shortcuts (`Esc`, `ArrowLeft/Right`, `F`, `I`, `Space`, `+/-`), slideshow, `<video controls>` playback, and `Details` sidebar.
- **`src/components/OrganiserPanel.tsx`:** 3-pane Folder Structure Designer (Stage A–E).

---

## 3. Feature-by-Feature Gap Analysis

| Area | Status | What Already Exists | Gaps for PhotoAgent v2 |
|---|---|---|---|
| **3.1 Unified Gallery** | **Existing / Partial** | Virtualized grid, bounded 5-page keyset retention, folder/album nav, date headers, search, image/video/5-star/last-30d pills, Ctrl/Shift selection, thumbnail slider, context menu. | Persistent visual **selection tray** (bottom/floating tray across pages), **geotagged** & **hidden media** filters, independent collection vs. thumbnail sort, and UI **interface scaling** control. |
| **3.2 Thumbnail Engine** | **Partial** | L2 disk cache (`$APPDATA/thumbnails` 2-level shard + `thumbnails` SQLite table + LRU limit) and L3 async decode with `thumb_priority` queue + `fast_image_resize` SIMD + `WatcherPauseGuard`. | **L1 bounded in-memory image cache**, request **deduplication & cancellation** of obsolete viewport requests, **fast-scroll mode** skipping expensive decodes, **rendering-version** invalidation, and **hit-rate / decode-latency / memory metrics**. |
| **4. Full-Screen Viewer** | **Partial** | Lightbox with `Fit`, zoom (`1x–5x`), pan, Prev/Next, keyboard nav, metadata sidebar, slideshow, basic `<video>` tag. | **Fill** and **1:1 (100%)** modes, **cursor-anchored mouse-wheel zoom**, bottom **filmstrip**, and **neighbouring media preloading** via `ResourceCoordinator`. |
| **5. Non-Destructive Editing Studio** | **Missing** | Read-only EXIF orientation on thumbnails. | Versioned **edit-graph schema** in SQLite (v10+), Rust pixel pipeline (rotate CW/CCW, flip H/V, brightness, contrast, saturation, warmth, highlights, shadows, fill light, grayscale, auto contrast/colour/enhance), undo/redo, reset, cached preview rendering, batch copy-adjustments, collision-safe **Export Edited Copy**. |
| **6. Video Support** | **Partial** | Video MIME identification, FFmpeg thumbnail extraction, HTML5 `<video controls>` in `PhotoViewer`. | **Video metadata extraction** (duration, codec, resolution, fps, capture date, GPS) persisted in SQLite, custom playback controls (stop, timeline seek, volume, fullscreen), **external player fallback**, and bounded coordinator scheduling. |
| **7. Metadata Inspector** | **Partial** | Right-hand `Details` pane in `PhotoViewer` showing capture date, size, dimensions, MIME, camera make/model, GPS coords, AI tags, path, albums; People view with opt-in clustering & naming. | **Extended EXIF** (lens, focal length, aperture, shutter speed, ISO) + video codec/duration/fps in `media_metadata` + inspector; **Interactive OpenStreetMap** view with cached map tiles, markers, clustering, and location grouping; **person-based smart albums**. |
| **8. Library Management** | **Partial** | `notify` 1.5s debounced watcher (`WatcherPauseGuard`) + `Organiser` journal/rollback + `remove_root`. | Explicit **per-root watcher enable/disable**, **overflow reconciliation** scan, **library root relocation** preserving `media_files.id` + edit history, and **external file move reattachment** (missing-file detection + size/mtime/partial-fingerprint + full SHA-256 verification). |
| **9. Creative Tools** | **Missing** | `BackupManager` and `image` / `fast_image_resize` in Rust. | **Collage Maker** (Rust rendering engine: picture pile, mosaic, regular grid, paper size/orientation, borders, shadows, captions, bg color/image, reposition/swap, undo/redo, JPEG/PNG export); **Standalone HTML Gallery Exporter** (progress + cancellation); **Sharing / Email Draft** (resized export + OS share/mailto draft, never auto-send). |
| **10. Import** | **Missing** | `add_and_scan_root` indexes in-place; `filesystem::copy_file_verified` + `sha256_file` exist. | Modular **Import subsystem**: local folders & removable drives first (destination picker, duplicate check, manifest, timestamps, no overwrite, never delete source), then optional **Android MTP** after local import is verified. |
| **11. AI Integration** | **Partial** | CLIP ViT-B/32 tags, Windows OCR (`ocr_text`), `duplicate_groups`, `face_detections`/`people`, `organiser` event clusters. | **Natural-language semantic search** (CLIP text encoder → cosine search against stored 512-d image embeddings), **OCR full-text search**, **virtual smart albums** (auto-evaluated queries for events, locations, concepts, people) with explicit provenance/confidence. |
| **12. Database & Migrations** | **Existing** | Forward-only v1→v9 migrations, WAL mode, 3-conn `read_pool`, keyset pagination. | Forward-only v10+ migrations for edit graphs, extended EXIF/video metadata, hidden flag, CLIP image embeddings table, and import manifests. |

---

## 4. Recommended Milestone Execution Order (Milestones B–I)

1. **Milestone B:** Gallery polish (selection tray, geotagged/hidden filters, UI scaling) + L1/L2/L3 thumbnail cache with cancellation, deduplication, fast-scroll mode, and metrics (100k/500k benchmarked).
2. **Milestone C:** Full-screen viewer (Fill, 1:1, cursor-anchored wheel zoom, filmstrip, neighbor preload) + extended EXIF/video inspector + OpenStreetMap tile-cached location view.
3. **Milestone D:** Non-destructive editing studio (SQLite edit-graph schema, Rust image pipeline, undo/redo, batch apply, collision-safe export).
4. **Milestone E:** Video metadata extraction & enhanced in-app playback + external player fallback.
5. **Milestone F:** Live watcher per-root controls + overflow reconciliation, root relocation, and missing-file reattachment.
6. **Milestone G:** Rust Collage rendering engine + standalone HTML gallery exporter.
7. **Milestone H:** Local/removable-drive Import subsystem (manifest + duplicate check) + OS sharing / email draft export (+ MTP if supported).
8. **Milestone I:** CLIP natural-language semantic search, OCR search, and virtual smart albums.
