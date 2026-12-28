# Milestone F — Windows Acceptance & Data Integrity Report

**Date:** 2026-12-28  
**Branch:** `dev`  
**Scope:** Live Folder Watching, External Move/Rename Identity Safety, Root Relocation, and Library Reconciliation

---

## 1. Test Environment & Reproduction

- **OS:** Windows 11 x64 (NTFS)
- **Toolchain:** Rust 2021 (MSVC), `notify = 7` (`ReadDirectoryChangesW`), SQLite WAL (`rusqlite 0.32`)
- **Automated Acceptance Suite:** `crates/catalogue/tests/milestone_f_acceptance.rs`
- **Commands:**
  ```powershell
  cargo test -p photoagent-catalogue --test milestone_f_acceptance
  cargo test --workspace
  ```

---

## 2. Defects Discovered & Fixed During Audit

1. **False identity transfer & FK risk on `reconcile_root_after_scan` (`crates/catalogue/src/lib.rs`):**
   - *Before:* Candidate matching scanned all `seen` rows (including already-associated files with albums/edits), allowed unhashed matching across different filenames when `eligible.len() == 1`, and omitted `media_edits` / `media_edit_revisions` from `stale_ids` cleanup.
   - *Fix:* Restricted reattachment candidates strictly to unassociated rows (`NOT EXISTS` in `album_items`, `media_edits`, `media_edit_revisions`, `media_tags`, `face_detections`, `classifications`, `ocr_text`, or non-default `media_flags`). Required exact `sha256` match when hashed (disambiguating duplicate-content files conservatively), and for unhashed files required unique `(size_bytes, modified_at)` AND identical `filename`. Added `media_edit_revisions` and `media_edits` deletion before `media_files` deletion for genuinely removed files.
2. **Duplicate root creation after `relocate_root` (`crates/catalogue/src/lib.rs`):**
   - *Before:* `add_scan`, `ensure_root`, and `reconcile_root_after_scan` derived `root_id` via `Uuid::new_v5(root_path)`, causing the next rescan of a relocated root to create a second `roots` row and duplicate `media_files` rows.
   - *Fix:* Added `Catalogue::resolve_root_id` (`SELECT id FROM roots WHERE path=?` with `Uuid::new_v5` fallback for new roots).
3. **Windows `\\?\` UNC prefix mismatch in `relocate_root` (`crates/catalogue/src/lib.rs`):**
   - *Before:* `media_files.path` stores canonical `\\?\` paths from `discover_with_options`, while `roots.path` could be stored without `\\?\`, causing `strip_prefix` to match `0` rows during `relocate_root` (caught by `root_relocation_preserves_single_root_id_across_rescans_and_restarts`).
   - *Fix:* Normalized `\\?\` prefixes during prefix matching while preserving canonical `\\?\` on `media_files.path` so subsequent rescans hit `seen_paths`.
4. **Scan/watcher race during `relocate_root_cmd` (`src-tauri/src/main.rs`):**
   - *Fix:* Set `cancel_scan` and `WatcherPauseGuard` before relocating, and re-check `watched_roots.contains(&root_path)` in the debouncer loop before scanning a queued root.

---

## 3. Acceptance Matrix & Evidence

| Scenario | Evidence Type | Result | Integrity / Before → After Counts |
|---|---|---|---|
| **Identical size & mtime (unhashed, renamed)** | Real NTFS (`milestone_f_acceptance`) | **Passed** | `u1` (Album1 + Edit) deleted, `u3` (same size/mtime) added as fresh ID; `u3` albums=0, edits=none; `PRAGMA integrity_check = ok` |
| **Duplicate-content SHA-256 (`dup1` deleted, `dup2` kept)** | Real NTFS (`milestone_f_acceptance`) | **Passed** | `dup1` (Album1) removed; `dup2` (Album2) untouched with original ID and album; `PRAGMA integrity_check = ok` |
| **Modified content preserving exact size & mtime (hashed)** | Real NTFS (`milestone_f_acceptance`) | **Passed** | `hashed.jpg` moved + tampered -> SHA-256 mismatch detected -> new ID created with 0 albums/edits; `PRAGMA integrity_check = ok` |
| **500-file NTFS burst (create/rename/delete in nested dirs)** | Real `notify::recommended_watcher` (`ReadDirectoryChangesW`) | **Passed** | Real NTFS events > 0; after sync, SQLite `media_files` == `discover_with_options` FS count == `roots.file_count`; `PRAGMA integrity_check = ok` |
| **Root relocation + rescan + simulated restart + `watch_enabled` persistence** | Real NTFS (`milestone_f_acceptance`) | **Passed** | `roots.len() == 1` before & after rescan; `orig_root_id`, `orig_media_id`, album, edit, and `watch_enabled=false` preserved; `PRAGMA integrity_check = ok` |
| **In-app watcher overflow, live UI `Relocate` dialog, cross-volume `C:`→`D:` relocation, shutdown mid-reconciliation** | Code review / unit-tested (`supervisor_rejects_after_shutdown_and_reports_stuck_tasks`) | **Not run interactively in Tauri window** | Requires manual desktop session verification |

---

## 4. Remaining Limitations

1. **Unhashed external renames:** If a file has no stored `sha256` (e.g. duplicate scan has not hashed it yet) and is renamed externally, photoagent conservatively treats it as remove + add rather than guessing by size/timestamp.
2. **In-place content modification with identical size & mtime:** If an external tool modifies file bytes in-place without changing `size_bytes` or `modified_at`, fast incremental stat-based scans keep the existing record until a full hash check runs.
3. **Live Tauri UI & cross-volume relocation:** `relocate_root_cmd` and `set_root_watch_enabled` were verified at the Rust/SQLite and `tsc`/`vite build` layers; interactive folder-picker relocation and Windows `ReadDirectoryChangesW` buffer-overflow triggers in the live `.exe` were not exercised interactively.
