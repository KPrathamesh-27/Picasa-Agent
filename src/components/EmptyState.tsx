import React from 'react';

export function EmptyState({
  title,
  description,
  actionLabel,
  onAction,
}: {
  title: string;
  description: string;
  actionLabel?: string;
  onAction?: () => void;
}) {
  return (
    <div className="v25-empty">
      <div className="v25-empty-title">{title}</div>
      <p className="v25-empty-desc">{description}</p>
      {actionLabel && onAction && (
        <button type="button" className="mini" onClick={onAction}>
          {actionLabel}
        </button>
      )}
    </div>
  );
}
