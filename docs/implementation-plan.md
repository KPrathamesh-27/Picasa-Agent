# Implementation plan

1. **Milestone 1 — foundation (current):** establish the Tauri workspace, safe root selection, read-only indexing, SQLite catalogue, cached thumbnails, and virtualised grid. Prove it with generated-fixture tests before any real folder is selected.
2. **Milestone 2 — browsing:** incremental scan state and watchers, timeline/folder queries, viewer, EXIF integration, search, favourites, and database-backed virtual albums.
3. **Milestone 3 — backups:** manifest-backed, dry-run-first exports with atomic copy, verification, cancellation, and resume.
4. **Milestone 4 — intelligence:** perceptual hashes, duplicate groups, OCR, rules-first classification, then opt-in local model evaluation.
5. **Milestone 5 — organiser:** proposed move plans, user review, audit trail, and reversible execution.
6. **Milestone 6 — hardening:** benchmark corpus, migration/recovery tests, packaging, accessibility pass, and documented measured performance.

No milestone will scan a drive, alter originals, or run a backup without a direct user action in the desktop interface.
