# V2 Milestones G–I: Windows Desktop Acceptance Report

**Date:** 2026-12-28  
**Branch:** `dev`  
**Machine / Hardware:** Windows 11 x64, NVIDIA GeForce GTX 1050 (`3072 MiB` VRAM), NTFS fixed drives (`C:`, `D:`, `E:`, `F:`)  
**Scope:** Milestone G (Creative Export), Milestone H (Import & Sharing), Milestone I (Semantic Search & Smart Albums)

---

## 1. Evidence Classification Summary

Every result below is explicitly tagged by how it was verified:
- **[Desktop Live]:** Executed inside the compiled standalone `target/release/photoagent-desktop.exe` (`custom-protocol`, no Vite dev server) against the user's real 3,938-item library and inspected visually via Windows screen captures.
- **[Hardware / Real-Disk / GPU]:** Executed via `cargo run -p photoagent-catalogue --example ghi_acceptance --release` on real NTFS files, real EXIF bytes, real SQLite WAL persistence, and the real `models/clip_vit_b32` ONNX model on GTX 1050 3 GB.
- **[Automated Unit/Integration]:** `cargo test --workspace` (all 12 crates) and `vitest run`.
- **[Not Verified]:** Items requiring physical removable USB/SD hardware removal, disk-full simulation, or interactive native OS dialogs.

---

## 2. Defects Discovered & Fixed During Acceptance

1. **Collage `center_crop_fill` black-bar fill bug on small images ([Desktop Live] visual discovery):**
   - *Symptom:* In `desktop_collage_preview.png`, `kitten.png` (smaller than the collage cell) showed black bars on the bottom and right inside its white frame because `simd_resize_rgb8` skips upscaling when `w <= max_dim && h <= max_dim`.
   - *Fix:* Updated `center_crop_fill` in `crates/thumbnails/src/creative.rs` to resize to exact covering `(rw, rh)` via `image::imageops::resize(..., FilterType::Triangle)` and verified visually in `desktop_collage_preview_fixed.png` plus a small-image unit assertion.
2. **Header `Size` slider overlapping `CreativePanel` ([Desktop Live] visual discovery):**
   - *Symptom:* `showGridToolbar` stayed `true` on `navView === 'create'`, causing the wrapped `Size 100` toolbar row to collide with `Collage Maker (4 selected)`.
   - *Fix:* Excluded `navView !== 'create'` from `showGridToolbar` in `src/main.tsx` and added `overflowY: 'auto', flex: 1, minHeight: 0` to `CreativePanel.tsx`.
3. **Interrupted import idempotency gap before manifest commit:**
   - *Fix:* Seeded `seen_hashes` in `crates/filesystem/src/import.rs` by scanning `dest_dir` for existing SHA-256 digests so repeating an interrupted import skips already-copied files even without `import_manifests` rows.
4. **Smart Album criteria truncation on click:**
   - *Fix:* Restored `tag`, `min_rating`, `recent_days`, `geotagged_only`, `hidden_only`, `favourites_only`, and `media_kind` in `src/main.tsx` so Smart Albums dynamically re-evaluate full saved criteria against SQLite.
5. **Semantic search model isolation:**
   - *Fix:* Filtered `Catalogue::semantic_search` by `WHERE me.model=? AND me.dim=?` (`"clip-vit-b32"`) instead of `dim` alone.
6. **Cancellation wiring for HTML gallery export & import:**
   - *Fix:* Wired `intel_cancel_flag(..., "creative_export", true)` and `supervisor.register(...)` in `src-tauri/src/main.rs` plus a `Cancel Export` button in `CreativePanel.tsx`.

---

## 3. Acceptance Results by Milestone

### Milestone G — Creative Export
| Check | Type | Result | Details |
|---|---|---|---|
| Desktop launch (`photoagent-desktop.exe`, standalone offline) | **[Desktop Live]** | **Passed** | Loaded 3,938-item library cleanly (`AppRSS=45.9 MB`, `WebView2=351.9 MB`) |
| 4-photo live Collage Render Preview in desktop UI | **[Desktop Live]** | **Passed** | `desktop_collage_preview_fixed.png` verified crisp 2×2 framed grid, zero black gaps, zero header overlap |
| All 3 layouts (`Grid`, `Mosaic`, `Pile`) × 4 papers (`Letter`, `A4`, `Square`, `Wide16x9`) | **[Hardware / Real-Disk]** | **Passed** | 12 collision-safe JPEGs (`acc_collage.jpg`..`acc_collage_11.jpg`), dims `1800x1400`, `1860x1315`, `1600x1600`, `1920x1080` |
| EXIF Orientation=6 handling & source preservation | **[Hardware / Real-Disk]** | **Passed** | Verified original `exif_orient6.jpg` SHA-256 unchanged (`orig == after`) |
| Standalone HTML gallery offline + folder move | **[Hardware / Real-Disk]** | **Passed** | 5 photos exported (`index.html`, `media/`, `thumbs/`) in `36.9 ms`; zero `http://`/`https://` links; moved folder intact |
| Cancellation during large export | **[Automated Unit/Integration]** | **Passed** | `exports_standalone_html_gallery_and_supports_cancel` (`0` exported when cancelled) |

