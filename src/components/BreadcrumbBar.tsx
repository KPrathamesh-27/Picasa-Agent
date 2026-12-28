import React, { useEffect, useMemo, useState } from 'react';
import { buildBreadcrumbs } from '../lib/navigation';
import type { Folder, Root } from '../types';

export function BreadcrumbBar({
  selectedFolder,
  folders,
  roots,
  onSelectFolder,
  onSelectAll,
}: {
  selectedFolder: string | null;
  folders: Folder[];
  roots: Root[];
  onSelectFolder: (path: string) => void;
  onSelectAll: () => void;
}) {
  const [openMenuPath, setOpenMenuPath] = useState<string | null>(null);
  const segments = useMemo(
    () => buildBreadcrumbs(selectedFolder, folders, roots),
    [selectedFolder, folders, roots],
  );

  useEffect(() => {
    const close = () => setOpenMenuPath(null);
    window.addEventListener('click', close);
    return () => window.removeEventListener('click', close);
  }, []);

  if (segments.length === 0) return null;

  return (
    <nav className="breadcrumbs" aria-label="Breadcrumb">
      <button type="button" className="crumb-btn" onClick={onSelectAll}>
        Library
      </button>
      {segments.map((seg, idx) => {
        const isLast = idx === segments.length - 1;
        const menuOpen = openMenuPath === seg.path;
        return (
          <div key={seg.path} className="crumb-group">
            <span className="crumb-sep" aria-hidden="true">
              ›
            </span>
            <button
              type="button"
              className={`crumb-btn ${isLast ? 'current' : ''}`}
              aria-current={isLast ? 'location' : undefined}
              onClick={() => onSelectFolder(seg.path)}
            >
              {seg.label}
            </button>
            {seg.siblings.length > 0 && (
              <div className="crumb-sib-wrap" onClick={(e) => e.stopPropagation()}>
                <button
                  type="button"
                  className="crumb-sib-toggle"
                  aria-label={`Switch sibling folder for ${seg.label}`}
                  aria-expanded={menuOpen}
                  aria-haspopup="menu"
                  onClick={() => setOpenMenuPath(menuOpen ? null : seg.path)}
                >
                  ▾
                </button>
                {menuOpen && (
                  <div className="crumb-dropdown" role="menu">
                    {seg.siblings.map((sib) => (
                      <button
                        key={sib.path}
                        type="button"
                        role="menuitem"
                        className="crumb-dropdown-item"
                        onClick={() => {
                          setOpenMenuPath(null);
                          onSelectFolder(sib.path);
                        }}
                      >
                        {sib.label}
                      </button>
                    ))}
                  </div>
                )}
              </div>
            )}
          </div>
        );
      })}
    </nav>
  );
}
