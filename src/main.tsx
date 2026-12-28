import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { convertFileSrc } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import { useVirtualizer } from '@tanstack/react-virtual';
import { formatBytes, formatItemCount, formatMonthHeader } from './library';
import { isTauriRuntime, tauriApi } from './lib/tauri';
import { PhotoViewer } from './components/PhotoViewer';
import { BackupManager } from './components/BackupManager';
import { CreativePanel } from './components/CreativePanel';
import { EmptyState } from './components/EmptyState';
import { StatusBar } from './components/StatusBar';
import { OrganiserPanel } from './components/OrganiserPanel';
import { DuplicatesView, PeopleView } from './components/IntelligencePanel';
import { ProcessesView, computeEtaLabel } from './components/ProcessesView';
import { FolderTree } from './components/FolderTree';
import { BreadcrumbBar } from './components/BreadcrumbBar';
import type {
  Album,
  CategoryCount,
  FilterPill,
  Folder,
  IntelligenceProgress,
  Media,
  NavView,
  Root,
  SemanticSearchHit,
  SmartAlbum,
  SortBy,
  ThemeMode,
  ThumbnailUpdate,
} from './types';
import './styles.css';

import {
  MAX_RETAINED_PAGES,
  PAGE_SIZE,
  applyInitialPage,
  appendWindowPage,
  buildSelectionDescriptorPayload,
  createPagedWindow,
  cursorFromMedia,
  emptySelection,
  flattenWindow,
  formatSelectionLabel,
  hasAnySelection,
  isItemSelected,
  prependWindowPage,
  selectAllMatching,
  selectRangeItems,
  toggleSelectionItem,
  windowEndPage,
  windowStartPage,
  type PageCursor,
  type PagedWindowState,
  type SelectionState,
} from './lib/pagedWindow';

type GridRow =
  | { kind: 'header'; key: string; label: string; count: number }
  | { kind: 'items'; key: string; items: { media: Media; index: number }[] };

type ContextMenuState = {
  x: number;
  y: number;
  media: Media;
  index: number;
} | null;

