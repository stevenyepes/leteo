import { describe, expect, it } from 'vitest';
import type { RunRecord } from '../lib/history';
import type { Reconciliation } from '../lib/run';
import { shortDate, TREND_MAX_RUNS, trendOf } from './trend';

/* Unix seconds for a local wall-clock time, so the expected date holds in any time zone. */
function localSecs(year: number, month: number, day: number, hour = 12, minute = 0) {
  return new Date(year, month - 1, day, hour, minute).getTime() / 1000;
}

/** A Run started at `startedAt`; only its time and its Reconciliation matter to the trend. */
function run(
  startedAt: number,
  gainedBytes: number | null,
  notYetReturnedBytes: number | null = gainedBytes === null ? null : 0,
  changes: Partial<Reconciliation> = {},
): RunRecord {
  return {
    schemaVersion: 1,
    id: `${startedAt}-4242-0`,
    startedAt,
    endedAt: startedAt + 60,
    volume: { uuid: '8c5e2f41-9a7b-4d3c-b1e0-6f2a3d4c5b6a', fsType: 'btrfs', mountPoint: '/' },
    fingerprint: '66ae756a965e368f',
    plannedSteps: [],
    steps: [],
    reconciliation: {
      deletedBytes: 0,
      movedBytes: 0,
      availBeforeBytes: null,
      availAfterBytes: null,
      gainedBytes,
      notYetReturnedBytes,
      measuredAt: startedAt + 60,
      mayStillBeSettling: false,
      mayBeCompressed: false,
      ...changes,
    },
  };
}

/* Every number anywhere in the trend, so a NaN or Infinity cannot hide in a nested field. */
function numbersIn(value: unknown): number[] {
  if (typeof value === 'number') return [value];
  if (Array.isArray(value)) return value.flatMap(numbersIn);
  if (value !== null && typeof value === 'object') {
    return Object.entries(value)
      .filter(([key]) => key !== 'run')
      .flatMap(([, v]) => numbersIn(v));
  }
  return [];
}

describe('shortDate', () => {
  it('gives the day, an English month name and the year in local time', () => {
    expect(shortDate(localSecs(2026, 8, 3, 0, 5))).toBe('3 Aug 2026');
    expect(shortDate(localSecs(2026, 10, 5, 23, 55))).toBe('5 Oct 2026');
    expect(shortDate(localSecs(2025, 12, 31))).toBe('31 Dec 2025');
    expect(shortDate(localSecs(2026, 1, 1))).toBe('1 Jan 2026');
  });
});

