import type { ProposedFolderNode } from '../types';

export type FlatTreeRow = {
  node: ProposedFolderNode;
  depth: number;
  hasChildren: boolean;
};

/** Flattens `nodes` in deterministic parent-child order, respecting `expanded` IDs. */
export function flattenProposedTree(
  nodes: ProposedFolderNode[],
  expanded: Set<string>,
): FlatTreeRow[] {
  const byParent = new Map<string | null, ProposedFolderNode[]>();
  for (const n of nodes) {
    const key = n.parent_id ?? null;
    const list = byParent.get(key);
    if (list) list.push(n);
    else byParent.set(key, [n]);
  }
  const out: FlatTreeRow[] = [];
  const visit = (parentId: string | null, depth: number) => {
    const children = byParent.get(parentId) ?? [];
    for (const node of children) {
      const hasChildren = (byParent.get(node.id)?.length ?? 0) > 0;
      out.push({ node, depth, hasChildren });
      if (hasChildren && expanded.has(node.id)) {
        visit(node.id, depth + 1);
      }
    }
  };
  visit(null, 0);
  return out;
}

/** Computes next focused node ID for ArrowUp/ArrowDown/ArrowLeft/ArrowRight keyboard tree navigation. */
export function nextTreeKeyAction(
  key: string,
  rows: FlatTreeRow[],
  selectedId: string | null,
  expanded: Set<string>,
): { selectId?: string; toggleExpandId?: string } {
  if (rows.length === 0) return {};
  const idx = Math.max(
    0,
    rows.findIndex((r) => r.node.id === selectedId),
  );
  const current = rows[idx];
  if (key === 'ArrowDown') {
    const next = rows[Math.min(rows.length - 1, idx + 1)];
    return { selectId: next.node.id };
  }
  if (key === 'ArrowUp') {
    const prev = rows[Math.max(0, idx - 1)];
    return { selectId: prev.node.id };
  }
  if (key === 'ArrowRight' && current?.hasChildren) {
    if (!expanded.has(current.node.id)) {
      return { toggleExpandId: current.node.id };
    }
    const child = rows[idx + 1];
    if (child && child.node.parent_id === current.node.id) {
      return { selectId: child.node.id };
    }
  }
  if (key === 'ArrowLeft' && current) {
    if (current.hasChildren && expanded.has(current.node.id)) {
      return { toggleExpandId: current.node.id };
    }
    if (current.node.parent_id) {
      return { selectId: current.node.parent_id };
    }
  }
  return {};
}
