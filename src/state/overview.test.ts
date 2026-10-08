import { describe, expect, it } from 'vitest';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import { deriveOverview } from './overview';

function item(
  path: string,
  safety: ScanItem['safety'],
  sizeBytes: number,
  changes: Partial<ScanItem> = {},
): ScanItem {
  return {
    path,
    category: 'build-artifacts',
    safety,
    clean: { kind: 'remove-tree', path },
    sizeBytes,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'cargo-target',
    label: path,
    recurrenceTip: null,
    note: null,
    preselected: false,
    sizeComplete: true,
    command: `rm -- ${path}`,
    ...changes,
  };
}

function result(
  id: string,
  items: ScanItem[],
  changes: Partial<CategoryResult> = {},
): CategoryResult {
  return {
    id,
    category: 'build-artifacts',
    label: id,
    items,
    readings: [],
    totalBytes: items.reduce((sum, entry) => sum + entry.sizeBytes, 0),
    error: null,
    denied: null,
    ...changes,
  };
}

function report(
  categories: CategoryResult[],
  volumeChanges: Partial<ScanReport['volume']> = {},
): ScanReport {
  return {
    volume: {
      uuid: 'volume',
      fsType: 'ext4',
      encrypted: false,
      sizeBytes: 1_000,
      usedBytes: 600,
      availBytes: 300,
      mounts: [],
      containsHome: false,
      ...volumeChanges,
    },
    categories,
    denied: [],
    unclaimedBytes: 0,
    durationMs: 0,
    scannedAt: 1_700_000_000,
    snapperConfigured: false,
    pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
  };
}

describe('deriveOverview cards', () => {
  it('keeps report order and makes a mixed card safe while keeping amber paths out of its toggle set', () => {
    const safe = item('/safe', 'regenerates', 120);
    const amber = item('/amber', 'your-call', 80);
    const later = item('/later', 'your-call', 30);
    const overview = deriveOverview(
      report([result('mixed', [safe, amber]), result('later', [later])]),
      new Set(),
    );

    expect(overview.cards.map((card) => card.id)).toEqual(['mixed', 'later']);
    expect(overview.cards[0]).toMatchObject({
      tone: 'safe',
      emeraldPaths: ['/safe'],
      detail: '2 items · 1 need your call',
      sizeBytes: 200,
    });
    expect(overview.cards[1]).toMatchObject({
      tone: 'decision',
      emeraldPaths: [],
      detail: '1 item',
    });
  });

  it('omits zero-Item results and lists errored results without cards', () => {
    const empty = result('empty', []);
    const failed = result('failed', [], { label: 'Broken probe', error: 'access denied' });
    const overview = deriveOverview(report([empty, failed]), new Set());

    expect(overview.cards).toEqual([]);
    expect(overview.errors).toEqual([
      { id: 'failed', label: 'Broken probe', error: 'access denied' },
    ]);
  });

  it('preserves distinct detector ids for errored results with the same label', () => {
    const first = result('first-probe', [], { label: 'Shared label', error: 'first failed' });
    const second = result('second-probe', [], { label: 'Shared label', error: 'second failed' });

    expect(deriveOverview(report([first, second]), new Set()).errors).toEqual([
      { id: 'first-probe', label: 'Shared label', error: 'first failed' },
      { id: 'second-probe', label: 'Shared label', error: 'second failed' },
    ]);
  });

  it('marks incomplete size as a lower bound, passes through the first command, and counts distinct extra commands', () => {
    const first = item('/first', 'regenerates', 150, {
      sizeComplete: false,
      command: "rm -- '/first'",
    });
    const same = item('/same', 'regenerates', 50, { command: "rm -- '/first'" });
    const other = item('/other', 'regenerates', 25, {
      command: 'tool prune --unused',
      clean: { kind: 'privileged', op: { op: 'coredump-clean' } },
    });
    const card = deriveOverview(
      report([result('commands', [first, same, other], { totalBytes: 250 })]),
      new Set(),
    ).cards[0];

    expect(card).toMatchObject({
      sizeBytes: 250,
      size: '≥ 250 B',
      command: "rm -- '/first'",
      moreCommands: 1,
      sudo: true,
    });
  });

  it('sets pressed to false, mixed, or true from emerald paths only', () => {
    const safeA = item('/safe-a', 'regenerates', 10);
    const safeB = item('/safe-b', 'regenerates', 20);
    const amber = item('/amber', 'your-call', 30);
    const scan = report([result('mixed', [safeA, safeB, amber])]);

    expect(deriveOverview(scan, new Set()).cards[0]?.pressed).toBe('false');
    expect(deriveOverview(scan, new Set([amber.path])).cards[0]?.pressed).toBe('false');
    expect(deriveOverview(scan, new Set([safeA.path])).cards[0]?.pressed).toBe('mixed');
    expect(deriveOverview(scan, new Set([safeA.path, safeB.path])).cards[0]?.pressed).toBe('true');
  });
});

