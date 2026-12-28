export const formatItemCount = (count: number) =>
  `${count.toLocaleString()} item${count === 1 ? '' : 's'}`;

export const formatBytes = (bytes: number): string => {
  if (bytes < 1024) return `${bytes} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let value = bytes / 1024;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  return `${value.toFixed(1)} ${units[idx]}`;
};

export const folderDepth = (folderPath: string, rootPath: string): number => {
  const norm = (p: string) => p.replace(/[\\/]+$/, '').replace(/\\/g, '/');
  const f = norm(folderPath);
  const r = norm(rootPath);
  if (f === r || !f.startsWith(r)) return 0;
  const rel = f.slice(r.length).replace(/^\/+/, '');
  return rel ? rel.split('/').length : 0;
};

export const formatDate = (epochSec: number): string => {
  if (!epochSec) return 'Unknown';
  return new Date(epochSec * 1000).toLocaleDateString(undefined, {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
  });
};

export const formatMonthHeader = (epochSec: number): string => {
  if (!epochSec) return 'Unknown Date';
  return new Date(epochSec * 1000).toLocaleDateString(undefined, {
    year: 'numeric',
    month: 'long',
  });
};
