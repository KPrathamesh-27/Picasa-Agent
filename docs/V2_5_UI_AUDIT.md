# PhotoAgent V2.5 — UI Audit & Route Inventory

**Date:** 2026-12-28  
**Branch:** `dev`  
**Source Inspected:** `src/main.tsx`, `src/types.ts`, `src/styles.css`, `src/lib/tauri.ts`, `src/components/*`

---

## 1. Existing Frontend File Inventory

| File | Size | Role |
|---|---|---|
| `src/main.tsx` | ~79 KB | Monolithic app shell, activity bar, sidebar panels, top toolbar, virtualized grid, context menu, selection bar, keyboard shortcuts |
| `src/styles.css` | ~39 KB | Dark/light `--md-*` CSS custom properties, layout, component styles |
| `src/types.ts` | ~11 KB | `NavView`, `Media`, `MediaDetail`, `Album`, `SmartAlbum`, `CollageOptions`, `ImportReport`, `SemanticSearchHit` |
| `src/lib/tauri.ts` | ~8 KB | Typed Tauri IPC wrappers |
| `src/components/FolderTree.tsx` | ~5 KB | Hierarchical collapsible folder tree |
| `src/components/BreadcrumbBar.tsx` | ~3 KB | Interactive breadcrumb path with sibling dropdown |
| `src/components/PhotoViewer.tsx` | ~30 KB | Full-screen lightbox, video player, Properties/Edit/Location tabs |
| `src/components/LocationMap.tsx` | ~3 KB | Cached OpenStreetMap tile preview |
| `src/components/CreativePanel.tsx` | ~8 KB | Collage Maker, Standalone HTML Gallery Exporter, OS Share & Email Draft |
| `src/components/IntelligencePanel.tsx` | ~18 KB | People, Face clustering, Merge suggestions, Duplicates, Similar, Categories |
| `src/components/OrganiserPanel.tsx` | ~32 KB | 5-stage AI Folder Structure Designer |
| `src/components/BackupManager.tsx` | ~11 KB | Backup profiles, planning, execution, history |
| `src/components/ProcessesView.tsx` | ~7 KB | Background task progress & cancel view |

---

## 2. Complete Route & View Inventory (`NavView` & `activityTab`)

**Activity Bar Tabs (`activityTab`):** `library`, `folders`, `albums`, `intelligence`, `backup`, `roots` (Settings/Managed Folders), plus bottom Processes toggle.

| `NavView` | Current Purpose | Visual / Usability Issues Found | Proposed V2.5 Improvement |
|---|---|---|---|
| `all` | Main virtualized photo & video gallery | Cluttered top bar (`Search` + `AI Search` + `+ Smart` + filter + sort + scale + slider wrapping across two rows) | Compact RustyFiles-style unified toolbar + clear **StatusBar** at bottom with item count, selection count, and live task indicator |
| `timeline` | Date-grouped gallery | Good core virtualization; shares toolbar clutter | Keep virtualized timeline; benefit from refined tile styling & unified toolbar |
| `recent` | Last 30 days media | Shares `all` toolbar | Clear view badge + consistent empty state |
| `favourites` | Starred media | Shows count in sidebar | Consistent count pill & empty state |
| `folders` | Physical folder browser with `FolderTree` + `BreadcrumbBar` | Solid tree UX; root controls mixed inside `roots` tab | Consistent desktop row density, sharper borders, compact tree spacing |
| `album` | Virtual album view | Inline rename/delete buttons sit tightly next to album name | Cleaner hover-reveal actions + Smart Albums grouped clearly in Collections |
| `create` | Collage Maker, HTML Gallery, OS Share & Email Draft | Raw inline styles (`style={{ padding: 16 }}`), controls cramped horizontally | Structured 2-column desktop studio layout: compact controls sidebar on left, prominent live preview canvas on right |
| `people` | Face clusters & merge suggestions | Functional; toolbar hides cleanly | Retain backend logic; sharpen card/border density via shared tokens |
| `duplicates` / `similar` | Exact SHA-256 & perceptual dHash groups | Functional | Retain logic; align spacing & surfaces with design tokens |
| `screenshots` / `documents` | Classified categories | Shares grid | Retain; consistent filter pills & empty states |
| `organiser` | 5-stage AI Folder Structure Designer | Complex 3-pane tool | Keep intact; inherit tightened desktop tokens |
| `backup` | Incremental verified backup manager | Functional | Keep intact; inherit tightened desktop tokens |
| `processes` | Background task monitor | Clear progress cards | Inherit surface/border tokens + quick access from bottom `StatusBar` |

---

## 3. Existing Modals, Menus & Shortcuts

- **Overlays / Menus:** `PhotoViewer` (full-screen lightbox with `Properties`, `Edit`, `Location` tabs), card right-click `contextMenu`, floating selection bar, inline album creation/rename input, bottom-right background task toast.
- **Keyboard Shortcuts Currently Wired (`src/main.tsx`):** `/` (focus search), `Escape` (close menu/clear), `ArrowLeft/Right/Up/Down` (grid nav), `Enter`/`Space` (open viewer), `F` (toggle favourite).
- **Missing Standard Desktop Shortcuts:** `Ctrl+A` (select all matching), `Ctrl+F` (focus search), `Ctrl+I` (open Properties inspector for focused item), `Delete` (context-sensitive hide with confirmation when items selected).
- **Missing Persistent Shell Chrome:** No bottom **StatusBar** showing total indexed items, active selection count, current view/filter, and live background task summary.

---

## 4. Prioritised V2.5 Changes

1. Add centralized desktop-native design tokens (spacing, typography, radii, status colors, compact density) to `src/styles.css` supporting both dark and light themes.
2. Add reusable **`StatusBar`** (`src/components/StatusBar.tsx`) and **`EmptyState`** (`src/components/EmptyState.tsx`) components to replace ad-hoc inline empty paragraphs and surface real-time library/selection/task status.
3. Upgrade **`CreativePanel.tsx`** to a balanced desktop studio layout (controls pane left, dominant live collage preview right, structured export/share sections with zero raw inline box soup).
4. Add consistent desktop shortcuts (`Ctrl+A`, `Ctrl+F`, `Ctrl+I`) in `src/main.tsx` without conflicting with `/` or text inputs.
5. Prepare the sidebar hierarchy with clearly labeled **Library / Collections / Tools / System** groupings and a subtle, honest **Planned (V3)** disclosure section (non-interactive, no fake data) documenting future general-purpose file manager views.
