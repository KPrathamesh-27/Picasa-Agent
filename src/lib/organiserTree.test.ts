import { describe, expect, it } from 'vitest';
import type { ProposedFolderNode } from '../types';
import { flattenProposedTree, nextTreeKeyAction } from './organiserTree';

const sampleNodes: ProposedFolderNode[] = [
  {
    id: 'n1',
    parent_id: null,
    name: '2025',
    is_protected: false,
    is_uncertain_default: false,
    rationale: 'Year',
    confidence_avg: 0.9,
    file_ids: [],
  },
  {
    id: 'n2',
    parent_id: 'n1',
    name: 'Travel',
    is_protected: true,
    is_uncertain_default: false,
    rationale: 'Travel',
    confidence_avg: 0.85,
    file_ids: ['m1', 'm2'],
  },
  {
    id: 'n3',
    parent_id: null,
    name: 'Unsorted',
    is_protected: false,
    is_uncertain_default: true,
    rationale: 'Low confidence',
    confidence_avg: 0.25,
    file_ids: ['m3'],
  },
];

describe('organiserTree keyboard & flattening', () => {
  it('flattens hierarchy respecting expanded state and supports Arrow key navigation', () => {
    const expanded = new Set<string>();
    const collapsed = flattenProposedTree(sampleNodes, expanded);
    expect(collapsed.map((r) => r.node.id)).toEqual(['n1', 'n3']);

    const right = nextTreeKeyAction('ArrowRight', collapsed, 'n1', expanded);
    expect(right).toEqual({ toggleExpandId: 'n1' });

    expanded.add('n1');
    const open = flattenProposedTree(sampleNodes, expanded);
    expect(open.map((r) => `${r.depth}:${r.node.id}`)).toEqual(['0:n1', '1:n2', '0:n3']);

    expect(nextTreeKeyAction('ArrowDown', open, 'n1', expanded)).toEqual({ selectId: 'n2' });
    expect(nextTreeKeyAction('ArrowLeft', open, 'n2', expanded)).toEqual({ selectId: 'n1' });
  });
});
