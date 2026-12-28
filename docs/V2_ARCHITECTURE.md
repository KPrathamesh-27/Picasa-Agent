# PhotoAgent v2 — Architecture (Milestone B)

## 1. Three-Tier Thumbnail Engine (`crates/thumbnails`)
- **L1 (`ThumbnailCacheL1`):** Bounded in-memory LRU byte cache (default 64 MB cap) storing rendered JPEG bytes keyed by `(file_id, modified_at, RENDER_VERSION)`. Tracks hits, misses, dedup skips, cancelled requests, and average decode latency (`ThumbnailMetrics`).
- **L2 (Disk + SQLite):** 2-level sharded JPEG cache (`$APPDATA/thumbnails/<xx>/<yy>/<key>.jpg`) indexed by `thumbnails` table with LRU disk cap (`2 GB`).
- **L3 (Async Decode Pool):** `zune-jpeg` reduced-IDCT + `fast_image_resize` SIMD + FFmpeg video keyframe extraction.
- **Request Control:**
  - **Deduplication:** Concurrent requests for the same `(key)` coalesce via an `in_flight` set.
  - **Cancellation:** Monotonic `cancel_generation` aborts obsolete viewport requests before decode.
  - **Fast-Scroll Mode:** `fast_scroll` flag skips L3 decodes during high-velocity scrolling and resumes when the viewport settles.

## 2. Unified Gallery & Persistent Selection Tray (`src/main.tsx`)
- Preserves bounded 5-page (`<= 500` items) sliding `PagedWindowState` and `SelectionState` (`explicit` / `all_matching` with exclusions).
- **Selection Tray:** Floating bottom action bar visible whenever `hasAnySelection(selection)` is true, enabling Add to Album, Hide/Unhide, and Clear across paginated/evicted pages without materializing 100k IDs.
- **Filters & Scaling:** Adds `Geotagged` and `Hidden` filter pills plus persistent UI scaling (`90%`, `100%`, `115%`, `125%`).
