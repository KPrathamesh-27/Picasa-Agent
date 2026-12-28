# PhotoAgent AI Organiser — Architecture & Operational Decisions

## 1. Physical Folders vs. Virtual Albums vs. Proposed Trees
- **Physical Folders (`folders` + disk):** Real filesystem directories inside indexed roots. Modified **only** during Stage E after explicit user preview & approval.
- **Virtual Albums (`albums`, `album_items`):** Database-only collections keyed by `media_files.id`. Moving a file physically updates `media_files.path` in place while keeping `media_files.id` (and therefore all albums, tags, favourites, ratings, faces, and classifications) intact.
- **Proposed Folder Tree (`ProposedFolderTree`):** Pure in-memory/serialized Stage B–C model with zero disk side effects.

## 2. Strategy Semantics & Confidence Calculation
All five strategies (`fully_ai_generated`, `date_first`, `category_first`, `date_and_category`, `event_and_location_first`) are **pure, deterministic functions** of enriched `OrganiseInput` records (`catalogue::stream_organise_inputs`) and `OrganiseConfig`:
- **No Repeated Inference:** Switching strategies reuses cached `classifications`, `media_tags`, `ocr_text`, `face_detections`, `media_metadata` (EXIF/GPS), and `duplicate_group_items`.
- **GPS & Temporal Event Clustering:** Uses Haversine distance (`gps_radius_km`, default `15 km`) and time gaps (`event_gap_secs`, default `24h`). GPS coordinates alone never invent city/place names; clusters are labelled neutrally (`Trip YYYY-MM-DD` / `Event YYYY-MM-DD`).
- **Face Clusters as Grouping Signals:** `face_detections.person_id` groups people photos without requiring user-assigned identity names.
- **Confidence Calibration:** `assess_confidence` treats raw CLIP similarity (`classifications.confidence`) as an uncalibrated ranking signal rather than a probability, combining it with OCR/face-cluster agreement into three bands:
  - **High** (`>= 0.72`): Proposed for automatic placement.
  - **Medium** (`0.45..0.72`): Proposed with review highlight.
  - **Low** (`< 0.45` or `Other`/`None` without face clusters): Routed to `Unsorted` (or user-selected `is_uncertain_default` folder).

## 3. Folder Naming, Depth & Collision Rules
- Invalid Windows/POSIX characters (`< > : " / \ | ? *` and control chars) are replaced with `_`; trailing dots/spaces are stripped; Windows reserved names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`) receive a trailing `_`; Unicode is preserved.
- Maximum depth defaults to `4` levels below the library root (`enforce_max_depth`), folding deeper segments with `" - "`.
- Empty folders are never generated.
- Case-insensitive destination deduplication (`dedupe_dest_ci`) appends ` (1)`, ` (2)` before execution and re-checks `destination_exists_ci` on disk immediately before every move.

## 4. Journal State Machine, Durability & Recovery
Because filesystem operations and SQLite transactions cannot share one atomic commit, Stage E uses an append-only JSONL journal (`$APPDATA/organiser_journals/<batch_id>.jsonl`) with strictly monotonic `seq` numbers:
```text
PENDING -> STARTED -> DESTINATION_STAGED -> DESTINATION_VERIFIED -> FILESYSTEM_COMMITTED -> DATABASE_COMMITTED -> COMPLETED
```
- **Stale-Plan & Path Guards:** Before each move, `execute_plan_with_journal` revalidates `src.exists()`, `src_meta.len() == expected_size`, `validate_move_paths` (blocks `..`, root escapes, symlinks/junctions/reparse points), and `destination_exists_ci`.
- **Recovery Rules (`recover_journal`):**
  - Rejects corrupted mid-journal lines, duplicate `seq`, missing `seq`, or out-of-order `seq`; ignores only an incomplete final tail line from a mid-write crash.
  - **Never infers completion from destination existence alone:** Requires `sha256_file(dst) == expected_sha256` and checks whether `src` still exists before committing or cleaning up.
  - Reconciles each move individually into SQLite (`record_single_organise_move` is idempotent and guards `folders` counts against double-counting).
  - Never deletes a journal until reconciled (renames completed journals to `.completed.jsonl` for Undo).

## 5. Durability & Metadata Limitations (Windows)
- **Durability Assumptions:** `DurableJournalWriter` calls `flush()` and `File::sync_all()` (`FlushFileBuffers` on Windows) after the journal header and critical state transitions. While this flushes OS file buffers to the storage device, **true power-loss atomicity depends on disk/controller write-cache behavior and NTFS metadata journaling**; PhotoAgent does not claim hardware power-loss immunity beyond `sync_all`.
- **Preserved Metadata:** File contents (zero recompression), extensions, `modified`, `accessed`, and (on Windows) `created` timestamps (`FileTimesExt::set_created`) are preserved across cross-volume moves.
- **Deliberately Not Preserved:** NTFS ACLs/security descriptors, alternate data streams (ADS), and POSIX extended attributes are not copied on cross-volume moves.
- **Rollback Limitations:** `rollback_journal` reverses committed moves (`dest_path -> source_path`) with SHA-256 verification and idempotent SQLite restoration, provided the original source parent path is writable and no conflicting file was created at `source_path` after execution.
