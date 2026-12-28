# PhotoAgent v2 — Database Design

All migrations in `crates/catalogue/src/lib.rs` are **forward-only**, idempotent, and tested from v1 through the latest version.

---

## Existing Schema (v1–v9 Summary)
- `roots`, `folders` (`file_count`, `total_bytes`), `media_files` (`sort_at`, `indexing_status`), `media_metadata` (`capture_at`, `gps_lat`, `gps_lon`, `sha256`, `perceptual_hash`), `thumbnails`, `albums`, `album_items`, `tags`, `media_tags`, `media_flags` (`is_favourite`, `rating`), `people`, `face_detections`, `face_embeddings`, `person_prototypes`, `merge_suggestions`, `media_face_scans`, `duplicate_groups`, `duplicate_group_items`, `classifications`, `ocr_text`, `organise_plans`, `backup_profiles`, `backup_runs`, `backup_manifest`, `settings`, `scan_sessions`.

---

## Migration v10 (Milestone B — Hidden Media & Geotag Indexing)

- **`media_flags.is_hidden`:** `ALTER TABLE media_flags ADD COLUMN is_hidden INTEGER NOT NULL DEFAULT 0;` (guarded by `PRAGMA table_info(media_flags)`).
- **Indexes:**
  - `ix_media_flags_hidden_fav_rating ON media_flags(is_hidden, is_favourite, rating)` — ensures default gallery queries excluding hidden items and `hidden_only` queries stay index-backed.
  - `ix_media_meta_gps ON media_metadata(gps_lat, gps_lon) WHERE gps_lat IS NOT NULL AND gps_lon IS NOT NULL` — partial index for `geotagged_only` queries without bloating non-geotagged rows.
- **Query Semantics:**
  - Default `MediaQuery` (`hidden_only != true && include_hidden != true`) filters `COALESCE(mf.is_hidden, 0) = 0`.
  - `hidden_only = true` filters `COALESCE(mf.is_hidden, 0) = 1`.
  - `set_hidden_selection` reuses `SelectionDescriptor` (`explicit` / `all_matching` with exclusions) directly in SQLite.

---

## Migration v11 (Milestone C — Extended EXIF Inspector)

- **`media_metadata` columns:** `lens_model TEXT`, `focal_length_mm REAL`, `aperture_f REAL`, `shutter_speed TEXT`, `iso INTEGER` (each guarded by `PRAGMA table_info(media_metadata)`).
- **Viewer & Map Queries:** `media_detail` returns extended EXIF + `people` cluster labels; `list_geotagged_media` uses the partial `ix_media_meta_gps` index.

---

## Migration v12 (Milestone D — Non-Destructive Edit Graph)

- **`media_edits` table:**
  - `media_id TEXT PRIMARY KEY REFERENCES media_files(id)`
  - `schema_version INTEGER NOT NULL`
  - `source_fingerprint TEXT NOT NULL`
  - `edit_json TEXT NOT NULL`
  - `created_at INTEGER NOT NULL`
  - `updated_at INTEGER NOT NULL`
- Rendered previews are stored on disk under `$APPDATA/edit_previews/`, never as large blobs in SQLite.

---

## Migration v13 (Milestone D Hardening — Versioned Edit Revisions & Source Fingerprint)

- **`media_edit_revisions` table:**
  - `revision_id TEXT PRIMARY KEY`
  - `media_id TEXT NOT NULL REFERENCES media_files(id)`
  - `parent_revision_id TEXT`
  - `schema_version INTEGER NOT NULL`
  - `source_fingerprint TEXT NOT NULL`
  - `edit_json TEXT NOT NULL`
  - `label TEXT NOT NULL`
  - `created_at INTEGER NOT NULL`
- **`media_edits.current_revision_id TEXT`:** Points to the active revision in `media_edit_revisions`, enabling persistent undo/redo across restarts and restoring any prior revision.
- **Source Fingerprint Format:** `"{size_bytes}:{modified_epoch_secs}:{head_tail_sha256_16}"` (SHA-256 of first 64 KiB + last 64 KiB). Validated before preview/export to prevent applying stale recipes to replaced files.