describe('deriveOverview totals and copy', () => {
  it('clamps reclaim to used space and counts selected Items and categories', () => {
    const first = item('/first', 'regenerates', 400);
    const second = item('/second', 'your-call', 500);
    const scan = report([result('first', [first]), result('second', [second])]);
    const overview = deriveOverview(scan, new Set([first.path, second.path]));

    expect(overview.selectedBytes).toBe(900);
    expect(overview.capacity).toEqual({
      keptBytes: 0,
      reclaimBytes: 600,
      freeBytes: 300,
      keptShare: 0,
      reclaimShare: 600 / 900,
      freeShare: 300 / 900,
    });
    expect(overview.stats.selectedToReclaim).toEqual({
      label: 'Selected to reclaim',
      value: '900 B',
      hint: '2 of 2 categories',
    });
    expect(overview.stats.freeAfterPlan).toEqual({
      label: 'Free after plan',
      value: '900 B',
      hint: '90% of 1.0 kB',
    });
  });

  it('gives zero shares and zero-percent hints for a zero-size Volume', () => {
    const overview = deriveOverview(
      report([], { sizeBytes: 0, usedBytes: 0, availBytes: 0 }),
      new Set(),
    );

    expect(overview.capacity).toEqual({
      keptBytes: 0,
      reclaimBytes: 0,
      freeBytes: 0,
      keptShare: 0,
      reclaimShare: 0,
      freeShare: 0,
    });
    expect(overview.stats.freeNow).toEqual({ label: 'Free now', value: '0 B', hint: '0% of 0 B' });
    expect(overview.stats.freeAfterPlan).toEqual({
      label: 'Free after plan',
      value: '0 B',
      hint: '0% of 0 B',
    });
  });

  it('counts every amber Item in Needs your call, even when selected', () => {
    const safe = item('/safe', 'regenerates', 100);
    const amberA = item('/amber-a', 'your-call', 70);
    const amberB = item('/amber-b', 'your-call', 80);
    const overview = deriveOverview(
      report([result('mixed', [safe, amberA]), result('amber', [amberB])]),
      new Set([amberA.path]),
    );

    expect(overview.stats.needsYourCall).toEqual({
      label: 'Needs your call',
      value: '150 B',
      hint: '2 items',
    });
    expect(overview.stats.freeNow).toEqual({
      label: 'Free now',
      value: '300 B',
      hint: '30% of 1.0 kB',
    });
  });

  it('uses singular and plural denied-path headings', () => {
    const scan = report([]);
    scan.denied = [{ path: '/one', reason: 'unreadable', uid: null, mode: null }];
    expect(deriveOverview(scan, new Set()).deniedHeading).toBe("1 path couldn't be read");
    scan.denied.push({ path: '/two', reason: 'permission-denied', uid: null, mode: null });
    expect(deriveOverview(scan, new Set()).deniedHeading).toBe("2 paths couldn't be read");
  });
});
