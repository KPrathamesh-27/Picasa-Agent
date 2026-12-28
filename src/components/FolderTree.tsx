import React, { useEffect, useMemo, useRef, useState } from 'react';
import { buildFolderTree, flattenVisibleTree } from '../lib/navigation';
import type { Folder, Root } from '../types';

export function FolderTree({
  folders,
  roots,
  selectedFolder,
  active,
  onSelectFolder,
}: {
  folders: Folder[];
  roots: Root[];
  selectedFolder: string | null;
  active: boolean;
  onSelectFolder: (path: string) => void;
}) {
  const tree = useMemo(() => buildFolderTree(folders, roots), [folders, roots]);
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const [focusedPath, setFocusedPath] = useState<string | null>(null);
  const itemRefs = useRef<Map<string, HTMLDivElement>>(new Map());

  // Lazily expand top-level root folders once roots load
  useEffect(() => {
    if (tree.length === 0) return;
    setExpanded((prev) => {
      if (prev.size > 0) return prev;
      return new Set(tree.map((n) => n.folder.path));
    });
  }, [tree]);

  const rows = useMemo(() => flattenVisibleTree(tree, expanded), [tree, expanded]);

  useEffect(() => {
    if (selectedFolder) {
      setFocusedPath(selectedFolder);
    } else if (!focusedPath && rows.length > 0) {
      setFocusedPath(rows[0].node.folder.path);
    }
  }, [selectedFolder, focusedPath, rows]);

  const toggleExpand = (path: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  };

  const focusRow = (path: string) => {
    setFocusedPath(path);
    itemRefs.current.get(path)?.focus();
  };

  const handleKeyDown = (e: React.KeyboardEvent, rowIndex: number) => {
    const row = rows[rowIndex];
    if (!row) return;
    const path = row.node.folder.path;

    if (e.key === 'ArrowDown') {
      e.preventDefault();
      const next = rows[Math.min(rows.length - 1, rowIndex + 1)];
      if (next) focusRow(next.node.folder.path);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      const prev = rows[Math.max(0, rowIndex - 1)];
      if (prev) focusRow(prev.node.folder.path);
    } else if (e.key === 'ArrowRight') {
      e.preventDefault();
      if (row.hasChildren && !row.expanded) {
        toggleExpand(path);
      } else if (row.hasChildren && row.expanded && row.node.children[0]) {
        focusRow(row.node.children[0].folder.path);
      }
    } else if (e.key === 'ArrowLeft') {
      e.preventDefault();
      if (row.hasChildren && row.expanded) {
        toggleExpand(path);
      } else if (row.node.parentPath) {
        focusRow(row.node.parentPath);
      }
    } else if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      onSelectFolder(path);
    }
  };

  if (rows.length === 0) return null;

  return (
    <div className="folder-tree" role="tree" aria-label="Folder hierarchy">
      {rows.map((row, idx) => {
        const { node, hasChildren, expanded: isExpanded } = row;
        const path = node.folder.path;
        const isSelected = active && selectedFolder === path;
        const isTabTarget = (focusedPath ?? rows[0]?.node.folder.path) === path;

        return (
          <div
            key={node.folder.id}
            ref={(el) => {
              if (el) itemRefs.current.set(path, el);
              else itemRefs.current.delete(path);
            }}
            role="treeitem"
            aria-expanded={hasChildren ? isExpanded : undefined}
            aria-selected={isSelected}
            tabIndex={isTabTarget ? 0 : -1}
            className={`tree-row ${isSelected ? 'active' : ''}`}
            style={{ paddingLeft: `${8 + node.depth * 14}px` }}
            title={path}
            onClick={() => {
              setFocusedPath(path);
              onSelectFolder(path);
            }}
            onKeyDown={(e) => handleKeyDown(e, idx)}
          >
            {node.depth > 0 && (
              <span
                className="tree-guide"
                style={{ left: `${8 + (node.depth - 1) * 14 + 9}px` }}
                aria-hidden="true"
              />
            )}
            {hasChildren ? (
              <button
                type="button"
                className="tree-chevron"
                aria-label={isExpanded ? `Collapse ${node.folder.name}` : `Expand ${node.folder.name}`}
                tabIndex={-1}
                onClick={(e) => {
                  e.stopPropagation();
                  toggleExpand(path);
                }}
              >
                {isExpanded ? '⌄' : '›'}
              </button>
            ) : (
              <span className="tree-chevron-spacer" aria-hidden="true" />
            )}
            <svg
              className="tree-icon"
              width="14"
              height="14"
              viewBox="0 0 16 16"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.4"
              aria-hidden="true"
            >
              <path d="M1.5 3.5h4.2l1.3 1.5h7.5v7.5h-13z" />
            </svg>
            <span className="tree-label">{node.folder.name}</span>
            {node.folder.file_count > 0 && (
              <em className="tree-count">{node.folder.file_count}</em>
            )}
          </div>
        );
      })}
    </div>
  );
}
