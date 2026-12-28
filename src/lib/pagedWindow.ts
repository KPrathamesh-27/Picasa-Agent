import type { Media } from '../types';

export const PAGE_SIZE = 100;
export const MAX_RETAINED_PAGES = 5;

export type SortOrder = 'date_desc' | 'date_asc' | 'name_asc' | 'size_desc' | 'type_asc';

export type PageCursor = {
  sort_at: number;
  str?: string;
  str2?: string;
  id: string;
};

export function cursorFromMedia(item: Media, sortBy: SortOrder = 'date_desc'): PageCursor {
  switch (sortBy) {
    case 'name_asc':
      return { sort_at: 0, str: item.filename, id: item.id };
    case 'size_desc':
      return { sort_at: item.size_bytes, id: item.id };
    case 'type_asc':
      return { sort_at: 0, str: item.mime_type, str2: item.filename, id: item.id };
    case 'date_asc':
    case 'date_desc':
    default:
      return { sort_at: item.sort_at, id: item.id };
  }
}

export type MediaPage = {
  pageIndex: number;
  items: Media[];
};

export type PagedWindowState = {
  pages: MediaPage[];
  /** Start cursor for page `i` (undefined for page 0). Stored compactly (~40B/page). */
  pageCursors: Array<PageCursor | undefined>;
  hasMore: boolean;
  generation: number;
};

export function createPagedWindow(generation = 0): PagedWindowState {
  return {
    pages: [],
    pageCursors: [undefined],
    hasMore: false,
    generation,
  };
}

export function flattenWindow(state: PagedWindowState): Media[] {
  const out: Media[] = [];
  for (const p of state.pages) {
    out.push(...p.items);
  }
  return out;
}

export function windowStartPage(state: PagedWindowState): number {
  return state.pages[0]?.pageIndex ?? 0;
}

export function windowEndPage(state: PagedWindowState): number {
  return state.pages[state.pages.length - 1]?.pageIndex ?? -1;
}

export function applyInitialPage(
  generation: number,
  items: Media[],
  pageSize = PAGE_SIZE,
  sortBy: SortOrder = 'date_desc',
): PagedWindowState {
  const pageCursors: Array<PageCursor | undefined> = [undefined];
  const last = items[items.length - 1];
  if (last) {
    pageCursors[1] = cursorFromMedia(last, sortBy);
  }
  return {
    pages: items.length > 0 ? [{ pageIndex: 0, items }] : [],
    pageCursors,
    hasMore: items.length === pageSize,
    generation,
  };
}

export function appendWindowPage(
  state: PagedWindowState,
  pageIndex: number,
  items: Media[],
  maxPages = MAX_RETAINED_PAGES,
  pageSize = PAGE_SIZE,
  sortBy: SortOrder = 'date_desc',
): { state: PagedWindowState; evictedTopCount: number } {
  if (items.length === 0) {
    return { state: { ...state, hasMore: false }, evictedTopCount: 0 };
  }
  const expectedNext = windowEndPage(state) + 1;
  if (pageIndex !== expectedNext) {
    return { state, evictedTopCount: 0 };
  }

  const pageCursors = state.pageCursors.slice();
  const last = items[items.length - 1];
  if (last) {
    pageCursors[pageIndex + 1] = cursorFromMedia(last, sortBy);
  }

  let pages = [...state.pages, { pageIndex, items }];
  let evictedTopCount = 0;
  while (pages.length > maxPages) {
    const evicted = pages.shift();
    if (evicted) evictedTopCount += evicted.items.length;
  }

  return {
    state: {
      ...state,
      pages,
      pageCursors,
      hasMore: items.length === pageSize,
    },
    evictedTopCount,
  };
}

export function prependWindowPage(
  state: PagedWindowState,
  pageIndex: number,
  items: Media[],
  maxPages = MAX_RETAINED_PAGES,
): { state: PagedWindowState; prependedCount: number } {
  if (items.length === 0 || state.pages.length === 0) {
    return { state, prependedCount: 0 };
  }
  const expectedPrev = state.pages[0].pageIndex - 1;
  if (pageIndex !== expectedPrev) {
    return { state, prependedCount: 0 };
  }

  const pages = [{ pageIndex, items }, ...state.pages];
  let trimmedBottom = false;
  while (pages.length > maxPages) {
    pages.pop();
    trimmedBottom = true;
  }

  return {
    state: {
      ...state,
      pages,
      hasMore: trimmedBottom ? true : state.hasMore,
    },
    prependedCount: items.length,
  };
}

export type SelectionState = {
  mode: 'explicit' | 'all_matching';
  /** Selected IDs in `explicit` mode; excluded IDs in `all_matching` mode. */
  ids: Set<string>;
};

export function emptySelection(): SelectionState {
  return { mode: 'explicit', ids: new Set() };
}

export function selectAllMatching(): SelectionState {
  return { mode: 'all_matching', ids: new Set() };
}

export function isItemSelected(sel: SelectionState, id: string): boolean {
  return sel.mode === 'explicit' ? sel.ids.has(id) : !sel.ids.has(id);
}

export function hasAnySelection(sel: SelectionState): boolean {
  return sel.mode === 'all_matching' || sel.ids.size > 0;
}

export function toggleSelectionItem(sel: SelectionState, id: string): SelectionState {
  const next = new Set(sel.ids);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  return { mode: sel.mode, ids: next };
}

export function selectRangeItems(
  sel: SelectionState,
  items: Media[],
  start: number,
  end: number,
): SelectionState {
  const lo = Math.max(0, Math.min(start, end));
  const hi = Math.min(items.length - 1, Math.max(start, end));
  const next = new Set(sel.ids);
  for (let i = lo; i <= hi; i += 1) {
    const id = items[i]?.id;
    if (!id) continue;
    if (sel.mode === 'explicit') next.add(id);
    else next.delete(id);
  }
  return { mode: sel.mode, ids: next };
}

export function formatSelectionLabel(sel: SelectionState): string {
  if (sel.mode === 'all_matching') {
    return sel.ids.size === 0 ? 'All matching selected' : `All matching except ${sel.ids.size}`;
  }
  return `${sel.ids.size} selected`;
}

export type SelectionDescriptorPayload =
  | { mode: 'explicit'; ids: string[] }
  | { mode: 'all_matching'; query: Record<string, unknown>; excluded_ids: string[] };

export function buildSelectionDescriptorPayload(
  sel: SelectionState,
  baseQuery: Record<string, unknown>,
): SelectionDescriptorPayload {
  if (sel.mode === 'explicit') {
    return { mode: 'explicit', ids: Array.from(sel.ids) };
  }
  return {
    mode: 'all_matching',
    query: {
      ...baseQuery,
      cursor_sort_at: null,
      cursor_str: null,
      cursor_str2: null,
      cursor_id: null,
      limit: null,
      offset: null,
    },
    excluded_ids: Array.from(sel.ids),
  };
}
