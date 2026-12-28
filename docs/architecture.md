# PhotoAgent (`Modern_Picasa`) Architecture

## System Boundaries
- **Physical Filesystem (`crates/filesystem`, `crates/scanner`):** Read-only discovery (`FindFirstFileExW` on Windows, symlink/reparse-point skip, root-overlap guard) and shared `sha256_file`. Never mutates source files.
- **Metadata & Thumbnails (`crates/metadata`, `crates/thumbnails`):** Extracts EXIF/dimensions (`kamadak-exif`) and generates `<=320px` disk-cached JPEG thumbnails (EXIF thumb fast-path → Windows WIC Fant scaling → `image` + `fast_image_resize` SIMD fallback; FFmpeg `CREATE_NO_WINDOW` for videos) under `$APPDATA/thumbnails`.
- **Persistent Catalogue (`crates/catalogue`):** Owns SQLite WAL (`synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`), forward-only v1→v9 migrations, keyset pagination, and batched transactional writes.
- **Intelligence & Clustering (`crates/intelligence`, `crates/clustering`, `crates/duplicate_detection`):**
  - `intelligence`: Stage-0 liveness gate, SCRFD/UltraLight/PyramidBox face detection, ArcFace 512-d embeddings, CLIP ViT-B/32 semantic tagging, Windows OCR, and `gpu_pipeline` (EP cascade: `TensorRT -> CUDA -> DirectML -> CPU`, `VramBudget` 80% cap + OOM halving, `zune-jpeg` parallel decode).
  - `clustering`: Constrained LLR + average-linkage clustering with `same_media_id` cannot-link vetoes and multi-prototype centroids.
  - `duplicate_detection`: Exact SHA-256 + 4×16-bit multi-index `dHash` clustering (`<=7` bits).
- **Organiser & Backup (`crates/organiser`, `crates/backup_engine`):** Proposes holistic folder moves (preserving custom folders, routing videos to `Videos/<Year>/`), executes reversible batches with `watcher_paused` protection, and runs verified (`Size` / `SHA-256`) manifest-backed backups.
- **Desktop Shell (`src-tauri`, `src/`):** Thin Tauri v2 orchestration layer (`catalogue` writer `Mutex` + `read_catalogue` reader) + virtualised React 18 UI (`@tanstack/react-virtual`, stacked `bg-tasks-tray` with per-task cancellation).

## Data Flow
```text
Root Folder (read-only)
  ├─► scanner ──► catalogue.add_scan (WAL batch tx)
  ├─► repair_thumbnail_cache (HDD-aware reader + decode pool) ──► $APPDATA/thumbnails + record_thumbnails_batch
  ├─► intelligence (zune-jpeg / WIC + DirectML/CUDA/TRT/CPU) ──► classifications, media_tags, face_detections, face_embeddings
  ├─► duplicate_detection (dHash + size-collision SHA-256) ──► duplicate_groups
  └─► organiser / backup_engine ──► explicit user-approved moves / verified copies
```

## Core Invariants (Must Never Break)
1. **Source-of-Truth Safety:** Scanning, thumbnailing, duplicate detection, and AI inference never move, rename, or alter original user files.
2. **Database Integrity:** `PRAGMA journal_mode=WAL`, `PRAGMA foreign_keys=ON`, and forward-only `schema_migrations` (v1→v9+) on every open; no long-running transactions held during image decoding or AI inference.
3. **Stable Media IDs:** Virtual albums (`album_items`), tags (`media_tags`), flags (`media_flags`), and faces (`face_detections`) reference `media_files.id`; `organiser` updates `path` in place and pauses the live watcher (`watcher_paused`) during physical moves so rows are never orphaned.
4. **Local-First Privacy:** All face detection, OCR, CLIP tagging, and clustering run strictly on-device; face processing stays disabled until explicitly opted in.
5. **UI Responsiveness:** Photo grids use keyset pagination + `@tanstack/react-virtual` (never load 100k+ DOM nodes); background tasks emit throttled progress and support cancellation.
