import { describe, expect, it } from 'vitest';
import type { Media } from '../types';
import {
  MAX_RETAINED_PAGES,
  PAGE_SIZE,
  applyInitialPage,
  appendWindowPage,
  buildSelectionDescriptorPayload,
  cursorFromMedia,
  emptySelection,
  flattenWindow,
  formatSelectionLabel,
  isItemSelected,
  prependWindowPage,
  selectAllMatching,
  toggleSelectionItem,
  windowStartPage,
} from './pagedWindow';

function makePage(pageIndex: number, count = PAGE_SIZE): Media[] {
  return Array.from({ length: count }, (_, i) => {
    const seq = pageIndex * PAGE_SIZE + i;
    return {
      id: `m-${seq}`,
      path: `D:\\Photos\\img_${seq}.jpg`,
      filename: `img_${seq}.jpg`,
      mime_type: 'image/jpeg',
      size_bytes: 100_000,
      width: 1920,
      height: 1080,
      modified_at: '2026-12-27T00:00:00Z',
      sort_at: 2_000_000_000 - seq,
      capture_at: 2_000_000_000 - seq,
      thumbnail_path: null,
      is_favourite: false,
      rating: 0,
    };
  });
}

describe('pagedWindow bounded retention', () => {
  it('bounds retained Media objects to <= 5 pages across 120 scrolled pages and supports backward keyset reload', () => {
    let win = applyInitialPage(1, makePage(0));
    let totalEvicted = 0;

    for (let p = 1; p < 120; p += 1) {
      const res = appendWindowPage(win, p, makePage(p));
      win = res.state;
      totalEvicted += res.evictedTopCount;
      expect(win.pages.length).toBeLessThanOrEqual(MAX_RETAINED_PAGES);
      expect(flattenWindow(win).length).toBeLessThanOrEqual(MAX_RETAINED_PAGES * PAGE_SIZE);
    }

    expect(windowStartPage(win)).toBe(115);
    expect(totalEvicted).toBe(115 * PAGE_SIZE);
    // Stored cursor allows backward keyset reload of page 114 without deep OFFSET.
    expect(win.pageCursors[114]).toEqual({
      sort_at: 2_000_000_000 - (114 * PAGE_SIZE - 1),
      id: `m-${114 * PAGE_SIZE - 1}`,
    });

    const back = prependWindowPage(win, 114, makePage(114));
    expect(back.prependedCount).toBe(PAGE_SIZE);
    expect(windowStartPage(back.state)).toBe(114);
    expect(back.state.pages.length).toBe(MAX_RETAINED_PAGES);
    expect(back.state.hasMore).toBe(true);
  });

  it('handles empty results and end-of-list partial pages cleanly', () => {
    const empty = applyInitialPage(1, []);
    expect(flattenWindow(empty)).toEqual([]);
    expect(empty.hasMore).toBe(false);

    const partial = applyInitialPage(2, makePage(0, 37));
    expect(flattenWindow(partial).length).toBe(37);
    expect(partial.hasMore).toBe(false);
  });

  it('discards out-of-order/stale page responses and preserves selection across evicted pages', () => {
    let win = applyInitialPage(1, makePage(0));
    let sel = emptySelection();
    sel = toggleSelectionItem(sel, 'm-5'); // on page 0

    for (let p = 1; p <= 6; p += 1) {
      win = appendWindowPage(win, p, makePage(p)).state;
    }
    // Page 0 is now evicted, but selection remains intact by ID.
    expect(windowStartPage(win)).toBe(2);
    expect(isItemSelected(sel, 'm-5')).toBe(true);

    // Out-of-order page index is ignored.
    const stale = appendWindowPage(win, 3, makePage(3));
    expect(stale.state).toBe(win);

    // Compact Select-All with exclusion never materializes all IDs.
    let allSel = selectAllMatching();
    allSel = toggleSelectionItem(allSel, 'm-5');
    expect(isItemSelected(allSel, 'm-5')).toBe(false);
    expect(isItemSelected(allSel, 'm-99999')).toBe(true);
    expect(formatSelectionLabel(allSel)).toBe('All matching except 1');
  });

  it('benchmarks 100+ page scroll throughput and retained object bound', () => {
    const t0 = performance.now();
    let win = applyInitialPage(1, makePage(0));
    for (let p = 1; p < 150; p += 1) {
      win = appendWindowPage(win, p, makePage(p)).state;
    }
    const elapsedMs = performance.now() - t0;
    const retained = flattenWindow(win).length;
    expect(retained).toBe(500);
    expect(elapsedMs).toBeLessThan(200);
  });

  it('builds exact keyset cursors for all 5 sort orders', () => {
    const item = makePage(0, 1)[0];
    expect(cursorFromMedia(item, 'date_desc')).toEqual({ sort_at: item.sort_at, id: item.id });
    expect(cursorFromMedia(item, 'date_asc')).toEqual({ sort_at: item.sort_at, id: item.id });
    expect(cursorFromMedia(item, 'name_asc')).toEqual({ sort_at: 0, str: item.filename, id: item.id });
    expect(cursorFromMedia(item, 'size_desc')).toEqual({ sort_at: item.size_bytes, id: item.id });
    expect(cursorFromMedia(item, 'type_asc')).toEqual({
      sort_at: 0,
      str: item.mime_type,
      str2: item.filename,
      id: item.id,
    });
  });

  it('builds explicit and all_matching SelectionDescriptor payloads without materializing IDs', () => {
    let explicit = emptySelection();
    explicit = toggleSelectionItem(explicit, 'm-1');
    explicit = toggleSelectionItem(explicit, 'm-2');
    expect(buildSelectionDescriptorPayload(explicit, { search: 'trip' })).toEqual({
      mode: 'explicit',
      ids: ['m-1', 'm-2'],
    });

    let allSel = selectAllMatching();
    allSel = toggleSelectionItem(allSel, 'm-9');
    expect(
      buildSelectionDescriptorPayload(allSel, {
        search: 'trip',
        sort_by: 'name_asc',
        cursor_sort_at: 123,
        cursor_str: 'a.jpg',
        cursor_str2: 'b.jpg',
        cursor_id: 'm-0',
        limit: 100,
        offset: 0,
      }),
    ).toEqual({
      mode: 'all_matching',
      query: {
        search: 'trip',
        sort_by: 'name_asc',
        cursor_sort_at: null,
        cursor_str: null,
        cursor_str2: null,
        cursor_id: null,
        limit: null,
        offset: null,
      },
      excluded_ids: ['m-9'],
    });
  });
});