function Grid({
  items,
  thumbSize,
  timelineMode,
  selection,
  focusedIndex,
  hasMore,
  hasPrev,
  windowStartItem,
  onColumnsChange,
  onLoadMore,
  onLoadPrev,
  onOpenViewer,
  onCardClick,
  onCardContextMenu,
  onToggleSelect,
  onToggleFavourite,
}: {
  items: Media[];
  thumbSize: number;
  timelineMode: boolean;
  selection: SelectionState;
  focusedIndex: number | null;
  hasMore: boolean;
  hasPrev: boolean;
  windowStartItem: number;
  onColumnsChange: (cols: number) => void;
  onLoadMore: () => void;
  onLoadPrev: () => void;
  onOpenViewer: (index: number) => void;
  onCardClick: (e: React.MouseEvent, index: number, id: string) => void;
  onCardContextMenu: (e: React.MouseEvent, media: Media, index: number) => void;
  onToggleSelect: (id: string, index: number, shiftKey: boolean) => void;
  onToggleFavourite: (id: string, nextValue: boolean) => void;
}) {
  const parent = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(900);

  useEffect(() => {
    const el = parent.current;
    if (!el) return;
    setWidth(el.clientWidth || 900);
    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) {
        if (entry.contentRect.width > 0) {
          setWidth(entry.contentRect.width);
        }
      }
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const gap = 12;
  const columns = Math.max(1, Math.floor((width - 48 + gap) / (thumbSize + gap)));

  useEffect(() => {
    onColumnsChange(columns);
  }, [columns, onColumnsChange]);

  const gridRows: GridRow[] = useMemo(() => {
    if (!timelineMode) {
      const out: GridRow[] = [];
      for (let i = 0; i < items.length; i += columns) {
        out.push({
          kind: 'items',
          key: `row-${i}`,
          items: items.slice(i, i + columns).map((media, offset) => ({
            media,
            index: i + offset,
          })),
        });
      }
      return out;
    }

    const groups = new Map<string, { media: Media; index: number }[]>();
    items.forEach((media, index) => {
      const ts = media.capture_at ?? Number(media.modified_at);
      const label = formatMonthHeader(ts);
      const list = groups.get(label);
      if (list) list.push({ media, index });
      else groups.set(label, [{ media, index }]);
    });

    const out: GridRow[] = [];
    for (const [label, groupItems] of groups.entries()) {
      out.push({ kind: 'header', key: `hdr-${label}`, label, count: groupItems.length });
      for (let i = 0; i < groupItems.length; i += columns) {
        out.push({
          kind: 'items',
          key: `grp-${label}-${i}`,
          items: groupItems.slice(i, i + columns),
        });
      }
    }
    return out;
  }, [items, columns, timelineMode]);

  const rowHeight = thumbSize + 40;
  const rows = useVirtualizer({
    count: gridRows.length,
    getScrollElement: () => parent.current,
    estimateSize: (idx) => (gridRows[idx]?.kind === 'header' ? 38 : rowHeight),
    overscan: 4,
  });

  useEffect(() => {
    if (focusedIndex === null) return;
    const rowIdx = gridRows.findIndex(
      (r) => r.kind === 'items' && r.items.some((it) => it.index === focusedIndex),
    );
    if (rowIdx >= 0) {
      rows.scrollToIndex(rowIdx, { align: 'auto' });
    }
  }, [focusedIndex, gridRows, rows]);

  const virtualRows = rows.getVirtualItems();
  const [scrolling, setScrolling] = useState(false);

  useEffect(() => {
    const el = parent.current;
    if (!el) return;
    let timer: number | undefined;
    const onScroll = () => {
      setScrolling(true);
      void tauriApi.setThumbnailFastScroll(true);
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        setScrolling(false);
        void tauriApi.setThumbnailFastScroll(false);
      }, 160);
    };
    el.addEventListener('scroll', onScroll, { passive: true });
    return () => {
      el.removeEventListener('scroll', onScroll);
      window.clearTimeout(timer);
      void tauriApi.setThumbnailFastScroll(false);
    };
  }, []);

  const topVisibleDate = useMemo(() => {
    for (const v of virtualRows) {
      const r = gridRows[v.index];
      if (!r) continue;
      if (r.kind === 'header') return r.label;
      const first = r.items[0]?.media;
      if (first) {
        return formatMonthHeader(first.capture_at ?? Number(first.modified_at));
      }
    }
    return null;
  }, [virtualRows, gridRows]);

  useEffect(() => {
    if (scrolling) return;
    const missingVisible: string[] = [];
    for (const v of virtualRows) {
      const r = gridRows[v.index];
      if (!r || r.kind !== 'items') continue;
      for (const it of r.items) {
        if (!it.media.thumbnail_path) {
          missingVisible.push(it.media.id);
        }
      }
    }
    if (missingVisible.length > 0) {
      void tauriApi.prioritizeThumbnails(missingVisible.slice(0, 64));
    }
  }, [virtualRows, gridRows, scrolling]);

  const prevStartItemRef = useRef(windowStartItem);
  useLayoutEffect(() => {
    const el = parent.current;
    const prevStart = prevStartItemRef.current;
    prevStartItemRef.current = windowStartItem;
    if (!el || prevStart === windowStartItem) return;
    const deltaItems = windowStartItem - prevStart;
    const deltaRows = Math.round(deltaItems / Math.max(1, columns));
    el.scrollTop = Math.max(0, el.scrollTop - deltaRows * rowHeight);
  }, [windowStartItem, columns, rowHeight]);

  useEffect(() => {
    if (virtualRows.length === 0) return;
    const lastRow = virtualRows[virtualRows.length - 1];
    if (hasMore && lastRow && lastRow.index >= gridRows.length - 4) {
      onLoadMore();
    }
    const firstRow = virtualRows[0];
    if (hasPrev && firstRow && firstRow.index <= 2) {
      onLoadPrev();
    }
  }, [hasMore, hasPrev, onLoadMore, onLoadPrev, gridRows.length, virtualRows]);

  return (
    <div className="grid-container">
      {scrolling && topVisibleDate && items.length > 24 && (
        <div className="date-scrubber" aria-hidden="true">
          {topVisibleDate}
        </div>
      )}
      <div ref={parent} className="grid-scroll">
        <div style={{ height: rows.getTotalSize(), position: 'relative' }}>
          {virtualRows.map((vrow) => {
            const row = gridRows[vrow.index];
            if (!row) return null;
            if (row.kind === 'header') {
              return (
                <div
                  className="timeline-header"
                  key={row.key}
                  style={{ transform: `translateY(${vrow.start}px)` }}
                >
                  <strong>{row.label}</strong>
                  <span>{formatItemCount(row.count)}</span>
                </div>
              );
            }
            return (
              <div
                className="grid-row"
                key={row.key}
                style={{
                  transform: `translateY(${vrow.start}px)`,
                  gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
                }}
              >
                {row.items.map(({ media, index }) => {
                  const selected = isItemSelected(selection, media.id);
                  const focused = focusedIndex === index;
                  return (
                    <article
                      className={`card ${selected ? 'selected' : ''} ${focused ? 'focused' : ''}`}
                      key={media.id}
                      onClick={(e) => onCardClick(e, index, media.id)}
                      onDoubleClick={() => onOpenViewer(index)}
                      onContextMenu={(e) => onCardContextMenu(e, media, index)}
                    >
                      <div className="thumb-wrap" style={{ height: `${thumbSize}px` }}>
                        {media.thumbnail_path ? (
                          <img
                            loading="lazy"
                            decoding="async"
                            src={convertFileSrc(media.thumbnail_path)}
                            alt={media.filename}
                          />
                        ) : (
                          <div className="no-thumb">{media.mime_type}</div>
                        )}
                        {media.mime_type.startsWith('video/') && (
                          <span className="badge">
                            {media.duration_ms != null
                              ? `${Math.floor(media.duration_ms / 60000)}:${String(Math.floor((media.duration_ms % 60000) / 1000)).padStart(2, '0')}`
                              : 'VIDEO'}
                          </span>
                        )}
                        {media.rating > 0 && <span className="rating-badge">{'★'.repeat(media.rating)}</span>}
                        <button
                          type="button"
                          className={`card-check ${selected ? 'checked' : ''}`}
                          onClick={(e) => {
                            e.stopPropagation();
                            onToggleSelect(media.id, index, e.shiftKey);
                          }}
                          title="Select (Shift+Click for range)"
                        >
                          {selected ? '✓' : ''}
                        </button>
                        <button
                          type="button"
                          className={`card-fav ${media.is_favourite ? 'on' : ''}`}
                          onClick={(e) => {
                            e.stopPropagation();
                            onToggleFavourite(media.id, !media.is_favourite);
                          }}
                          title="Favourite (F)"
                        >
                          {media.is_favourite ? '★' : '☆'}
                        </button>
                      </div>
                      <span className="card-name" title={media.path}>
                        {media.filename}
                      </span>
                    </article>
                  );
                })}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}

type ActivityTab = 'library' | 'folders' | 'albums' | 'intelligence' | 'backup' | 'roots';

function App() {
  const [roots, setRoots] = useState<Root[]>([]);
  const [folders, setFolders] = useState<Folder[]>([]);
  const [albums, setAlbums] = useState<Album[]>([]);
  const [tags, setTags] = useState<CategoryCount[]>([]);
  const [favCount, setFavCount] = useState(0);
  const [mediaWindow, setMediaWindow] = useState<PagedWindowState>(() => createPagedWindow(0));
  const hasMore = mediaWindow.hasMore;
  const hasPrev = windowStartPage(mediaWindow) > 0;
  const loadingMore = useRef(false);
  const requestGenRef = useRef(0);

  const [navView, setNavView] = useState<NavView>('all');
  const [filterPill, setFilterPill] = useState<FilterPill>('all');
  const [selectedTag, setSelectedTag] = useState<string | null>(null);
  const [selectedFolder, setSelectedFolder] = useState<string | null>(null);
  const [selectedAlbumId, setSelectedAlbumId] = useState<string | null>(null);
  const [selectedPerson, setSelectedPerson] = useState<{ id: string; name: string | null } | null>(
    null,
  );
  const [smartAlbums, setSmartAlbums] = useState<SmartAlbum[]>([]);
  const [aiSearchMode, setAiSearchMode] = useState(false);
  const [semanticHits, setSemanticHits] = useState<SemanticSearchHit[] | null>(null);
  const [search, setSearch] = useState('');

  useEffect(() => {
    if (!aiSearchMode || !search.trim()) {
      setSemanticHits(null);
      return;
    }
    let active = true;
    const timer = window.setTimeout(() => {
      void tauriApi.semanticSearch(search.trim(), 80).then((hits) => {
        if (active) setSemanticHits(hits);
      });
    }, 250);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [aiSearchMode, search]);

  const media = useMemo(() => {
    if (aiSearchMode && semanticHits) return semanticHits.map((h) => h.media);
    return flattenWindow(mediaWindow);
  }, [mediaWindow, aiSearchMode, semanticHits]);
  const [sortBy, setSortBy] = useState<SortBy>('date_desc');
  const [thumbSize, setThumbSize] = useState(156);
  const [gridColumns, setGridColumns] = useState(5);

  const [selection, setSelection] = useState<SelectionState>(() => emptySelection());
  const [lastSelectedIdx, setLastSelectedIdx] = useState<number | null>(null);
  const [focusedIndex, setFocusedIndex] = useState<number | null>(null);
  const [contextMenu, setContextMenu] = useState<ContextMenuState>(null);

  const [viewerItems, setViewerItems] = useState<Media[] | null>(null);
  const [viewerIndex, setViewerIndex] = useState<number | null>(null);
  const [classifying, setClassifying] = useState(false);
  const [newAlbumName, setNewAlbumName] = useState('');
  const [showAlbumInput, setShowAlbumInput] = useState(false);
  const [renamingAlbumId, setRenamingAlbumId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState('');

  const [busy, setBusy] = useState(false);
  const [scanProgress, setScanProgress] = useState<number | null>(null);
  const [intelTasks, setIntelTasks] = useState<Record<string, IntelligenceProgress>>({});
  const [tasksCollapsed, setTasksCollapsed] = useState(false);
  const [message, setMessage] = useState('');
  const [toastVisible, setToastVisible] = useState(false);
  const [activityTab, setActivityTab] = useState<ActivityTab>('library');
  const [panelOpen, setPanelOpen] = useState(true);
  const [sidebarOpen, setSidebarOpen] = useState(false);
  const [theme, setTheme] = useState<ThemeMode>(() => {
    const saved = window.localStorage?.getItem('photoagent_theme');
    return saved === 'light' ? 'light' : 'dark';
  });
  const [uiScale, setUiScale] = useState<number>(() => {
    const saved = Number(window.localStorage?.getItem('photoagent_ui_scale'));
    return [90, 100, 115, 125].includes(saved) ? saved : 100;
  });
  const searchRef = useRef<HTMLInputElement>(null);
  const thumbnailRepairStarted = useRef(false);

  const showNotice = useCallback((msg: string) => {
    setMessage(msg);
    setToastVisible(Boolean(msg));
  }, []);

  useEffect(() => {
    if (!toastVisible || !message) return;
    const t = window.setTimeout(() => setToastVisible(false), 4200);
    return () => window.clearTimeout(t);
  }, [toastVisible, message]);

  useEffect(() => {
    document.documentElement.setAttribute('data-theme', theme);
    window.localStorage?.setItem('photoagent_theme', theme);
  }, [theme]);

  useEffect(() => {
    document.documentElement.style.fontSize = `${((uiScale / 100) * 14).toFixed(2)}px`;
    window.localStorage?.setItem('photoagent_ui_scale', String(uiScale));
  }, [uiScale]);

  const buildQuery = useCallback(
    (offset: number, cursor?: PageCursor) => ({
      folder_path: navView === 'folders' ? selectedFolder : null,
      album_id: navView === 'album' ? selectedAlbumId : null,
      favourites_only: navView === 'favourites',
      geotagged_only: filterPill === 'geotagged',
      hidden_only: filterPill === 'hidden',
      include_hidden: filterPill === 'hidden',
      media_kind: filterPill === 'image' ? 'image' : filterPill === 'video' ? 'video' : null,
      category:
        navView === 'screenshots'
          ? 'Screenshots'
          : navView === 'documents'
            ? 'Documents'
            : null,
      person_id: navView === 'people' && selectedPerson ? selectedPerson.id : null,
      min_rating: filterPill === 'five_star' ? 5 : null,
      recent_days: navView === 'recent' || filterPill === 'last_30' ? 30 : null,
      tag: selectedTag,
      search: search.trim() || null,
      sort_by: sortBy,
      cursor_sort_at: cursor?.sort_at ?? null,
      cursor_str: cursor?.str ?? null,
      cursor_str2: cursor?.str2 ?? null,
      cursor_id: cursor?.id ?? null,
      limit: PAGE_SIZE,
      offset: cursor ? null : offset,
    }),
    [navView, filterPill, selectedFolder, selectedAlbumId, selectedPerson, selectedTag, search, sortBy],
  );

  const refreshSidebar = useCallback(async () => {
    const [nextRoots, nextFolders, nextAlbums, nextTags, nextFavs] = await Promise.all([
      tauriApi.listRoots(),
      tauriApi.listFolders(),
      tauriApi.listAlbums(),
      tauriApi.listTags(),
      tauriApi.getFavouritesCount(),
    ]);
    setSmartAlbums(await tauriApi.listSmartAlbums());
    setRoots(nextRoots);
    setFolders(nextFolders);
    setAlbums(nextAlbums);
    setTags(nextTags);
    setFavCount(nextFavs);
  }, []);

  const refreshMedia = useCallback(async () => {
    const gen = ++requestGenRef.current;
    loadingMore.current = false;
    const firstPage = await tauriApi.queryMedia(buildQuery(0));
    if (gen !== requestGenRef.current) return;
    setMediaWindow(applyInitialPage(gen, firstPage, PAGE_SIZE, sortBy));
    setFocusedIndex((prev) => (prev !== null && prev < firstPage.length ? prev : null));
  }, [buildQuery, sortBy]);

  const refreshAll = useCallback(async () => {
    await Promise.all([refreshSidebar(), refreshMedia()]);
  }, [refreshSidebar, refreshMedia]);

  const loadMore = useCallback(async () => {
    if (loadingMore.current || !hasMore) return;
    const gen = requestGenRef.current;
    const nextPageIndex = windowEndPage(mediaWindow) + 1;
    if (nextPageIndex < 0) return;
    loadingMore.current = true;
    try {
      const last = media[media.length - 1];
      const cursor = last ? cursorFromMedia(last, sortBy) : undefined;
      const nextPage = await tauriApi.queryMedia(buildQuery(nextPageIndex * PAGE_SIZE, cursor));
      if (gen !== requestGenRef.current) return;
      setMediaWindow((prev) => {
        if (prev.generation !== gen) return prev;
        return appendWindowPage(prev, nextPageIndex, nextPage, MAX_RETAINED_PAGES, PAGE_SIZE, sortBy).state;
      });
    } finally {
      if (gen === requestGenRef.current) {
        loadingMore.current = false;
      }
    }
  }, [buildQuery, hasMore, media, mediaWindow, sortBy]);

  const loadPrev = useCallback(async () => {
    const startPage = windowStartPage(mediaWindow);
    if (loadingMore.current || startPage <= 0) return;
    const gen = requestGenRef.current;
    const prevPageIndex = startPage - 1;
    loadingMore.current = true;
    try {
      const cursor = mediaWindow.pageCursors[prevPageIndex];
      const prevItems = await tauriApi.queryMedia(buildQuery(prevPageIndex * PAGE_SIZE, cursor));
      if (gen !== requestGenRef.current) return;
      setMediaWindow((prev) => {
        if (prev.generation !== gen) return prev;
        return prependWindowPage(prev, prevPageIndex, prevItems).state;
      });
    } finally {
      if (gen === requestGenRef.current) {
        loadingMore.current = false;
      }
    }
  }, [buildQuery, mediaWindow, sortBy]);

  useEffect(() => {
    void refreshSidebar();
  }, [refreshSidebar]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      void refreshMedia();
    }, 120);
    return () => window.clearTimeout(timer);
  }, [refreshMedia]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const unlistenProgress = listen<number>('scan-progress', (event) => {
      setScanProgress(event.payload);
    });
    const unlistenThumbs = listen<ThumbnailUpdate[]>('thumbnails-updated', (event) => {
      const updates = new Map(event.payload.map((u) => [u.id, u.thumbnail_path]));
      setMediaWindow((prev) => {
        let changed = false;
        const pages = prev.pages.map((p) => {
          let pageChanged = false;
          const items = p.items.map((item) => {
            const thumbPath = updates.get(item.id);
            if (thumbPath && item.thumbnail_path !== thumbPath) {
              pageChanged = true;
              return { ...item, thumbnail_path: thumbPath };
            }
            return item;
          });
          if (pageChanged) {
            changed = true;
            return { ...p, items };
          }
          return p;
        });
        return changed ? { ...prev, pages } : prev;
      });
    });
    const unlistenLibrary = listen<number>('library-updated', () => {
      void refreshAll();
    });
    const unlistenIntel = listen<IntelligenceProgress>('intelligence-progress', (event) => {
      const payload = event.payload;
      setIntelTasks((prev) => ({ ...prev, [payload.task]: payload }));
    });
    return () => {
      void unlistenProgress.then((u) => u());
      void unlistenThumbs.then((u) => u());
      void unlistenLibrary.then((u) => u());
      void unlistenIntel.then((u) => u());
    };
  }, [refreshAll]);

  useEffect(() => {
    if (!roots.length || thumbnailRepairStarted.current) return;
    thumbnailRepairStarted.current = true;
    void tauriApi
      .generateMissingThumbnails(selectedFolder)
      .then((repaired) => {
        if (repaired) showNotice(`Recovered ${repaired} cached thumbnails.`);
      })
      .catch((error) => showNotice(`Thumbnail recovery failed: ${String(error)}`));
  }, [roots.length, selectedFolder]);

  useEffect(() => {
    const closeMenu = () => setContextMenu(null);
    window.addEventListener('click', closeMenu);
    return () => window.removeEventListener('click', closeMenu);
  }, []);

  const toggleFavourite = useCallback(async (id: string, nextValue: boolean) => {
    await tauriApi.setFavourite(id, nextValue);
    setMediaWindow((prev) => ({
      ...prev,
      pages: prev.pages.map((p) => ({
        ...p,
        items: p.items.map((m) => (m.id === id ? { ...m, is_favourite: nextValue } : m)),
      })),
    }));
    setFavCount((c) => Math.max(0, c + (nextValue ? 1 : -1)));
  }, []);

  const setRating = useCallback(async (id: string, rating: number) => {
    await tauriApi.setRating(id, rating);
    setMediaWindow((prev) => ({
      ...prev,
      pages: prev.pages.map((p) => ({
        ...p,
        items: p.items.map((m) => (m.id === id ? { ...m, rating } : m)),
      })),
    }));
  }, []);

  // Keyboard navigation on the photo grid + `/` search focus
  useEffect(() => {
    if (viewerIndex !== null) return;
    const onKeyDown = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === 'INPUT' || tag === 'SELECT' || tag === 'TEXTAREA') return;

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
        e.preventDefault();
        searchRef.current?.focus();
        return;
      }
      if (e.key === '/') {
        e.preventDefault();
        searchRef.current?.focus();
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a') {
        if (media.length > 0) {
          e.preventDefault();
          setSelection(selectAllMatching());
        }
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'i') {
        if (focusedIndex !== null && media[focusedIndex]) {
          e.preventDefault();
          setViewerIndex(focusedIndex);
        }
        return;
      }
      if (e.key === 'Escape') {
        setContextMenu(null);
        setSelection(emptySelection());
        setSidebarOpen(false);
        return;
      }
      if (media.length === 0) return;

      const cur = focusedIndex ?? 0;
      if (e.key === 'ArrowRight') {
        e.preventDefault();
        setFocusedIndex(Math.min(media.length - 1, cur + 1));
      } else if (e.key === 'ArrowLeft') {
        e.preventDefault();
        setFocusedIndex(Math.max(0, cur - 1));
      } else if (e.key === 'ArrowDown') {
        e.preventDefault();
        setFocusedIndex(Math.min(media.length - 1, cur + gridColumns));
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        setFocusedIndex(Math.max(0, cur - gridColumns));
      } else if (e.key === ' ' || e.key === 'Enter') {
        if (focusedIndex !== null) {
          e.preventDefault();
          setViewerIndex(focusedIndex);
        }
      } else if ((e.key === 'f' || e.key === 'F') && focusedIndex !== null) {
        const item = media[focusedIndex];
        if (item) void toggleFavourite(item.id, !item.is_favourite);
      } else if (['1', '2', '3', '4', '5'].includes(e.key) && focusedIndex !== null) {
        const item = media[focusedIndex];
        const r = Number(e.key);
        if (item) void setRating(item.id, item.rating === r ? 0 : r);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [viewerIndex, media, focusedIndex, gridColumns, toggleFavourite, setRating]);

  const addRoot = async () => {
    const result = await open({ directory: true, multiple: true, title: 'Choose photo folders' });
    if (!result) return;
    setBusy(true);
    setScanProgress(0);
    try {
      for (const path of Array.isArray(result) ? result : [result]) {
        const outcome = await tauriApi.addAndScanRoot(path);
        showNotice(
          outcome.cancelled
            ? 'Scan cancelled.'
            : `Indexed ${outcome.files_indexed.toLocaleString()} files in ${(outcome.elapsed_ms / 1000).toFixed(2)}s (${Math.round(outcome.files_per_sec).toLocaleString()} files/s).`,
        );
      }
      await refreshAll();
    } catch (e) {
      showNotice(`Scan failed: ${String(e)}`);
    } finally {
      setBusy(false);
      setScanProgress(null);
    }
  };

  const rescanRoot = async (path: string) => {
    setBusy(true);
    setScanProgress(0);
    try {
      const outcome = await tauriApi.rescanRoot(path);
      showNotice(
        outcome.cancelled
          ? 'Rescan cancelled.'
          : `Rescanned ${outcome.files_indexed.toLocaleString()} files in ${(outcome.elapsed_ms / 1000).toFixed(2)}s (${Math.round(outcome.files_per_sec).toLocaleString()} files/s).`,
      );
      await refreshAll();
    } catch (e) {
      showNotice(`Rescan failed: ${String(e)}`);
    } finally {
      setBusy(false);
      setScanProgress(null);
    }
  };

  const removeRoot = async (root: Root) => {
    setBusy(true);
    try {
      await tauriApi.removeRoot(root.id);
      if (selectedFolder?.startsWith(root.path)) {
        setSelectedFolder(null);
        setNavView('all');
      }
      await refreshAll();
      showNotice(`Removed ${root.path} from catalogue. Original files untouched.`);
    } catch (e) {
      showNotice(`Remove failed: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const toggleRootWatch = async (root: Root) => {
    const next = !(root.watch_enabled ?? true);
    try {
      await tauriApi.setRootWatchEnabled(root.id, next);
      await refreshAll();
      showNotice(next ? 'Live folder watch enabled.' : 'Live folder watch paused.');
    } catch (e) {
      showNotice(`Watch toggle failed: ${String(e)}`);
    }
  };

  const relocateRoot = async (root: Root) => {
    if (!isTauriRuntime()) return;
    const picked = await open({ directory: true, multiple: false, title: 'Select relocated folder' });
    if (!picked || typeof picked !== 'string') return;
    setBusy(true);
    try {
      const moved = await tauriApi.relocateRoot(root.id, picked);
      await refreshAll();
      showNotice(`Relocated root (${moved.toLocaleString()} items preserved).`);
    } catch (e) {
      showNotice(`Relocate failed: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const importFromDrive = async () => {
    if (!isTauriRuntime()) return;
    const src = await open({ directory: true, multiple: false, title: 'Select Source Folder / Drive to Import From' });
    if (!src || typeof src !== 'string') return;
    const dst = await open({ directory: true, multiple: false, title: 'Select Destination Library Folder' });
    if (!dst || typeof dst !== 'string') return;
    setBusy(true);
    try {
      const rep = await tauriApi.importFolder(src, dst);
      if (rep.imported_count > 0) {
        await tauriApi.addAndScanRoot(dst);
        await refreshAll();
      }
      showNotice(`Imported ${rep.imported_count} file(s), skipped ${rep.skipped_duplicates} duplicate(s).`);
    } catch (e) {
      showNotice(`Import failed: ${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const toggleAlbumMembership = useCallback(
    async (albumId: string, mediaId: string, add: boolean) => {
      if (add) await tauriApi.addToAlbum(albumId, [mediaId]);
      else await tauriApi.removeFromAlbum(albumId, [mediaId]);
      await refreshSidebar();
      if (navView === 'album' && selectedAlbumId === albumId && !add) {
        await refreshMedia();
      }
    },
    [navView, refreshMedia, refreshSidebar, selectedAlbumId],
  );

  const handleCreateAlbum = async () => {
    const trimmed = newAlbumName.trim();
    if (!trimmed) return;
    const album = await tauriApi.createAlbum(trimmed);
    setNewAlbumName('');
    setShowAlbumInput(false);
    await refreshSidebar();
    setNavView('album');
    setSelectedAlbumId(album.id);
  };

  const handleRenameAlbum = async (albumId: string) => {
    const trimmed = renameValue.trim();
    setRenamingAlbumId(null);
    if (!trimmed) return;
    await tauriApi.renameAlbum(albumId, trimmed);
    await refreshSidebar();
  };

  const handleDeleteAlbum = async (album: Album) => {
    await tauriApi.deleteAlbum(album.id);
    if (navView === 'album' && selectedAlbumId === album.id) {
      setNavView('all');
      setSelectedAlbumId(null);
    }
    await refreshSidebar();
    showNotice(`Deleted virtual album "${album.name}". Original files untouched.`);
  };

  const toggleSelect = (id: string, index: number, shiftKey: boolean) => {
    if (shiftKey && lastSelectedIdx !== null) {
      setSelection((prev) => selectRangeItems(prev, media, lastSelectedIdx, index));
    } else {
      setSelection((prev) => toggleSelectionItem(prev, id));
    }
    setLastSelectedIdx(index);
    setFocusedIndex(index);
  };

  const handleCardClick = (e: React.MouseEvent, index: number, id: string) => {
    setFocusedIndex(index);
    if (e.shiftKey || e.ctrlKey || e.metaKey) {
      toggleSelect(id, index, e.shiftKey);
    } else {
      setViewerIndex(index);
    }
  };

  const buildSelectionDescriptor = () =>
    buildSelectionDescriptorPayload(selection, buildQuery(0));

  const addSelectedToAlbum = async (albumId: string) => {
    if (!albumId || !hasAnySelection(selection)) return;
    const descriptor = buildSelectionDescriptor();
    if (descriptor.mode === 'explicit' && descriptor.ids.length === 0) return;
    const added = await tauriApi.addSelectionToAlbum(albumId, descriptor);
    await refreshSidebar();
    showNotice(`Added ${added.toLocaleString()} item(s) to album.`);
    setSelection(emptySelection());
  };

  const removeSelectedFromAlbum = async () => {
    if (navView !== 'album' || !selectedAlbumId || !hasAnySelection(selection)) return;
    const descriptor = buildSelectionDescriptor();
    if (descriptor.mode === 'explicit' && descriptor.ids.length === 0) return;
    const removed = await tauriApi.removeSelectionFromAlbum(selectedAlbumId, descriptor);
    setSelection(emptySelection());
    await refreshAll();
    showNotice(`Removed ${removed.toLocaleString()} item(s) from album.`);
  };

  const hideSelected = async (hide: boolean) => {
    if (!hasAnySelection(selection)) return;
    const descriptor = buildSelectionDescriptor();
    if (descriptor.mode === 'explicit' && descriptor.ids.length === 0) return;
    const changed = await tauriApi.setHiddenSelection(descriptor, hide);
    setSelection(emptySelection());
    await refreshAll();
    showNotice(hide ? `Hid ${changed.toLocaleString()} item(s).` : `Unhid ${changed.toLocaleString()} item(s).`);
  };

  const runClassifyAndOcr = async () => {
    setClassifying(true);
    try {
      const res = await tauriApi.runIntelligenceClassification(false);
      await refreshMedia();
      showNotice(
        `Classified ${res.classified.toLocaleString()} items via GPU vision.`,
      );
    } catch (e) {
      showNotice(`Classification failed: ${String(e)}`);
    } finally {
      setClassifying(false);
    }
  };

  const isTaskActive = (task: string) => Boolean(intelTasks[task] && !intelTasks[task].done);
  const cancelTask = (task: string) => {
    void tauriApi.cancelIntelligenceTask(task);
    setIntelTasks((prev) =>
      prev[task] ? { ...prev, [task]: { ...prev[task], detail: 'Cancelling…' } } : prev,
    );
  };

  const activeTitle =
    navView === 'create'
      ? 'Create & Export'
      : navView === 'processes'
      ? 'Background Processes'
      : navView === 'backup'
      ? 'Backup Manager'
      : navView === 'organiser'
        ? 'AI Organiser'
      : navView === 'duplicates'
        ? 'Exact Duplicates'
        : navView === 'similar'
          ? 'Similar Photos'
          : navView === 'screenshots'
            ? 'Screenshots'
            : navView === 'documents'
              ? 'Documents'
              : navView === 'people'
                ? 'People'
                : navView === 'timeline'
                  ? 'Timeline'
                  : navView === 'recent'
                    ? 'Recently Added (30 Days)'
                    : navView === 'favourites'
                      ? 'Favourites'
                      : navView === 'album'
                        ? albums.find((a) => a.id === selectedAlbumId)?.name ?? 'Album'
                        : navView === 'folders' && selectedFolder
                          ? folders.find((f) => f.path === selectedFolder)?.name ?? selectedFolder
                          : 'All Photos';

  const selectNav = (view: NavView, pill?: FilterPill) => {
    setNavView(view);
    if (pill) setFilterPill(pill);
    if (view !== 'folders') setSelectedFolder(null);
    if (view !== 'people') setSelectedPerson(null);
    setSidebarOpen(false);
  };

  const selectActivityTab = (tab: ActivityTab) => {
    if (activityTab === tab) {
      setPanelOpen((o) => !o);
    } else {
      setActivityTab(tab);
      setPanelOpen(true);
    }
    if (tab === 'backup') {
      setNavView('backup');
    } else if (tab === 'folders') {
      setNavView('folders');
      if (!selectedFolder && folders.length > 0) {
        setSelectedFolder(folders[0].path);
      }
    } else if (tab === 'library' && (navView === 'backup' || navView === 'people' || navView === 'duplicates' || navView === 'similar' || navView === 'processes')) {
      setNavView('all');
    }
  };

  const activeTaskCount = Object.values(intelTasks).filter((t) => !t.done).length;

  const showGridToolbar =
    navView !== 'create' &&
    navView !== 'processes' &&
    navView !== 'backup' &&
    navView !== 'organiser' &&
    navView !== 'duplicates' &&
    navView !== 'similar' &&
    !(navView === 'people' && !selectedPerson);

  return (
    <main className="vs-shell">
      <div
        className={`sidebar-backdrop ${sidebarOpen ? 'open' : ''}`}
        onClick={() => setSidebarOpen(false)}
        aria-hidden="true"
      />
      <aside className={`vs-left ${sidebarOpen ? 'open' : ''}`} aria-label="Primary navigation">
        <div className="activity-bar" role="tablist" aria-label="Workspace sections">
          <div className="activity-top">
            <div className="brand-mark" title="PhotoAgent" aria-hidden="true">
              <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9">
                <rect x="3" y="3" width="18" height="18" rx="4.5" />
                <circle cx="12" cy="12" r="4" />
                <circle cx="17" cy="7" r="1" fill="currentColor" stroke="none" />
              </svg>
            </div>
            <button
              type="button"
              role="tab"
              aria-selected={activityTab === 'library' && panelOpen && navView !== 'processes'}
              className={`activity-btn ${activityTab === 'library' && panelOpen && navView !== 'processes' ? 'active' : ''}`}
              title="Library"
              onClick={() => selectActivityTab('library')}
            >
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
                <rect x="3" y="3" width="7" height="7" rx="1.2" />
                <rect x="14" y="3" width="7" height="7" rx="1.2" />
                <rect x="3" y="14" width="7" height="7" rx="1.2" />
                <rect x="14" y="14" width="7" height="7" rx="1.2" />
              </svg>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activityTab === 'folders' && panelOpen && navView !== 'processes'}
              className={`activity-btn ${activityTab === 'folders' && panelOpen && navView !== 'processes' ? 'active' : ''}`}
              title="Folder Explorer"
              onClick={() => selectActivityTab('folders')}
            >
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
                <path d="M3 6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6z" />
              </svg>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activityTab === 'albums' && panelOpen && navView !== 'processes'}
              className={`activity-btn ${activityTab === 'albums' && panelOpen && navView !== 'processes' ? 'active' : ''}`}
              title="Virtual Albums"
              onClick={() => selectActivityTab('albums')}
            >
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
                <path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20" />
                <path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z" />
              </svg>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activityTab === 'intelligence' && panelOpen && navView !== 'processes'}
              className={`activity-btn ${activityTab === 'intelligence' && panelOpen && navView !== 'processes' ? 'active' : ''}`}
              title="People & Intelligence"
              onClick={() => selectActivityTab('intelligence')}
            >
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
                <circle cx="9" cy="8" r="3.5" />
                <path d="M3 19c0-3 2.7-5 6-5s6 2 6 5" />
                <path d="M17 6l.8 2.2L20 9l-2.2.8L17 12l-.8-2.2L14 9l2.2-.8L17 6z" />
              </svg>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activityTab === 'backup' && panelOpen && navView !== 'processes'}
              className={`activity-btn ${activityTab === 'backup' && panelOpen && navView !== 'processes' ? 'active' : ''}`}
              title="Backup Manager"
              onClick={() => selectActivityTab('backup')}
            >
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
                <path d="M12 16V4m0 12l-4-4m4 4l4-4" />
                <path d="M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2" />
              </svg>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={navView === 'processes'}
              className={`activity-btn ${navView === 'processes' ? 'active' : ''}`}
              title={`Background Processes${activeTaskCount > 0 ? ` (${activeTaskCount} running)` : ''}`}
              onClick={() => selectNav('processes')}
            >
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
                <polyline points="22 12 18 12 15 21 9 3 6 12 2 12" />
              </svg>
              {activeTaskCount > 0 && <span className="activity-badge">{activeTaskCount}</span>}
            </button>
          </div>
          <div className="activity-bottom">
            <button
              type="button"
              role="tab"
              aria-selected={activityTab === 'roots' && panelOpen && navView !== 'processes'}
              className={`activity-btn ${activityTab === 'roots' && panelOpen && navView !== 'processes' ? 'active' : ''}`}
              title={`Managed Folders (${roots.length})`}
              onClick={() => selectActivityTab('roots')}
            >
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
                <circle cx="12" cy="12" r="3" />
                <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.85 1 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
              </svg>
            </button>
            <button
              type="button"
              className="activity-btn"
              aria-label={`Switch to ${theme === 'dark' ? 'light' : 'dark'} theme`}
              title={`Switch to ${theme === 'dark' ? 'light' : 'dark'} theme`}
              onClick={() => setTheme((t) => (t === 'dark' ? 'light' : 'dark'))}
            >
              {theme === 'dark' ? (
                <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
                  <circle cx="12" cy="12" r="4" />
                  <path d="M12 2v2m0 16v2M4.93 4.93l1.41 1.41m11.32 11.32l1.41 1.41M2 12h2m16 0h2M4.93 19.07l1.41-1.41m11.32-11.32l1.41-1.41" />
                </svg>
              ) : (
                <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
                  <path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z" />
                </svg>
              )}
            </button>
          </div>
        </div>

        {panelOpen && (
          <div className="side-panel">
            <div className="side-panel-head">
              <span className="side-panel-title">
                {activityTab === 'library'
                  ? 'LIBRARY'
                  : activityTab === 'folders'
                    ? 'EXPLORER'
                    : activityTab === 'albums'
                      ? 'ALBUMS'
                      : activityTab === 'intelligence'
                        ? 'INTELLIGENCE'
                        : activityTab === 'backup'
                          ? 'BACKUP'
                          : 'MANAGED FOLDERS'}
              </span>
              <div style={{ display: 'flex', gap: 4 }}>
                <button
                  type="button"
                  className="mini"
                  disabled={busy}
                  onClick={() => void addRoot()}
                  title="Add folder to library"
                >
                  {busy ? `${scanProgress ?? '…'}` : '+ Folder'}
                </button>
                <button
                  type="button"
                  className="mini secondary"
                  disabled={busy}
                  onClick={() => void importFromDrive()}
                  title="Import from folder or removable drive (copies with SHA-256 duplicate check)"
                >
                  Import
                </button>
              </div>
            </div>

            {busy && (
              <div className="side-busy-row">
                <span>Indexing{scanProgress !== null ? ` (${scanProgress})` : '…'}</span>
                <button type="button" className="mini danger" onClick={() => void tauriApi.cancelScan()}>
                  Cancel
                </button>
              </div>
            )}

            {activityTab === 'library' && (
              <nav className="sidebar-nav" aria-label="Library sections">
                <button
                  type="button"
                  className={`nav-item ${navView === 'all' ? 'active' : ''}`}
                  onClick={() => selectNav('all', 'all')}
                >
                  <span>All Photos</span>
                  <em>{roots.reduce((sum, r) => sum + r.file_count, 0).toLocaleString()}</em>
                </button>
                <button
                  type="button"
                  className={`nav-item ${navView === 'timeline' ? 'active' : ''}`}
                  onClick={() => selectNav('timeline')}
                >
                  <span>Timeline</span>
                </button>
                <button
                  type="button"
                  className={`nav-item ${navView === 'recent' ? 'active' : ''}`}
                  onClick={() => selectNav('recent')}
                >
                  <span>Recently Added</span>
                </button>
                <button
                  type="button"
                  className={`nav-item ${navView === 'favourites' ? 'active' : ''}`}
                  onClick={() => selectNav('favourites')}
                >
                  <span>Favourites</span>
                  <em>{favCount}</em>
                </button>
                <button
                  type="button"
                  className={`nav-item ${navView === 'create' ? 'active' : ''}`}
                  onClick={() => selectNav('create')}
                >
                  <span>Create &amp; Export</span>
                </button>
                <div className="v25-planned-group" aria-label="Planned V3 Destinations">
                  <div className="v25-planned-label">PLANNED (V3)</div>
                  <div className="v25-planned-item"><span>All Files</span><span className="v25-planned-badge">V3</span></div>
                  <div className="v25-planned-item"><span>Audio &amp; Archives</span><span className="v25-planned-badge">V3</span></div>
                  <div className="v25-planned-item"><span>Storage Insights</span><span className="v25-planned-badge">V3</span></div>
                </div>
              </nav>
            )}

            {activityTab === 'folders' && (
              <section className="folders">
                {folders.length > 0 ? (
                  <FolderTree
                    folders={folders}
                    roots={roots}
                    selectedFolder={selectedFolder}
                    active={navView === 'folders'}
                    onSelectFolder={(path) => {
                      setNavView('folders');
                      setSelectedFolder(path);
                      setSidebarOpen(false);
                    }}
                  />
                ) : (
                  <p className="muted" style={{ padding: '8px' }}>
                    No folders indexed yet. Click "+ Folder" above.
                  </p>
                )}
              </section>
            )}

            {activityTab === 'albums' && (
              <section className="albums-section" style={{ maxHeight: 'none', flex: 1 }}>
                <div className="section-head">
                  <b>VIRTUAL ALBUMS</b>
                  <button
                    type="button"
                    className="mini"
                    onClick={() => setShowAlbumInput((s) => !s)}
                    title="New Album"
                  >
                    +
                  </button>
                </div>
                {showAlbumInput && (
                  <div className="album-create">
                    <input
                      value={newAlbumName}
                      onChange={(e) => setNewAlbumName(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter') void handleCreateAlbum();
                      }}
                      placeholder="Album name…"
                      autoFocus
                    />
                    <button type="button" className="mini" onClick={() => void handleCreateAlbum()}>
                      Add
                    </button>
                  </div>
                )}
                {albums.map((album) => (
                  <div
                    key={album.id}
                    className={`album-row ${navView === 'album' && selectedAlbumId === album.id ? 'active' : ''}`}
                  >
                    {renamingAlbumId === album.id ? (
                      <input
                        className="album-rename-input"
                        value={renameValue}
                        onChange={(e) => setRenameValue(e.target.value)}
                        onBlur={() => void handleRenameAlbum(album.id)}
                        onKeyDown={(e) => {
                          if (e.key === 'Enter') void handleRenameAlbum(album.id);
                          else if (e.key === 'Escape') setRenamingAlbumId(null);
                        }}
                        autoFocus
                      />
                    ) : (
                      <button
                        type="button"
                        className="album-name"
                        onClick={() => {
                          setNavView('album');
                          setSelectedAlbumId(album.id);
                          setSidebarOpen(false);
                        }}
                      >
                        <span>{album.name}</span>
                        <em>{album.item_count}</em>
                      </button>
                    )}
                    <button
                      type="button"
                      className="mini"
                      onClick={() => {
                        setRenamingAlbumId(album.id);
                        setRenameValue(album.name);
                      }}
                      title="Rename album"
                    >
                      ✎
                    </button>
                    <button
                      type="button"
                      className="mini danger"
                      onClick={() => void handleDeleteAlbum(album)}
                      title="Delete album (keeps original files)"
                    >
                      ×
                    </button>
                  </div>
                ))}
                {smartAlbums.length > 0 && (
                  <div style={{ marginTop: 10, paddingTop: 8, borderTop: '1px solid var(--border)' }}>
                    <div className="section-head" style={{ marginBottom: 4 }}>
                      <b>SMART ALBUMS</b>
                    </div>
                    {smartAlbums.map((sa) => (
                      <div key={sa.id} className="album-row">
                        <button
                          type="button"
                          className="nav-item"
                          onClick={() => {
                            try {
                              const q = JSON.parse(sa.query_json) as Record<string, unknown>;
                              setSearch(typeof q.search === 'string' ? q.search : '');
                              setSelectedTag(typeof q.tag === 'string' ? q.tag : null);
                              if (q.min_rating === 5) setFilterPill('five_star');
                              else if (q.recent_days === 30) setFilterPill('last_30');
                              else if (q.geotagged_only) setFilterPill('geotagged');
                              else if (q.hidden_only) setFilterPill('hidden');
                              else if (q.media_kind === 'image' || q.media_kind === 'video') setFilterPill(q.media_kind);
                              else setFilterPill('all');
                              setNavView(q.favourites_only ? 'favourites' : 'all');
                            } catch {
                              setNavView('all');
                            }
                          }}
                        >
                          <span>✦ {sa.name}</span>
                        </button>
                        <button
                          type="button"
                          className="mini danger"
                          onClick={() => void tauriApi.deleteSmartAlbum(sa.id).then(() => tauriApi.listSmartAlbums().then(setSmartAlbums))}
                          title="Delete smart album"
                        >
                          ×
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </section>
            )}

            {activityTab === 'intelligence' && (
              <nav className="sidebar-nav" aria-label="Intelligence sections">
                <button
                  type="button"
                  className={`nav-item ${navView === 'people' ? 'active' : ''}`}
                  onClick={() => selectNav('people')}
                >
                  <span>People</span>
                </button>
                <button
                  type="button"
                  className={`nav-item ${navView === 'screenshots' ? 'active' : ''}`}
                  onClick={() => selectNav('screenshots')}
                >
                  <span>Screenshots</span>
                </button>
                <button
                  type="button"
                  className={`nav-item ${navView === 'documents' ? 'active' : ''}`}
                  onClick={() => selectNav('documents')}
                >
                  <span>Documents</span>
                </button>
                <button
                  type="button"
                  className={`nav-item ${navView === 'duplicates' ? 'active' : ''}`}
                  onClick={() => selectNav('duplicates')}
                >
                  <span>Duplicates</span>
                </button>
                <button
                  type="button"
                  className={`nav-item ${navView === 'similar' ? 'active' : ''}`}
                  onClick={() => selectNav('similar')}
                >
                  <span>Similar Photos</span>
                </button>
                <button
                  type="button"
                  className={`nav-item ${navView === 'organiser' ? 'active' : ''}`}
                  onClick={() => selectNav('organiser')}
                >
                  <span>AI Organiser</span>
                </button>
              </nav>
            )}

            {activityTab === 'backup' && (
              <nav className="sidebar-nav" aria-label="Backup">
                <button
                  type="button"
                  className={`nav-item ${navView === 'backup' ? 'active' : ''}`}
                  onClick={() => selectNav('backup')}
                >
                  <span>Backup Manager</span>
                </button>
              </nav>
            )}

            {activityTab === 'roots' && (
              <div className="roots-list">
                <div className="roots-actions-top">
                  <button
                    type="button"
                    className="mini"
                    onClick={() => void tauriApi.openLogsFolder()}
                    title="Open application logs folder"
                  >
                    Open Logs
                  </button>
                </div>
                {roots.length === 0 ? (
                  <p className="muted">No folders indexed yet.</p>
                ) : (
                  roots.map((root) => (
                    <div className="root-item" key={root.id} title={root.path}>
                      <div className="root-path">{root.path.replace(/^\\\\\?\\/, '')}</div>
                      <small>
                        {root.file_count.toLocaleString()} files · {formatBytes(root.total_bytes)}
                      </small>
                      <div className="root-actions">
                        <button type="button" className="mini" disabled={busy} onClick={() => void rescanRoot(root.path)}>
                          Rescan
                        </button>
                        <button
                          type="button"
                          className={`mini ${(root.watch_enabled ?? true) ? '' : 'secondary'}`}
                          disabled={busy}
                          onClick={() => void toggleRootWatch(root)}
                          title="Toggle live folder watching for this root"
                        >
                          {(root.watch_enabled ?? true) ? 'Watch On' : 'Watch Off'}
                        </button>
                        <button type="button" className="mini secondary" disabled={busy} onClick={() => void relocateRoot(root)}>
                          Relocate
                        </button>
                        <button type="button" className="mini danger" disabled={busy} onClick={() => void removeRoot(root)}>
                          Remove
                        </button>
                      </div>
                    </div>
                  ))
                )}
              </div>
            )}
          </div>
        )}
      </aside>

      <section className="content">
        <header>
          <div className="header-left">
            <button
              type="button"
              className="mobile-menu-btn"
              aria-label="Toggle navigation sidebar"
              aria-expanded={sidebarOpen}
              onClick={() => setSidebarOpen((o) => !o)}
            >
              ☰
            </button>
            {navView === 'folders' && selectedFolder ? (
              <BreadcrumbBar
                selectedFolder={selectedFolder}
                folders={folders}
                roots={roots}
                onSelectFolder={(path) => {
                  setNavView('folders');
                  setSelectedFolder(path);
                }}
                onSelectAll={() => selectNav('all', 'all')}
              />
            ) : (
              <h2>{activeTitle}</h2>
            )}
          </div>
          {showGridToolbar && (
            <div className="toolbar">
              <input
                id="media-search"
                name="media-search"
                ref={searchRef}
                className="search-input"
                type="search"
                aria-label="Search photos and videos"
                placeholder={aiSearchMode ? 'AI semantic search (e.g. sunset beach)…' : 'Search filenames, tags, OCR… (/)'}
                value={search}
                onChange={(e) => setSearch(e.target.value)}
              />
              <button
                type="button"
                className={`mini ${aiSearchMode ? '' : 'secondary'}`}
                onClick={() => setAiSearchMode((v) => !v)}
                title="Toggle CLIP natural-language semantic search"
              >
                {aiSearchMode ? 'AI Search: On' : 'AI Search'}
              </button>
              <button
                type="button"
                className="mini secondary"
                onClick={() => {
                  const label = search.trim() || `${filterPill} media`;
                  void tauriApi.createSmartAlbum(label, buildQuery(0)).then(() =>
                    tauriApi.listSmartAlbums().then(setSmartAlbums).then(() => showNotice(`Saved smart album "${label}".`)),
                  );
                }}
                title="Save current search/filter as a Smart Album"
              >
                + Smart
              </button>
              <select
                id="media-filter"
                name="media-filter"
                aria-label="Filter media"
                value={selectedTag ? `tag:${selectedTag}` : filterPill}
                onChange={(e) => {
                  const val = e.target.value;
                  if (val.startsWith('tag:')) {
                    setFilterPill('all');
                    setSelectedTag(val.slice(4));
                  } else {
                    setSelectedTag(null);
                    setFilterPill(val as FilterPill);
                  }
                }}
              >
                <option value="all">All media</option>
                <option value="image">Photos only</option>
                <option value="video">Videos only</option>
                <option value="five_star">5★ Rated</option>
                <option value="last_30">Last 30 days</option>
                <option value="geotagged">Geotagged</option>
                <option value="hidden">Hidden</option>
                {tags.length > 0 && (
                  <optgroup label="AI Tags">
                    {tags.map((t) => (
                      <option key={t.category} value={`tag:${t.category}`}>
                        Tag: {t.category} ({t.count})
                      </option>
                    ))}
                  </optgroup>
                )}
              </select>
              <select
                id="media-sort"
                name="media-sort"
                aria-label="Sort by"
                value={sortBy}
                onChange={(e) => setSortBy(e.target.value as SortBy)}
              >
                <option value="date_desc">Newest first</option>
                <option value="date_asc">Oldest first</option>
                <option value="name_asc">Name A–Z</option>
                <option value="size_desc">Largest first</option>
                <option value="type_asc">Type</option>
              </select>
              <select
                id="ui-scale"
                aria-label="Interface scale"
                title="Interface scaling"
                value={uiScale}
                onChange={(e) => setUiScale(Number(e.target.value))}
              >
                <option value={90}>Scale 90%</option>
                <option value={100}>Scale 100%</option>
                <option value={115}>Scale 115%</option>
                <option value={125}>Scale 125%</option>
              </select>
              <label className="size-slider" htmlFor="thumb-size" title="Thumbnail size">
                <span>Size</span>
                <input
                  id="thumb-size"
                  name="thumb-size"
                  type="range"
                  min={110}
                  max={240}
                  step={10}
                  value={thumbSize}
                  onChange={(e) => setThumbSize(Number(e.target.value))}
                />
              </label>
              <span className="count-pill tabular-nums">{media.length.toLocaleString()}</span>
            </div>
          )}
        </header>

        {navView === 'create' ? (
          <CreativePanel
            selection={buildSelectionDescriptor()}
            hasSelection={hasAnySelection(selection)}
            selectionLabel={formatSelectionLabel(selection)}
            onNotice={showNotice}
          />
        ) : navView === 'processes' ? (
          <ProcessesView
            tasks={Object.values(intelTasks)}
            onCancel={(t) => cancelTask(t)}
            onDismiss={(t) =>
              setIntelTasks((prev) => {
                const next = { ...prev };
                delete next[t];
                return next;
              })
            }
            onClearDone={() =>
              setIntelTasks((prev) =>
                Object.fromEntries(Object.entries(prev).filter(([, v]) => !v.done)),
              )
            }
            onCancelAll={() => {
              for (const t of Object.values(intelTasks)) {
                if (!t.done) cancelTask(t.task);
              }
            }}
            onNavigate={(v) => selectNav(v)}
          />
        ) : navView === 'backup' ? (
          <BackupManager albums={albums} onStatus={showNotice} />
        ) : navView === 'organiser' ? (
          <OrganiserPanel
            roots={roots}
            running={isTaskActive('organiser')}
            onCancel={() => cancelTask('organiser')}
            onStatus={showNotice}
            onExecuted={() => void refreshAll()}
          />
        ) : navView === 'duplicates' ? (
          <DuplicatesView
            kind="exact"
            running={isTaskActive('duplicates')}
            onCancel={() => cancelTask('duplicates')}
            onStatus={showNotice}
            onOpenItem={(itemsList, idx) => {
              setViewerItems(itemsList);
              setViewerIndex(idx);
            }}
          />
        ) : navView === 'similar' ? (
          <DuplicatesView
            kind="similar"
            running={isTaskActive('duplicates')}
            onCancel={() => cancelTask('duplicates')}
            onStatus={showNotice}
            onOpenItem={(itemsList, idx) => {
              setViewerItems(itemsList);
              setViewerIndex(idx);
            }}
          />
        ) : navView === 'people' && !selectedPerson ? (
          <PeopleView
            running={isTaskActive('faces')}
            onCancel={() => cancelTask('faces')}
            onStatus={showNotice}
            onSelectPerson={(p) => setSelectedPerson({ id: p.id, name: p.name })}
          />
        ) : (
          <>
            {((navView === 'people' && selectedPerson) ||
              navView === 'screenshots' ||
              navView === 'documents') && (
              <div className="context-strip">
                {navView === 'people' && selectedPerson && (
                  <button
                    type="button"
                    className="mini"
                    onClick={() => setSelectedPerson(null)}
                  >
                    ← All People ({selectedPerson.name || 'Unnamed Person'})
                  </button>
                )}
                {(navView === 'screenshots' || navView === 'documents') && (
                  <>
                    <button
                      type="button"
                      className="mini"
                      disabled={classifying || isTaskActive('classify')}
                      onClick={() => void runClassifyAndOcr()}
                    >
                      {classifying || isTaskActive('classify') ? 'Classifying…' : 'Classify Photos (GPU)'}
                    </button>
                    {(classifying || isTaskActive('classify')) && (
                      <button
                        type="button"
                        className="mini"
                        onClick={() => cancelTask('classify')}
                      >
                        Cancel
                      </button>
                    )}
                  </>
                )}
              </div>
            )}

            {hasAnySelection(selection) && (
              <div className="selection-tray" role="region" aria-label="Selection tray">
                <strong>{formatSelectionLabel(selection)}</strong>
                <button type="button" className="mini" onClick={() => setSelection(selectAllMatching())}>
                  Select All
                </button>
                <select
                  aria-label="Add selected to album"
                  defaultValue=""
                  onChange={(e) => {
                    if (e.target.value) void addSelectedToAlbum(e.target.value);
                    e.target.value = '';
                  }}
                >
                  <option value="" disabled>
                    Add to album…
                  </option>
                  {albums.map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.name}
                    </option>
                  ))}
                </select>
                {navView === 'album' && selectedAlbumId && (
                  <button type="button" className="mini danger" onClick={() => void removeSelectedFromAlbum()}>
                    Remove from Album
                  </button>
                )}
                <button
                  type="button"
                  className="mini"
                  onClick={() => {
                    const desc = buildSelectionDescriptor();
                    void tauriApi
                      .batchApplyEdit(desc, {
                        rotate_steps: 0,
                        flip_h: false,
                        flip_v: false,
                        brightness: 0,
                        contrast: 0,
                        saturation: 0,
                        temperature: 0,
                        highlights: 0,
                        shadows: 0,
                        fill_light: 0.12,
                        grayscale: false,
                        auto_contrast: true,
                        auto_color: true,
                      })
                      .then((n) => showNotice(`Auto-enhanced ${n.toLocaleString()} photo(s) non-destructively.`));
                  }}
                >
                  Auto Enhance
                </button>
                <button
                  type="button"
                  className="mini"
                  onClick={() => void hideSelected(filterPill !== 'hidden')}
                >
                  {filterPill === 'hidden' ? 'Unhide' : 'Hide'}
                </button>
                <button type="button" className="mini" onClick={() => setNavView('create')}>
                  Collage / Web
                </button>
                <button type="button" className="mini" onClick={() => setSelection(emptySelection())}>
                  Clear
                </button>
              </div>
            )}

            {media.length ? (
              <Grid
                items={media}
                thumbSize={thumbSize}
                timelineMode={navView === 'timeline'}
                selection={selection}
                focusedIndex={focusedIndex}
                hasMore={hasMore}
                hasPrev={hasPrev}
                windowStartItem={windowStartPage(mediaWindow) * PAGE_SIZE}
                onColumnsChange={setGridColumns}
                onLoadMore={() => void loadMore()}
                onLoadPrev={() => void loadPrev()}
                onOpenViewer={(idx) => setViewerIndex(idx)}
                onCardClick={handleCardClick}
                onCardContextMenu={(e, item, index) => {
                  e.preventDefault();
                  setFocusedIndex(index);
                  setContextMenu({ x: e.clientX, y: e.clientY, media: item, index });
                }}
                onToggleSelect={toggleSelect}
                onToggleFavourite={(id, next) => void toggleFavourite(id, next)}
              />
            ) : (
              <EmptyState
                title={aiSearchMode && search.trim() ? 'No semantic matches found' : 'No photos match this view'}
                description={
                  aiSearchMode && search.trim()
                    ? 'If your library was indexed before embeddings were enabled, run Classify Photos (GPU) in Intelligence to generate CLIP vectors.'
                    : 'Adjust your search or filter criteria, or add a folder to index more media. Source files are never changed.'
                }
                actionLabel={search || filterPill !== 'all' ? 'Clear Filters' : undefined}
                onAction={
                  search || filterPill !== 'all'
                    ? () => {
                        setSearch('');
                        setFilterPill('all');
                        setSelectedTag(null);
                      }
                    : undefined
                }
              />
            )}
          </>
        )}
        <StatusBar
          totalCount={roots.reduce((sum, r) => sum + r.file_count, 0)}
          visibleCount={media.length}
          activeTitle={activeTitle}
          selectionLabel={hasAnySelection(selection) ? formatSelectionLabel(selection) : null}
          activeTaskCount={activeTaskCount}
          onOpenProcesses={() => selectNav('processes')}
          aiSearchMode={aiSearchMode}
        />
      </section>

      {contextMenu && (
        <div
          className="context-menu"
          style={{ top: contextMenu.y, left: contextMenu.x }}
          onClick={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            onClick={() => {
              setViewerIndex(contextMenu.index);
              setContextMenu(null);
            }}
          >
            Open in Viewer
          </button>
          <button
            type="button"
            onClick={() => {
              void toggleFavourite(contextMenu.media.id, !contextMenu.media.is_favourite);
              setContextMenu(null);
            }}
          >
            {contextMenu.media.is_favourite ? 'Remove Favourite' : 'Add to Favourites'}
          </button>
          <button
            type="button"
            onClick={() => {
              void tauriApi.openInExplorer(contextMenu.media.path);
              setContextMenu(null);
            }}
          >
            Open in Explorer
          </button>
          <button
            type="button"
            onClick={() => {
              void navigator.clipboard?.writeText(contextMenu.media.path.replace(/^\\\\\?\\/, ''));
              showNotice('Copied file path to clipboard.');
              setContextMenu(null);
            }}
          >
            Copy Path
          </button>
          {albums.length > 0 && <div className="ctx-sep" />}
          {albums.map((a) => (
            <button
              key={a.id}
              type="button"
              onClick={() => {
                void toggleAlbumMembership(a.id, contextMenu.media.id, true);
                showNotice(`Added to "${a.name}".`);
                setContextMenu(null);
              }}
            >
              Add to {a.name}
            </button>
          ))}
          {navView === 'album' && selectedAlbumId && (
            <button
              type="button"
              className="danger"
              onClick={() => {
                void toggleAlbumMembership(selectedAlbumId, contextMenu.media.id, false);
                setContextMenu(null);
              }}
            >
              Remove from this Album
            </button>
          )}
        </div>
      )}

      {navView !== 'processes' && (() => {
        const taskList = Object.values(intelTasks);
        if (taskList.length === 0) return null;
        const activeCount = taskList.filter((t) => !t.done).length;
        const doneCount = taskList.length - activeCount;
        return (
          <aside className="bg-tasks-tray" aria-label="Background tasks" role="region">
            <div className="bg-tasks-header">
              <button
                type="button"
                className="bg-tasks-toggle"
                onClick={() => setTasksCollapsed((c) => !c)}
                aria-expanded={!tasksCollapsed}
              >
                <span>{tasksCollapsed ? '▸' : '▾'}</span>
                <strong>
                  Background Tasks ({activeCount > 0 ? `${activeCount} running` : `${taskList.length} done`})
                </strong>
              </button>
              <div className="bg-progress-actions">
                <button type="button" className="bg-task-action" onClick={() => selectNav('processes')}>
                  Open tab
                </button>
                {doneCount > 0 && (
                  <button
                    type="button"
                    className="bg-task-action"
                    onClick={() =>
                      setIntelTasks((prev) =>
                        Object.fromEntries(Object.entries(prev).filter(([, v]) => !v.done)),
                      )
                    }
                  >
                    Clear done
                  </button>
                )}
              </div>
            </div>
            {!tasksCollapsed &&
              taskList.map((job) => {
                const isCancelled = job.done && job.detail.startsWith('Cancelled');
                return (
                <div className="bg-progress-box" key={job.task} role="status" aria-live="polite">
                  <div className="bg-progress-head">
                    <strong>
                      {job.label} · {isCancelled ? 'Cancelled' : job.done ? 'Done' : `${Math.round(job.percent)}%`}
                    </strong>
                    <div className="bg-progress-actions">
                      <span className="muted tabular-nums">
                        {(job.elapsed_ms / 1000).toFixed(1)}s · {computeEtaLabel(job.percent, job.elapsed_ms, job.done, isCancelled)}
                      </span>
                      {!job.done && (
                        <button
                          type="button"
                          className="bg-task-cancel"
                          aria-label={`Cancel ${job.label}`}
                          onClick={() => cancelTask(job.task)}
                        >
                          Cancel
                        </button>
                      )}
                      <button
                        type="button"
                        className="toast-close"
                        aria-label={`Close ${job.label} notification`}
                        onClick={() =>
                          setIntelTasks((prev) => {
                            const next = { ...prev };
                            delete next[job.task];
                            return next;
                          })
                        }
                      >
                        ×
                      </button>
                    </div>
                  </div>
                  <div className="progress-bar">
                    <div
                      className={`progress-fill ${!job.done ? 'is-active' : ''}`}
                      style={{ width: `${isCancelled ? 0 : Math.min(100, Math.max(0, job.percent))}%` }}
                    />
                  </div>
                  <div className="bg-progress-detail">{job.detail}</div>
                </div>
                );
              })}
          </aside>
        );
      })()}

      {toastVisible && message && (
        <div className="toast-pill" role="status" aria-live="polite">
          <span>{message}</span>
          <button
            type="button"
            className="toast-close"
            aria-label="Dismiss notification"
            onClick={() => setToastVisible(false)}
          >
            ×
          </button>
        </div>
      )}

      {viewerIndex !== null && (
        <PhotoViewer
          items={viewerItems ?? media}
          index={viewerIndex}
          albums={albums}
          onClose={() => {
            setViewerIndex(null);
            setViewerItems(null);
          }}
          onNavigate={(idx) => setViewerIndex(idx)}
          onToggleFavourite={(id, next) => void toggleFavourite(id, next)}
          onSetRating={(id, r) => void setRating(id, r)}
          onToggleAlbumMembership={(albumId, mediaId, add) => void toggleAlbumMembership(albumId, mediaId, add)}
        />
      )}
    </main>
  );
}

createRoot(document.getElementById('root')!).render(<App />);
