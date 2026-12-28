import { describe, expect, it } from 'vitest';
import { folderDepth, formatBytes, formatItemCount } from './library';

describe('formatItemCount', () => {
  it('uses a singular label only for one item', () => {
    expect(formatItemCount(1)).toBe('1 item');
    expect(formatItemCount(1200)).toBe('1,200 items');
  });
});

describe('formatBytes', () => {
  it('formats byte sizes cleanly', () => {
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(2048)).toBe('2.0 KB');
  });
});

describe('folderDepth', () => {
  it('computes relative nesting depth under a root', () => {
    expect(folderDepth('D:\\Pictures', 'D:\\Pictures')).toBe(0);
    expect(folderDepth('D:\\Pictures\\2025\\Trip', 'D:\\Pictures')).toBe(2);
  });
});
