import { describe, expect, it } from 'vitest';
import { buildBreadcrumbs, buildFolderTree, flattenVisibleTree } from './navigation';
import type { Folder, Root } from '../types';

const roots: Root[] = [
  { id: 'r1', path: 'D:\\Pictures', file_count: 10, total_bytes: 1000 },
];

const folders: Folder[] = [
  { id: 1, root_id: 'r1', path: 'D:\\Pictures', name: 'Pictures', file_count: 2, total_bytes: 200 },
  { id: 2, root_id: 'r1', path: 'D:\\Pictures\\2026', name: '2026', file_count: 0, total_bytes: 0 },
  { id: 3, root_id: 'r1', path: 'D:\\Pictures\\2026\\Goa Trip', name: 'Goa Trip', file_count: 5, total_bytes: 500 },
  { id: 4, root_id: 'r1', path: 'D:\\Pictures\\2026\\Diwali', name: 'Diwali', file_count: 3, total_bytes: 300 },
  { id: 5, root_id: 'r1', path: 'D:\\Pictures\\2025', name: '2025', file_count: 1, total_bytes: 100 },
];

describe('buildFolderTree and flattenVisibleTree', () => {
  it('builds nested hierarchy and respects expanded state', () => {
    const tree = buildFolderTree(folders, roots);
    expect(tree).toHaveLength(1);
    expect(tree[0].folder.name).toBe('Pictures');
    expect(tree[0].children.map((c) => c.folder.name)).toEqual(['2025', '2026']);

    const collapsed = flattenVisibleTree(tree, new Set());
    expect(collapsed.map((r) => r.node.folder.name)).toEqual(['Pictures']);

    const rootExpanded = flattenVisibleTree(tree, new Set(['D:\\Pictures']));
    expect(rootExpanded.map((r) => r.node.folder.name)).toEqual(['Pictures', '2025', '2026']);

    const allExpanded = flattenVisibleTree(tree, new Set(['D:\\Pictures', 'D:\\Pictures\\2026']));
    expect(allExpanded.map((r) => r.node.folder.name)).toEqual([
      'Pictures',
      '2025',
      '2026',
      'Diwali',
      'Goa Trip',
    ]);
  });
});

describe('buildBreadcrumbs', () => {
  it('produces clickable segments with sibling folders at each level', () => {
    const crumbs = buildBreadcrumbs('D:\\Pictures\\2026\\Goa Trip', folders, roots);
    expect(crumbs.map((c) => c.label)).toEqual(['Pictures', '2026', 'Goa Trip']);
    expect(crumbs[1].siblings.map((s) => s.label)).toEqual(['2025']);
    expect(crumbs[2].siblings.map((s) => s.label)).toEqual(['Diwali']);
  });
});
