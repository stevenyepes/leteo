import { describe, expect, it } from 'vitest';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import { qualifiedKey } from './itemKey';
import { compresses, deriveOverview, keptNote, moveLeavesVolume } from './overview';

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

  it('counts an unavailable amber Item as no call of the user, but keeps its size', () => {
    const vm = item('/var/lib/libvirt/images/win11.qcow2', 'your-call', 64, {
      unavailable: 'Root-owned: Leteo never removes it. Run the command yourself.',
    });
    const overview = deriveOverview(
      report([result('libvirt-system', [vm]), result('vm', [item('/home/u/vm', 'your-call', 7)])]),
      new Set(),
    );
    expect(overview.stats.needsYourCall).toMatchObject({ value: '7 B', hint: '1 item' });
    expect(overview.cards[0]).toMatchObject({ tone: 'decision', sizeBytes: 64 });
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
      reclaimCaveat: null,
      reclaimQualifier: null,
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
      reclaimCaveat: null,
      reclaimQualifier: null,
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

function mount(target: string, options: string[] = []): ScanReport['volume']['mounts'][number] {
  return { target, fsroot: '/', subvolume: null, options };
}

function volumeAt(uuid: string, targets: string[]): ScanReport['volume'] {
  return { ...report([]).volume, uuid, mounts: targets.map((target) => mount(target)) };
}

describe('compresses', () => {
  // The cases of core's `reconciliation::compresses` tests (D219).
  it('reads every compression option as compressing', () => {
    for (const option of [
      'compress',
      'compress=zstd',
      'compress=zstd:3',
      'compress=lzo',
      'compress=zlib:9',
      'compress-force',
      'compress-force=zstd:1',
    ]) {
      expect(compresses(['rw', 'noatime', option, 'ssd']), option).toBe(true);
    }
  });

  it('ignores options that are not compression', () => {
    expect(compresses([])).toBe(false);
    expect(compresses(['rw', 'noatime', 'ssd', 'space_cache=v2', 'subvol=/@home'])).toBe(false);
    expect(compresses(['compression=zstd', 'compressed', 'nocompress'])).toBe(false);
    expect(compresses(['subvol=/compress=zstd'])).toBe(false);
  });

  it('turns compression off for a value starting no, and lets the last option decide', () => {
    expect(compresses(['compress=no'])).toBe(false);
    expect(compresses(['compress-force=no'])).toBe(false);
    expect(compresses(['compress=none'])).toBe(false);
    expect(compresses(['compress=zstd', 'compress=no'])).toBe(false);
    expect(compresses(['compress=no', 'compress-force=zstd'])).toBe(true);
    expect(compresses(['compress=zstd', 'noatime'])).toBe(true);
  });
});

describe('moveLeavesVolume', () => {
  const root = volumeAt('root', ['/', '/home']);
  const backup = volumeAt('backup', ['/mnt/backup']);

  it('goes by the deepest mount that holds the folder', () => {
    expect(moveLeavesVolume('/mnt/backup/images', root, [root, backup])).toBe(true);
    expect(moveLeavesVolume('/mnt/backup', root, [root, backup])).toBe(true);
    expect(moveLeavesVolume('/home/me/images', root, [root, backup])).toBe(false);
    expect(moveLeavesVolume('/srv', root, [root, backup])).toBe(false);
  });

  it('matches whole path components only', () => {
    expect(moveLeavesVolume('/mnt/backupx', root, [root, backup])).toBe(false);
  });

  it('keeps a folder on another subvolume of the scanned Volume on it', () => {
    // `/` and `/home` as `@` and `@home` of one btrfs filesystem are one Volume (D271).
    expect(moveLeavesVolume('/home/x', volumeAt('root', ['/']), [root])).toBe(false);
  });

  it('counts a folder under a scanned mount as staying when no other Volume is known', () => {
    expect(moveLeavesVolume('/mnt/backup', root, [])).toBe(false);
    expect(moveLeavesVolume('/mnt/x', volumeAt('home', ['/home']), [])).toBe(true);
  });
});

describe('deriveOverview Moves', () => {
  const image = item('/data/vm.qcow2', 'your-call', 100);
  const cache = item('/data/cache', 'regenerates', 50);
  const scan = {
    ...report([result('images', [image]), result('cache', [cache])]),
    volume: { ...report([]).volume, mounts: [mount('/data')] },
  };
  const backup = volumeAt('backup', ['/mnt/backup']);

  it('counts a Move to another Volume toward reclaim, as the Plan tray does', () => {
    const overview = deriveOverview(scan, new Set([cache.path]), [], new Set(), {
      moves: new Map([[image.path, '/mnt/backup']]),
      volumes: [scan.volume, backup],
    });

    expect(overview.selectedBytes).toBe(150);
    expect(overview.capacity.reclaimBytes).toBe(150);
    expect(overview.stats.selectedToReclaim).toMatchObject({
      value: '150 B',
      hint: '1 of 2 categories · 1 move',
    });
    expect(overview.stats.freeAfterPlan.value).toBe('450 B');
    expect(overview.notes).toEqual([]);
  });

  it('counts nothing for a Move that stays on this Volume, and names it', () => {
    const overview = deriveOverview(scan, new Set([cache.path]), [], new Set(), {
      moves: new Map([[image.path, '/data/elsewhere']]),
      volumes: [scan.volume, backup],
    });

    expect(overview.selectedBytes).toBe(50);
    expect(overview.stats.selectedToReclaim.hint).toBe('1 of 2 categories');
    expect(overview.notes).toEqual([
      {
        id: 'same-volume-moves',
        tone: 'hint',
        text: '1 queued move stays on this Volume, so 100 B frees nothing here; the Plan tray still counts it.',
      },
    ]);
  });

  it('ignores a queued Move of a path this Scan does not hold', () => {
    const overview = deriveOverview(scan, new Set(), [], new Set(), {
      moves: new Map([['/elsewhere/file', '/mnt/backup']]),
      volumes: [backup],
    });
    expect(overview.selectedBytes).toBe(0);
    expect(overview.notes).toEqual([]);
  });
});

describe('deriveOverview on btrfs', () => {
  const first = item('/first', 'regenerates', 100);
  const btrfs = (options: string[], snapperConfigured: boolean, items = [first]) => ({
    ...report([result('first', items)], { fsType: 'btrfs', mounts: [mount('/', options)] }),
    snapperConfigured,
  });

  it('shows Free after plan as a most when snapper is configured', () => {
    const overview = deriveOverview(btrfs(['rw'], true), new Set([first.path]));

    expect(overview.capacity.reclaimCaveat).toBe(
      'snapshots may hold some of it until they are deleted',
    );
    expect(overview.capacity.reclaimQualifier).toBe('up to');
    expect(overview.stats.freeAfterPlan).toEqual({
      label: 'Free after plan',
      value: '400 B',
      qualifier: 'up to',
      hint: '40% of 1.0 kB',
    });
    expect(overview.notes).toEqual([
      {
        id: 'snapshots-hold',
        tone: 'decision',
        text: 'Up to 100 B comes back: snapshots may hold some of it until they are deleted.',
      },
    ]);
  });

  it('notes compression in cyan and makes the reclaim a most', () => {
    const overview = deriveOverview(btrfs(['rw', 'compress=zstd:3'], false), new Set([first.path]));

    expect(overview.capacity.reclaimCaveat).toBe('compression may make it smaller');
    expect(overview.stats.freeAfterPlan.qualifier).toBe('up to');
    expect(overview.notes).toEqual([
      {
        id: 'compressed',
        tone: 'hint',
        text: 'This btrfs Volume compresses what it writes, so the space freed may be smaller than the sizes shown.',
      },
    ]);
  });

  it('joins both caveats', () => {
    const overview = deriveOverview(btrfs(['compress'], true), new Set([first.path]));
    expect(overview.capacity.reclaimCaveat).toBe(
      'snapshots may hold some of it until they are deleted; compression may make it smaller',
    );
    expect(overview.notes.map((note) => note.id)).toEqual(['snapshots-hold', 'compressed']);
  });

  it('adds no caveat when nothing is to be reclaimed, nor off btrfs', () => {
    const idle = deriveOverview(btrfs(['compress'], true), new Set());
    expect(idle.capacity.reclaimCaveat).toBeNull();
    expect(idle.stats.freeAfterPlan.qualifier).toBeUndefined();
    expect(idle.notes).toEqual([]);

    const ext4 = deriveOverview(
      { ...btrfs(['compress'], true), volume: { ...btrfs([], true).volume, fsType: 'ext4' } },
      new Set([first.path]),
    );
    expect(ext4.capacity.reclaimCaveat).toBeNull();
    expect(ext4.notes).toEqual([]);
  });
});

describe('deriveOverview sizes that are not known', () => {
  const snapshot = (number: number) =>
    item(`snapper:root/${number}`, 'your-call', 0, {
      category: 'snapshots',
      sizeComplete: false,
      snapshot: {
        config: 'root',
        number,
        kind: 'single',
        date: '',
        description: '',
        cleanup: '',
        preNumber: null,
      },
    });

  it('marks a lower-bound selection with ≥ in both plan stats', () => {
    const partial = item('/partial', 'regenerates', 100, { sizeComplete: false });
    const overview = deriveOverview(
      report([result('partial', [partial])]),
      new Set([partial.path]),
    );

    expect(overview.stats.selectedToReclaim.value).toBe('≥ 100 B');
    expect(overview.stats.freeAfterPlan.value).toBe('≥ 400 B');
    expect(overview.capacity.reclaimQualifier).toBe('≥');
    expect(overview.notes).toEqual([]);
  });

  it('names selected snapshots of unknown size instead of counting them silently', () => {
    const one = snapshot(412);
    const two = snapshot(413);
    const scan = report([result('snapper', [one, two], { category: 'snapshots' })]);

    const single = deriveOverview(scan, new Set([one.path]));
    expect(single.stats.selectedToReclaim.value).toBe('≥ 0 B');
    expect(single.notes).toEqual([
      {
        id: 'unsized-snapshots',
        tone: 'decision',
        text: '1 selected snapshot has no known size, so it counts as 0 B here; deleting it may free more.',
      },
    ]);

    const both = deriveOverview(scan, new Set([one.path, two.path]));
    expect(both.notes[0]?.text).toBe(
      '2 selected snapshots have no known size, so they count as 0 B here; deleting them may free more.',
    );
  });

  it('shows neither sign when a most and a least meet, and lets the notes say why', () => {
    const one = snapshot(412);
    const sized = item('/first', 'regenerates', 100);
    const scan = {
      ...report([result('snapper', [one], { category: 'snapshots' }), result('first', [sized])], {
        fsType: 'btrfs',
        mounts: [mount('/')],
      }),
      snapperConfigured: true,
    };
    const overview = deriveOverview(scan, new Set([one.path, sized.path]));

    expect(overview.stats.selectedToReclaim.value).toBe('≥ 100 B');
    expect(overview.stats.freeAfterPlan.value).toBe('400 B');
    expect(overview.stats.freeAfterPlan.qualifier).toBeUndefined();
    expect(overview.capacity.reclaimQualifier).toBeNull();
    expect(overview.notes.map((note) => note.text)).toEqual([
      'Snapshots may hold some of the space this Plan frees until they are deleted.',
      '1 selected snapshot has no known size, so it counts as 0 B here; deleting it may free more.',
    ]);
  });
});

describe('keptNote', () => {
  it('says nothing when no choice was kept, and counts the kept ones otherwise', () => {
    expect(keptNote(0)).toBeNull();
    expect(keptNote(1)).toBe('Kept 1 choice from your last Plan');
    expect(keptNote(3)).toBe('Kept 3 choices from your last Plan');
  });
});

describe('agent worktrees in the Overview', () => {
  const worktree = item('/r/wt', 'your-call', 100, {
    agentWorktree: { main: '/r', branch: 'wt', unpushed: 0, ignored: [] },
  });
  const target = item('/r/wt/target', 'regenerates', 70);
  const other = item('/r/target', 'regenerates', 10);
  const scan = report([result('cargo', [target, other]), result('agent', [worktree])]);

  it("counts only what the Items inside it do not as the user's call", () => {
    expect(deriveOverview(scan, new Set()).stats.needsYourCall.value).toBe('30 B');
  });

  it('leaves what goes with a selected worktree out of the card toggles', () => {
    const { cards, selectedBytes } = deriveOverview(scan, new Set(['/r/wt', '/r/target']));
    expect(cards[0]).toMatchObject({ emeraldKeys: ['/r/target'], pressed: 'true' });
    expect(selectedBytes).toBe(110);
  });
});
