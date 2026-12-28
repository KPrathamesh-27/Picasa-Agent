# PhotoAgent V2.5 — Design System

Inspired by **RustyFiles**, Windows 11 File Explorer, Adobe Bridge, and Linear: minimal, desktop-native, information-dense, restrained color, crisp 1px hairlines, and tabular numbers.

---

## 1. Color Tokens (`src/styles.css`)

| Token | Dark Theme | Light Theme | Purpose |
|---|---|---|---|
| `--md-surface` | `#0f1115` | `#ffffff` | Main canvas / viewport background |
| `--md-surface-container-low` | `#14171d` | `#f7f8fa` | Sidebar, activity bar, status bar |
| `--md-surface-container` | `#1a1e26` | `#f1f3f5` | Toolbars, elevated cards, inspector panes |
| `--md-surface-container-high` | `#232833` | `#e6e9ee` | Hover states, active pills, input fills |
| `--md-on-surface` | `#e6e8ee` | `#1a1d21` | Primary text |
| `--md-on-surface-variant` | `#9aa2b1` | `#5b6270` | Secondary labels, metadata, timestamps |
| `--md-outline-variant` | `#262b36` | `#d8dde4` | 1px crisp structural hairlines |
| `--md-primary` | `#6ea8fe` | `#1a66d9` | Single restrained accent (active state, focus ring, primary action) |
| `--md-danger` | `#e05a5a` | `#c62828` | Destructive actions & errors |
| `--md-success` | `#3fb950` | `#1e7e34` | Completed / verified / watch active states |
| `--md-warning` | `#d29922` | `#b7791f` | Paused / degraded / pending review states |

---

## 2. Spacing, Radii & Typography

- **Base Font:** `13px / 1.4` (`'Inter', 'Segoe UI', system-ui, sans-serif`) — compact desktop-native readability.
- **Numerals:** `font-variant-numeric: tabular-nums` on counts, sizes, timestamps, and progress percentages.
- **Spacing Scale:** `--sp-1: 4px`, `--sp-2: 8px`, `--sp-3: 12px`, `--sp-4: 16px`, `--sp-5: 20px`.
- **Border Radii:** `--r-sm: 4px` (inputs, compact buttons), `--r-md: 6px` (tiles, nav items, toolbar controls), `--r-lg: 8px` (panels, preview frames).
- **Focus:** `2px solid var(--md-primary)` with `outline-offset: 1px` on `:focus-visible`.

---

## 3. Layout Architecture

```text
+----+------------------+----------------------------------------+
|    | Sidebar (232px)  | Top Toolbar (single/compact row)       |
|Act |  - LIBRARY       +----------------------------------------+
|Bar |  - COLLECTIONS   |                                        |
|48px|  - TOOLS         |   Virtualized Main Content Viewport    |
|    |  - SYSTEM        |   (or 2-Pane Studio / Lightbox)        |
|    |  - V3 (Planned)  |                                        |
+----+------------------+----------------------------------------+
| StatusBar (24px): Library count | Selection | Active Task | EP |
+----------------------------------------------------------------+
```

---

## 4. Shared Components

| Component | File | Purpose |
|---|---|---|
| `StatusBar` | `src/components/StatusBar.tsx` | Persistent 24px bottom desktop status strip (total items, active view, selection count, live background task click-through) |
| `EmptyState` | `src/components/EmptyState.tsx` | Compact, actionable empty/no-results/model-missing state with optional CTA |
| `CreativePanel` | `src/components/CreativePanel.tsx` | 2-pane studio (controls left, dominant live collage preview right, HTML gallery & share export) |
| `FolderTree` | `src/components/FolderTree.tsx` | Collapsible keyboard-accessible directory tree |
| `BreadcrumbBar` | `src/components/BreadcrumbBar.tsx` | Interactive path bar with sibling dropdown |
| `PhotoViewer` | `src/components/PhotoViewer.tsx` | Full-screen viewer, video player, Properties / Edit / Location inspector |
