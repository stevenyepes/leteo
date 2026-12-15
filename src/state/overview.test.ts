import { describe, expect, it } from 'vitest';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import { qualifiedKey } from './itemKey';
import { deriveOverview, keptNote } from './overview';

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
    unavailable: null,
    preselected: false,
    protected: false,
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
      emeraldKeys: ['/safe'],
      detail: '2 items · 1 need your call',
      sizeBytes: 200,
    });
    expect(overview.cards[1]).toMatchObject({
      tone: 'decision',
      emeraldKeys: [],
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
      gated: true,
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

  it('leaves protected emerald Items out of the toggle set and counts protected Items', () => {
    const safeA = item('/safe-a', 'regenerates', 10);
    const safeB = item('/safe-b', 'regenerates', 20);
    const locked = item('/locked', 'regenerates', 30, { protected: true });
    const lockedAmber = item('/locked-amber', 'your-call', 40, { protected: true });
    const scan = report([
      result('mixed', [safeA, locked, safeB, lockedAmber]),
      result('plain', [item('/plain', 'regenerates', 5)]),
    ]);
    const [card, plain] = deriveOverview(scan, new Set([safeA.path, safeB.path])).cards;

    expect(card).toMatchObject({
      tone: 'safe',
      emeraldKeys: ['/safe-a', '/safe-b'],
      pressed: 'true',
      protectedCount: 2,
    });
    expect(plain?.protectedCount).toBe(0);
  });

  it('counts an Item under a path protected since the Scan as protected', () => {
    const work = item('/home/u/work/target', 'regenerates', 30);
    const workAmber = item('/home/u/work/disk', 'your-call', 40);
    const bench = item('/home/u/workbench/target', 'regenerates', 20);
    const amber = item('/home/u/vm', 'your-call', 7);
    const scan = report([result('later', [work, bench, workAmber, amber])]);
    const overview = deriveOverview(scan, new Set([bench.path]), ['/home/u/work']);

    expect(overview.cards[0]).toMatchObject({
      emeraldKeys: ['/home/u/workbench/target'],
      pressed: 'true',
      protectedCount: 2,
      detail: '4 items · 1 need your call',
    });
    // Without the list, the Scan-time marks alone apply.
    expect(deriveOverview(scan, new Set()).cards[0]?.protectedCount).toBe(0);
  });

  it('keeps an all-protected emerald card safe, with nothing to toggle', () => {
    const locked = item('/locked', 'regenerates', 30, { protected: true });
    const card = deriveOverview(report([result('locked', [locked])]), new Set()).cards[0];

    expect(card).toMatchObject({
      tone: 'safe',
      emeraldKeys: [],
      pressed: 'false',
      protectedCount: 1,
    });
  });

  it('toggles each Item at a shared path by its own key, in any Category', () => {
    const docker = '/var/lib/docker';
    const kind = (label: string) => ({ detector: 'docker', label });
    const shared = result('docker', [
      item(docker, 'regenerates', 10, kind('Dangling images')),
      item(docker, 'regenerates', 20, kind('Build cache')),
      item(docker, 'your-call', 30, kind('Unused images')),
      item(docker, 'your-call', 40, kind('Volumes')),
    ]);
    const mixed = result('mixed', [
      item('/unique', 'regenerates', 5),
      item('/twice', 'regenerates', 6),
    ]);
    const elsewhere = result('elsewhere', [item('/twice', 'regenerates', 7, { detector: 'pip' })]);
    const dangling = `${docker}\0docker\0Dangling images`;
    const data = deriveOverview(
      report([shared, mixed, elsewhere]),
      new Set([dangling, docker, '/twice']),
    );
    const [dockerCard, mixedCard] = data.cards;

    expect(dockerCard).toMatchObject({
      tone: 'safe',
      emeraldKeys: [dangling, `${docker}\0docker\0Build cache`],
      pressed: 'mixed',
      detail: '4 items · 2 need your call',
    });
    // A bare shared path names no Item, so it counts as nothing selected.
    expect(mixedCard).toMatchObject({
      emeraldKeys: ['/unique', '/twice\0cargo-target\0/twice'],
      pressed: 'false',
    });
    expect(data.selectedBytes).toBe(10);
  });

  it('leaves out of the toggle set an Item whose key another Item also has', () => {
    const twin = { detector: 'docker', label: 'Volumes' };
    const card = deriveOverview(
      report([
        result('docker', [
          item('/var/lib/docker', 'regenerates', 1, twin),
          item('/var/lib/docker', 'regenerates', 2, twin),
        ]),
      ]),
      new Set(),
    ).cards[0];
    expect(card).toMatchObject({ emeraldKeys: [], pressed: 'false' });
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

  it('leaves protected amber Items out of Needs your call and the card detail', () => {
    const safe = item('/safe', 'regenerates', 100);
    const marked = item('/marked', 'your-call', 60, { protected: true });
    const later = item('/later/disk', 'your-call', 50);
    const open = item('/open', 'your-call', 9);
    const overview = deriveOverview(
      report([result('mixed', [safe, marked, later, open])]),
      new Set(),
      ['/later'],
    );

    expect(overview.stats.needsYourCall).toMatchObject({ value: '9 B', hint: '1 item' });
    expect(overview.cards[0]?.detail).toBe('4 items · 1 need your call');
    // The card size is what the Scan measured, protected Items included.
    expect(overview.cards[0]?.sizeBytes).toBe(219);
  });

  it('uses singular and plural denied-path headings', () => {
    const scan = report([]);
    scan.denied = [{ path: '/one', reason: 'unreadable', uid: null, mode: null }];
    expect(deriveOverview(scan, new Set()).deniedHeading).toBe("1 path couldn't be read");
    scan.denied.push({ path: '/two', reason: 'permission-denied', uid: null, mode: null });
    expect(deriveOverview(scan, new Set()).deniedHeading).toBe("2 paths couldn't be read");
  });
});

describe('deriveOverview after a Run', () => {
  it("counts no removed Item as selected, toggleable or the user's call", () => {
    const gone = item('/gone', 'regenerates', 200);
    const kept = item('/kept', 'regenerates', 100);
    const goneAmber = item('/gone-amber', 'your-call', 50);
    const overview = deriveOverview(
      report([result('mixed', [gone, kept, goneAmber])]),
      new Set(['/gone', '/kept']),
      [],
      new Set([qualifiedKey(gone), qualifiedKey(goneAmber)]),
    );

    expect(overview.selectedBytes).toBe(100);
    expect(overview.stats.freeAfterPlan.value).toBe(
      deriveOverview(report([result('mixed', [kept])]), new Set(['/kept'])).stats.freeAfterPlan
        .value,
    );
    expect(overview.cards[0]).toMatchObject({ emeraldKeys: ['/kept'], pressed: 'true' });
    expect(overview.stats.needsYourCall.hint).toBe('0 items');
  });

  it('keeps a card of removed emerald Items safe, with nothing to toggle', () => {
    const gone = item('/gone', 'regenerates', 200);
    const overview = deriveOverview(
      report([result('safe', [gone])]),
      new Set(),
      [],
      new Set([qualifiedKey(gone)]),
    );
    expect(overview.cards[0]).toMatchObject({ tone: 'safe', emeraldKeys: [], pressed: 'false' });
  });
});

describe('keptNote', () => {
  it('says nothing when no choice was kept, and counts the kept ones otherwise', () => {
    expect(keptNote(0)).toBeNull();
    expect(keptNote(1)).toBe('Kept 1 choice from your last Plan');
    expect(keptNote(3)).toBe('Kept 3 choices from your last Plan');
  });
});
