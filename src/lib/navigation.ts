import type { Folder, Root } from '../types';

export type FolderTreeNode = {
  folder: Folder;
  depth: number;
  parentPath: string | null;
  children: FolderTreeNode[];
};

export type FlatTreeRow = {
  node: FolderTreeNode;
  hasChildren: boolean;
  expanded: boolean;
};

export type BreadcrumbSibling = {
  label: string;
  path: string;
};

export type BreadcrumbSegment = {
  label: string;
  path: string;
  siblings: BreadcrumbSibling[];
};

export const normalizePath = (p: string): string =>
  p.replace(/^\\\\\?\\/, '').replace(/[\\/]+$/, '').replace(/\\/g, '/');

const parentOf = (normPath: string): string | null => {
  const idx = normPath.lastIndexOf('/');
  if (idx <= 0) return null;
  return normPath.slice(0, idx);
};

export function buildFolderTree(folders: Folder[], roots: Root[]): FolderTreeNode[] {
  const rootPaths = new Set(roots.map((r) => normalizePath(r.path)));
  const byNorm = new Map<string, FolderTreeNode>();

  for (const folder of folders) {
    const norm = normalizePath(folder.path);
    byNorm.set(norm, {
      folder,
      depth: 0,
      parentPath: null,
      children: [],
    });
  }

  const topNodes: FolderTreeNode[] = [];
  for (const [norm, node] of byNorm.entries()) {
    if (rootPaths.has(norm)) {
      topNodes.push(node);
      continue;
    }
    const parentNorm = parentOf(norm);
    const parent = parentNorm ? byNorm.get(parentNorm) : undefined;
    if (parent) {
      node.parentPath = parent.folder.path;
      parent.children.push(node);
    } else {
      topNodes.push(node);
    }
  }

  const assignDepthAndSort = (list: FolderTreeNode[], depth: number) => {
    list.sort((a, b) => a.folder.name.localeCompare(b.folder.name, undefined, { sensitivity: 'base' }));
    for (const n of list) {
      n.depth = depth;
      assignDepthAndSort(n.children, depth + 1);
    }
  };
  assignDepthAndSort(topNodes, 0);
  return topNodes;
}

export function flattenVisibleTree(
  nodes: FolderTreeNode[],
  expandedPaths: Set<string>,
): FlatTreeRow[] {
  const out: FlatTreeRow[] = [];
  const visit = (list: FolderTreeNode[]) => {
    for (const node of list) {
      const hasChildren = node.children.length > 0;
      const expanded = hasChildren && expandedPaths.has(node.folder.path);
      out.push({ node, hasChildren, expanded });
      if (expanded) {
        visit(node.children);
      }
    }
  };
  visit(nodes);
  return out;
}

export function buildBreadcrumbs(
  selectedFolder: string | null,
  folders: Folder[],
  roots: Root[],
): BreadcrumbSegment[] {
  if (!selectedFolder) return [];
  const folderByNorm = new Map(folders.map((f) => [normalizePath(f.path), f]));
  const rootNorms = new Set(roots.map((r) => normalizePath(r.path)));
  const activeNorm = normalizePath(selectedFolder);

  // Walk up from selected folder to indexed root
  const chain: Folder[] = [];
  let cur: string | null = activeNorm;
  while (cur) {
    const f = folderByNorm.get(cur);
    if (f) chain.push(f);
    if (rootNorms.has(cur)) break;
    cur = parentOf(cur);
  }
  chain.reverse();

  return chain.map((seg, idx) => {
    const segNorm = normalizePath(seg.path);
    const parentNorm = idx === 0 ? null : normalizePath(chain[idx - 1].path);
    const siblings = folders
      .filter((f) => {
        const fn = normalizePath(f.path);
        if (parentNorm === null) {
          return rootNorms.has(fn) && fn !== segNorm;
        }
        return parentOf(fn) === parentNorm && fn !== segNorm;
      })
      .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }))
      .map((f) => ({ label: f.name, path: f.path }));

    return {
      label: idx === 0 ? seg.name || normalizePath(seg.path) : seg.name,
      path: seg.path,
      siblings,
    };
  });
}
