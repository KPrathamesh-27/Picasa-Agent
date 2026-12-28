# PhotoAgent — V3 UI Readiness

The V2.5 desktop shell (`Activity Bar` + `Grouped Sidebar` + `Unified Toolbar` + `Main Viewport` + `24px StatusBar`) is structured so **V3 general-purpose file management** can plug in incrementally without restructuring the layout.

---

## 1. Navigation Slots Prepared

| Group | V2.5 Operational Views | V3 Planned Slots (Clearly Badged, Non-Operational) |
|---|---|---|
| **Library** | All Photos, Timeline, Recently Added, Folders | All Files, Documents, Audio, Archives, Projects |
| **Collections** | Albums, Smart Albums, Favourites, Hidden (filter) | Rule-based Smart Collections |
| **Tools** | Create & Export, Import, AI Search, Organiser, Backup, Processes | Organisation Rules, Folder Templates, Pending Review, Operation History |
| **System** | Managed Folders (Roots / Watch / Relocate), Theme, Scale | Storage Insights, Large Files, Cleanup Recommendations |

No V3 slot fetches fake data or pretends to be interactive. Planned items are displayed solely inside a subtle read-only `PLANNED (V3)` indicator group so users and contributors can see the intended direction honestly.

---

## 2. Reusable Components Ready for V3

- **`StatusBar` (`src/components/StatusBar.tsx`):** Already accepts live counts, active view label, selection summary, and background task status click-through. Ready to display V3 indexing/storage insights.
- **`EmptyState` (`src/components/EmptyState.tsx`):** Reusable across future empty rule lists, excluded files, or unindexed drives.
- **Unified `SelectionDescriptor` (`src/lib/pagedWindow.ts`):** Compact all-matching-with-exclusions model works identically for general file lists as well as media grids.
- **Design Tokens (`src/styles.css`):** Crisp 1px borders, tabular numerals, compact row density, and dual dark/light themes require zero rework for V3 table/list views.