describe('trendOf', () => {
  it('draws no bars from no Runs, with a zero total and only finite numbers', () => {
    const trend = trendOf([]);
    expect(trend.bars).toEqual([]);
    expect(trend.totalFreedBytes).toBe(0);
    expect(trend.notMeasuredCount).toBe(0);
    expect(trend.drawn).toBe(0);
    expect(trend.of).toBe(0);
    expect(trend.latestLabel).toBeNull();
    expect(trend.ticks).toEqual([{ value: 0, label: '0 B', y: trend.baseline }]);
    expect(trend.desc).toMatch(/Total freed \+0 B\.$/);
    expect(numbersIn(trend).every(Number.isFinite)).toBe(true);
  });

  it('draws one Run as a freed bar with its not-yet-returned part stacked on top', () => {
    const trend = trendOf([run(localSecs(2026, 10, 5), 88_000_000_000, 4_000_000_000)]);
    expect(trend.drawn).toBe(1);
    expect(trend.of).toBe(1);
    const [bar] = trend.bars;
    expect(bar.kind).toBe('measured');
    expect(bar.freedHeight).toBeGreaterThan(0);
    expect(bar.freedY + bar.freedHeight).toBeCloseTo(trend.baseline);
    expect(bar.notYetReturnedHeight).toBeGreaterThan(0);
    expect(bar.notYetReturnedY + bar.notYetReturnedHeight).toBeCloseTo(bar.freedY);
    expect(bar.title).toBe('5 Oct 2026: +88 GB freed, 4.0 GB not yet returned');
    expect(trend.latestLabel?.text).toBe('+88 GB');
    expect(trend.latestLabel?.x).toBeCloseTo(bar.x + bar.width / 2);
    expect(trend.totalFreedBytes).toBe(88_000_000_000);
    expect(trend.desc).toBe(
      'Space freed in 1 Run: 5 Oct 2026 +88 GB (4.0 GB not yet returned). Total freed +88 GB.',
    );
  });

  it('draws the newest 12 of 13 Runs oldest first, whatever order they arrive in', () => {
    const runs = Array.from({ length: 13 }, (_, i) =>
      run(localSecs(2026, 7, i + 1), (i + 1) * 1_000_000_000),
    ).reverse();
    const trend = trendOf(runs);
    expect(TREND_MAX_RUNS).toBe(12);
    expect(trend.drawn).toBe(12);
    expect(trend.of).toBe(13);
    expect(trend.bars).toHaveLength(12);
    expect(trend.bars[0].run.startedAt).toBe(localSecs(2026, 7, 2));
    expect(trend.bars[11].run.startedAt).toBe(localSecs(2026, 7, 13));
    const xs = trend.bars.map((bar) => bar.x);
    expect(xs).toEqual([...xs].sort((a, b) => a - b));
    expect(trend.desc).toMatch(/^Space freed in the last 12 of 13 Runs: 2 Jul 2026 \+2\.0 GB, /);
    expect(trend.desc).not.toMatch(/[ :]1 Jul 2026/);
    // The total covers every Run, the undrawn oldest one included: 1 + 2 + … + 13 GB.
    expect(trend.totalFreedBytes).toBe(91_000_000_000);
    expect(trend.desc).toMatch(/Total freed \+91 GB\.$/);
  });

  it('draws a Run that was not measured as a not-measured bar, never as 0', () => {
    const trend = trendOf([
      run(localSecs(2026, 9, 30), 58_000_000_000),
      run(localSecs(2026, 10, 5), null),
    ]);
    const bar = trend.bars[1];
    expect(bar.kind).toBe('not-measured');
    expect(bar.freedHeight).toBe(0);
    expect(bar.notYetReturnedHeight).toBe(0);
    expect(bar.title).toBe('5 Oct 2026: not measured');
    expect(trend.latestLabel?.text).toBe('not measured');
    expect(trend.notMeasuredCount).toBe(1);
    expect(trend.totalFreedBytes).toBe(58_000_000_000);
    expect(trend.desc).toBe(
      'Space freed in 2 Runs: 30 Sep 2026 +58 GB, 5 Oct 2026 not measured. ' +
        '1 not measured. Total freed +58 GB.',
    );
  });

  it('clamps a negative reading to no freed bar but states it signed', () => {
    const trend = trendOf([
      run(localSecs(2026, 9, 30), 10_000_000_000),
      run(localSecs(2026, 10, 5), -1_200_000_000, 3_000_000_000),
    ]);
    const bar = trend.bars[1];
    expect(bar.kind).toBe('measured');
    expect(bar.freedHeight).toBe(0);
    expect(bar.notYetReturnedHeight).toBeGreaterThan(0);
    expect(bar.notYetReturnedY + bar.notYetReturnedHeight).toBeCloseTo(trend.baseline);
    expect(bar.title).toBe('5 Oct 2026: −1.2 GB freed, 3.0 GB not yet returned');
    expect(trend.latestLabel?.text).toBe('−1.2 GB');
    expect(trend.desc).toContain('5 Oct 2026 −1.2 GB (3.0 GB not yet returned)');
    expect(trend.totalFreedBytes).toBe(8_800_000_000);
    expect(trend.desc).toMatch(/Total freed \+8\.8 GB\.$/);
  });

  it('signs a negative total with a minus sign', () => {
    const trend = trendOf([run(localSecs(2026, 10, 5), -1_200_000_000)]);
    expect(trend.totalFreedBytes).toBe(-1_200_000_000);
    expect(trend.desc).toMatch(/Total freed −1\.2 GB\.$/);
  });

  it('draws all-zero Runs with a single 0 tick and finite, zero-height bars', () => {
    const trend = trendOf([
      run(localSecs(2026, 10, 4), 0),
      run(localSecs(2026, 10, 5), null),
      run(localSecs(2026, 10, 6), -500, 0),
    ]);
    expect(trend.ticks).toEqual([{ value: 0, label: '0 B', y: trend.baseline }]);
    for (const bar of trend.bars) {
      expect(bar.freedHeight).toBe(0);
      expect(bar.notYetReturnedHeight).toBe(0);
    }
    expect(numbersIn(trend).every(Number.isFinite)).toBe(true);
  });

  it('labels the ticks and the total with formatBytes, rounding the scale up to a nice step', () => {
    const trend = trendOf([
      run(localSecs(2026, 9, 30), 58_000_000_000, 46_000_000_000),
      run(localSecs(2026, 10, 5), 88_000_000_000, 4_000_000_000),
    ]);
    // The tallest bar is 58 + 46 = 104 GB, so the scale tops out at the next step: 150 GB.
    expect(trend.ticks.map((tick) => tick.label)).toEqual(['0 B', '50 GB', '100 GB', '150 GB']);
    expect(trend.ticks[0].y).toBe(trend.baseline);
    expect(trend.ticks[3].y).toBeLessThan(trend.baseline);
    const tallest = trend.bars[0];
    expect(tallest.notYetReturnedY).toBeGreaterThan(trend.ticks[3].y);
    expect(trend.desc).toMatch(/Total freed \+146 GB\.$/);
  });
});