### Milestone H — Import & Sharing
| Check | Type | Result | Details |
|---|---|---|---|
| Mixed image/video import + SHA-256 duplicate skip | **[Hardware / Real-Disk]** | **Passed** | `5` images + `1` `.mp4` imported, `1` duplicate skipped (`91.7 ms`); source files untouched |
| Interrupted import recovery & repeat idempotency | **[Hardware / Real-Disk]** | **Passed** | Second `import_from_folder` with empty `existing_hashes` skipped all `7` files (`imported=0, skipped_dup=7`) |
| Resized Share JPEG preparation | **[Hardware / Real-Disk]** | **Passed** | `prepare_share_export` wrote `5` resized JPEGs in `share_out` without touching originals |
| Physical USB drive / SD card unplug mid-import | **[Not Verified]** | **Unverified** | No removable USB/SD drive (`DriveType=2`) attached on this workstation |
| Destination disk exhaustion (`ENOSPC`) | **[Not Verified]** | **Unverified** | Not simulated on live volumes |
| Live OS folder picker & `mailto:` draft launch | **[Not Verified]** | **Unverified** | Requires interactive user click inside Windows shell |

### Milestone I — Semantic Search & Smart Albums
| Check | Type | Result | Details |
|---|---|---|---|
| Live CLIP ViT-B/32 tagging + embedding persistence | **[Hardware / GPU]** | **Passed** | `models/clip_vit_b32` tagged & persisted 512-d vectors for 3 images in `1444.8 ms` (`GTX 1050`: `1144 MiB` used / `1928 MiB` free) |
| Relevant vs irrelevant semantic query + restart persistence | **[Hardware / GPU]** | **Passed** | Reopened SQLite: `"a black and white document page with text lines"` (`786.6 ms` cold text model load) ranked `text_page.jpg` #1 (`0.289`); `"astronaut riding a dinosaur on mars"` returned `0` hits at `>= 0.25`; model filter `"other-model-v2"` returned `0` |
| Desktop `AI Search: On` text encoder execution | **[Desktop Live]** | **Observed** | Typing `"kitten"` initialized `text_model_quantized.onnx` cleanly in logs (`41.4 MB` BFCArena); returned 0 hits because pre-v17 library has 0 persisted `media_embeddings` until `Classify Photos (GPU)` is re-run |
| Smart Album evaluation mode | **[Code / Automated]** | **Verified Dynamic** | Stores `MediaQuery` JSON (`smart_albums.query_json`) and dynamically re-queries SQLite (not static ID snapshots) |
| Semantic vs filename/OCR search comparison on full 3,938 library | **[Not Verified]** | **Unverified** | Requires running `Classify Photos (GPU)` across the 3,938-item library first |

---

## 4. Performance & Hardware Summary

| Metric | Measured Value |
|---|---|
| **Collage export (`Grid`/`Mosaic`/`Pile`)** | `85.8 ms` – `182.2 ms` per `1800×1400` / `1920×1080` / `1600×1600` JPEG |
| **HTML gallery export (5 photos)** | `36.9 ms` |
| **Import + SHA-256 verify + copy (6 unique, 1 dup)** | `91.7 ms` |
| **CLIP ViT-B/32 image embedding (3 images)** | `1444.8 ms` |
| **CLIP text query encode + SQLite cosine search (cold)** | `786.6 ms` |
| **Acceptance process RSS (`ghi_acceptance.exe`)** | `171.4 MB` |
| **Desktop main window RSS (`photoagent-desktop.exe`)** | `45.9 MB` host + `351.9 MB` WebView2 |
| **GPU VRAM (`NVIDIA GeForce GTX 1050 3072 MiB`)** | `1144 MiB` used / `1928 MiB` free |

---

## 5. Desktop Screenshots Captured

- Main desktop window (`3,938` library items, `Import`, `Create & Export`, `AI Search`, `+ Smart`): `C:\Users\kprat\.gemini\antigravity\brain\62e9902e-72b0-45d2-bdd5-04e3624fdadd\desktop_main.png`
- Create & Export panel (`Collage Maker`, `HTML Gallery`, `OS Share & Email Draft`): `C:\Users\kprat\.gemini\antigravity\brain\62e9902e-72b0-45d2-bdd5-04e3624fdadd\desktop_create.png`
- Fixed 4-photo live Collage Preview (`kitten.png` upscaled edge-to-edge, zero header overlap): `C:\Users\kprat\.gemini\antigravity\brain\62e9902e-72b0-45d2-bdd5-04e3624fdadd\desktop_collage_preview_fixed.png`
- Desktop `AI Search: On` (`"kitten"`): `C:\Users\kprat\.gemini\antigravity\brain\62e9902e-72b0-45d2-bdd5-04e3624fdadd\desktop_ai_search.png`

---

## 6. Final Acceptance Status

- **Milestone G (Creative Export):** Accepted for desktop offline usage (live Collage Preview verified; batch export & moved HTML gallery verified on real NTFS).
- **Milestone H (Import & Sharing):** Conditionally accepted on local NTFS folders (idempotent recovery, duplicate skip, and source integrity verified on real disks); **physical USB/SD card unplugging, `ENOSPC`, and `mailto:` handoff remain unverified until manual hardware testing**.
- **Milestone I (Semantic Search & Smart Albums):** Conditionally accepted (live GTX 1050 CLIP embedding + query ranking + dynamic Smart Albums verified); **full-library semantic ranking comparison awaits re-running `Classify Photos (GPU)` to backfill `media_embeddings` for pre-v17 libraries**.
