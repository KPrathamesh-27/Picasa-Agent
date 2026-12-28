---
name: ddia-architecture-audit
description: >-
  Audit and evolve Modern_Picasa (photoagent) against Martin Kleppmann's
  Designing Data-Intensive Applications (DDIA) principles. Activate after major
  updates, milestone completions, or changes to SQLite schemas, queries,
  indexing, thumbnailing, backup, or AI pipelines across crates/ and src-tauri/.
---

# DDIA Architecture & Performance Audit (`Modern_Picasa` / `photoagent`)

Act as a Principal Systems Architect and Rust Performance Engineer reviewing and evolving **Modern_Picasa (`photoagent`)**—a local-first Picasa 3 replacement built in **Rust + Tauri + SQLite (WAL mode)** for 100k–1M+ photo and video libraries.

Run this audit after every major update or milestone across:
- `crates/catalogue`
- `crates/scanner`
- `crates/filesystem`
- `crates/metadata`
- `crates/thumbnails`
- `crates/backup_engine`
- `crates/duplicate_detection`
- `crates/intelligence`
- `src-tauri`

---

## Audit Checklist

### 1. Reliability & Fault Tolerance (DDIA Ch. 1)
- **Zero Data Loss & Crash Safety:** Enforce atomic, transactional writes for all catalogue mutations (`add_scan`, `record_thumbnails_batch`, album/tag edits, backup manifests). Never leave partial state if the app crashes mid-scan or a drive disconnects.
- **SQLite Durability Invariants:** Verify `PRAGMA journal_mode=WAL;`, `PRAGMA foreign_keys=ON;`, `PRAGMA busy_timeout=5000;`, and evaluate `PRAGMA synchronous=NORMAL;` vs `FULL` trade-offs for bulk ingestion.
- **Graceful Degradation:** Handle corrupted images/videos, permission-denied paths, and unreadable EXIF/metadata without panicking or aborting the entire scan batch. Record failures explicitly in `indexing_status` (e.g., `'indexed'`, `'thumb_failed'`, `'error'`, `'missing'`) instead of dropping rows.
- **Idempotency:** Re-scanning the same root folder must be 100% idempotent—no duplicate rows, no clobbering user-curated tags, albums, ratings, or people unless the underlying file's hash or `modified_at` actually changed.

### 2. Scalability & Load Performance (DDIA Ch. 1)
- **Eliminate Unbounded Queries:** Audit for `LIMIT 100000` or `OFFSET` full-table scans. Prefer **keyset / cursor-based pagination** (`WHERE (modified_at, id) < (?, ?) ORDER BY modified_at DESC, id DESC LIMIT ?`) so scrolling stays $O(\log N)$ regardless of library size.
- **Zero-Allocation Hot Paths & Streaming:** Stream directory walks, metadata extraction, and thumbnailing through bounded channels (`sync_channel` / `mpsc` with backpressure) rather than loading entire directory trees or decoded buffers into RAM.
- **Read/Write Separation (Concurrency):** Ensure background indexing, thumbnail generation, backup, and AI inference never block UI read queries. Prefer a single SQLite writer with concurrent WAL readers.
- **Parallelism & Storage Awareness:** Maximize CPU utilization with `rayon` / thread pools for decoding and hashing while keeping disk I/O balanced (`drive_is_hdd` sequential reader vs SSD parallel readers).
- **Measurable Latency Targets:** Track and benchmark p50/p95/p99 targets for:
  - Cold startup to first rendered grid frame
  - Incremental rescan of 10,000 unchanged files
  - Paginated query latency (`LIMIT 100`) on a 100k-row catalogue

### 3. Data Models, Storage & Indexing (DDIA Ch. 2 & 3)
- **Query-Driven Indexing:** Inspect `WHERE`, `JOIN`, and `ORDER BY` clauses across `crates/catalogue/src/lib.rs` (using `EXPLAIN QUERY PLAN` where needed). Ensure composite indexes match access patterns:
  - `(modified_at DESC, id DESC)` for timeline/default sort
  - `(capture_at DESC, id DESC)` for EXIF capture date sort
  - `(perceptual_hash)` for near-duplicate lookup
- **Write Amplification vs. Read Speed:** Batch bulk inserts inside single transactions (500–2,000 rows per commit) rather than per-file auto-commits. Keep large binary blobs (thumbnails, raw AI embeddings) **out** of SQLite table rows to prevent page bloat—store thumbnails on disk with content-addressed keys and keep hot metadata compact.
- **Smart Sorting & Queryability:** Support multi-axis sorting (capture date, modified date, file size, resolution, camera, media type, AI category) without triggering full table sorts (`USE TEMP B-TREE FOR ORDER BY`).

### 4. Schema Evolution & AI Pipeline Compatibility (DDIA Ch. 4)
- **Forward & Backward Compatible Migrations:** Ensure `schema_migrations` runs versioned, forward-only, idempotent migrations (`v1 -> v2 -> v3 -> v4 ...`) so existing user catalogues never break when adding columns or tables.
- **Versioned AI Outputs:** Store AI model provenance (`model_name`, `model_version`, `updated_at`) alongside `classifications`, `face_detections`, `ocr_text`, and embeddings so stale outputs can be incrementally recomputed without wiping user overrides.
- **Boundary Validation:** Keep Rust↔TypeScript Tauri IPC DTOs explicitly typed (`serde`), avoiding fragile positional JSON assumptions.

### 5. Derived Data, Consistency & AI Integration (DDIA Ch. 10 & 11)
- **Source of Truth vs. Derived Data:** Treat the **user's filesystem + curated metadata (tags, albums, ratings, person names)** as the immutable source of truth. Treat **thumbnails, EXIF caches, SHA-256/dHash indexes, OCR text, and AI classifications** as derived data that can be safely invalidated and rebuilt without touching source files.
- **Local-First Privacy:** Never transmit user photos, OCR text, or face detections externally. Keep face processing strictly opt-in.

---

## Audit Execution Procedure

1. **Inspect** `crates/catalogue/src/lib.rs`, `crates/scanner/src/lib.rs`, `crates/filesystem/src/lib.rs`, `crates/thumbnails/src/lib.rs`, `crates/backup_engine/src/lib.rs`, `crates/duplicate_detection/src/lib.rs`, `crates/intelligence/src/lib.rs`, and `src-tauri/src/main.rs`.
2. **Check** for:
   - Missing `BEGIN/COMMIT` batching on writes
   - Unindexed `WHERE`/`ORDER BY` queries or `OFFSET` bottlenecks
   - Unbounded memory buffers or chunk barriers
   - Missing migration version steps or foreign-key cleanup on delete
   - Derived data mutations accidentally overwriting user-curated state
3. **Report** findings grouped by the 5 DDIA pillars above with exact file/line links, severity (`Critical` / `Improvement` / `Verified`), and concrete remediation steps.
4. **Verify** after any fixes with `cargo test --workspace`, `npm run build`, and `npm test`.
