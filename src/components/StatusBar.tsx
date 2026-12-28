import React from 'react';

export function StatusBar({
  totalCount,
  visibleCount,
  activeTitle,
  selectionLabel,
  activeTaskCount,
  onOpenProcesses,
  aiSearchMode,
}: {
  totalCount: number;
  visibleCount: number;
  activeTitle: string;
  selectionLabel: string | null;
  activeTaskCount: number;
  onOpenProcesses: () => void;
  aiSearchMode: boolean;
}) {
  return (
    <footer className="v25-statusbar" role="status" aria-live="polite">
      <div className="v25-status-group">
        <span className="v25-status-item">
          <strong>{activeTitle}</strong>
        </span>
        <span className="v25-status-sep">|</span>
        <span className="v25-status-item tabular-nums">
          {visibleCount.toLocaleString()} shown · {totalCount.toLocaleString()} indexed
        </span>
        {selectionLabel && (
          <>
            <span className="v25-status-sep">|</span>
            <span className="v25-status-item v25-status-accent">{selectionLabel}</span>
          </>
        )}
        {aiSearchMode && (
          <>
            <span className="v25-status-sep">|</span>
            <span className="v25-status-item v25-status-accent">CLIP Semantic Search</span>
          </>
        )}
      </div>
      <div className="v25-status-group">
        <button
          type="button"
          className={`v25-status-btn ${activeTaskCount > 0 ? 'busy' : ''}`}
          onClick={onOpenProcesses}
          title="View background processes"
        >
          {activeTaskCount > 0
            ? `${activeTaskCount} background task${activeTaskCount === 1 ? '' : 's'} running`
            : 'Ready'}
        </button>
      </div>
    </footer>
  );
}
