import { describe, expect, it } from 'vitest';
import { computeEtaLabel, formatDurationMs } from './ProcessesView';

describe('ProcessesView helpers', () => {
  it('formats durations cleanly across seconds, minutes, and hours', () => {
    expect(formatDurationMs(45_000)).toBe('45s');
    expect(formatDurationMs(86_000)).toBe('1m 26s');
    expect(formatDurationMs(3_840_000)).toBe('1h 04m');
  });

  it('computes ETA, Completed, and Cancelled labels', () => {
    expect(computeEtaLabel(0.5, 500, false)).toBe('Calculating ETA…');
    expect(computeEtaLabel(25, 10_000, false)).toBe('ETA ~30s');
    expect(computeEtaLabel(100, 10_000, true)).toBe('Completed');
    expect(computeEtaLabel(100, 10_000, true, true)).toBe('Cancelled');
  });
});
