import { describe, expect, it } from 'vitest';
import type { FoundSoFar } from '../lib/scan';
import {
  formatElapsed,
  MAX_RUNNING_SHARE,
  mergeFound,
  sharePercent,
  walkMeterView,
  walkShare,
} from './scanProgress';

function found(id: string, totalBytes: number, label = id): FoundSoFar {
  return { id, category: 'package-caches', label, totalBytes, sizeComplete: true };
}

describe('walkShare', () => {
  it('is the counted bytes as a share of the used bytes', () => {
    expect(walkShare(25, 100)).toBe(0.25);
    expect(walkShare(0, 100)).toBe(0);
  });

  it('stays below done while the walk runs, even past the used bytes', () => {
    expect(walkShare(100, 100)).toBe(MAX_RUNNING_SHARE);
    expect(walkShare(250, 100)).toBe(MAX_RUNNING_SHARE);
    expect(sharePercent(walkShare(100, 100) ?? 0)).toBe(99);
  });

  it('is null when the Volume reports no used space', () => {
    expect(walkShare(10, 0)).toBeNull();
    expect(walkShare(10, Number.NaN)).toBeNull();
  });
});

describe('walkMeterView', () => {
  it('reads about a whole percentage of used space, on a 0–100 range', () => {
    expect(walkMeterView(419, 1000)).toEqual({
      share: 0.419,
      percent: 41,
      min: 0,
      max: 100,
      text: 'about 41% of used space',
    });
  });

  it('is null with no used space to measure against', () => {
    expect(walkMeterView(1, 0)).toBeNull();
  });
});

describe('sharePercent', () => {
  it('rounds down', () => {
    expect(sharePercent(0.419)).toBe(41);
    expect(sharePercent(0.999)).toBe(99);
    expect(sharePercent(0.29)).toBe(29);
  });
});

describe('formatElapsed', () => {
  it('reads minutes and seconds under an hour', () => {
    expect(formatElapsed(0)).toBe('0:00');
    expect(formatElapsed(4_999)).toBe('0:04');
    expect(formatElapsed(65_000)).toBe('1:05');
  });

  it('adds hours from an hour on', () => {
    expect(formatElapsed(3_723_000)).toBe('1:02:03');
  });

  it('never reads negative', () => {
    expect(formatElapsed(-5)).toBe('0:00');
  });
});

describe('mergeFound', () => {
  it('adds new Categories and replaces one with the same id, largest first', () => {
    const held = mergeFound([], [found('pacman', 10), found('journal', 30)]);
    expect(held.map((f) => f.id)).toEqual(['journal', 'pacman']);
    const next = mergeFound(held, [found('pacman', 50), found('npm', 5)]);
    expect(next.map((f) => [f.id, f.totalBytes])).toEqual([
      ['pacman', 50],
      ['journal', 30],
      ['npm', 5],
    ]);
  });

  it('orders equal sizes by label', () => {
    const merged = mergeFound([], [found('b', 1, 'Beta'), found('a', 1, 'Alpha')]);
    expect(merged.map((f) => f.label)).toEqual(['Alpha', 'Beta']);
  });

  it('returns the held list itself when nothing arrived', () => {
    const held = [found('pacman', 10)];
    expect(mergeFound(held, [])).toBe(held);
  });
});
