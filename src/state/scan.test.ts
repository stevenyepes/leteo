import { Channel, invoke } from '@tauri-apps/api/core';
import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  type CachedScan,
  type CategoryResult,
  DEFAULT_SCAN_STALE_AFTER_SECS,
  type FoundSoFar,
  type ScanItem,
  type ScanOutcome,
  type ScanProgress,
  type ScanReport,
} from '../lib/scan';
import { qualifiedKey } from './itemKey';
import {
  applyStaleAfterDays,
  applyStaleAfterSecs,
  beginScan,
  getScan,
  loadCached,
  mergeCategory,
  removeCategory,
  resetScan,
  stopScan,
  useScan,
} from './scan';
import {
  getKeptFromLastPlan,
  getRemovedInLastRun,
  getSelection,
  markRemovedInLastRun,
  resetSelection,
  seedSelection,
  setItemSelected,
} from './selection';

// Wrap seedSelection so one test can make it throw; the rest fall through to the real one.
vi.mock('./selection', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./selection')>();
  return { ...actual, seedSelection: vi.fn(actual.seedSelection) };
});

const defaultInvoke = vi.mocked(invoke).getMockImplementation();

const VOLUME = '0f3c2a1e-7b4d-4e8a-9c21-5d6e7f809a1b';

const safe: ScanItem = {
  path: '/home/u/p/target',
  category: 'build-artifacts',
  safety: 'regenerates',
  clean: { kind: 'remove-tree', path: '/home/u/p/target' },
  sizeBytes: 2048,
  // Long unused at every `scannedAt` below, so pre-selected under any threshold in use.
  staleness: { kind: 'explicit', at: 1_600_000_000 },
  orphaned: false,
  project: null,
  detector: 'cargo-target',
  label: 'Cargo target',
  recurrenceTip: null,
  note: null,
  unavailable: null,
  preselected: true,
  protected: false,
  sizeComplete: true,
  command: 'rm -rf --one-file-system -- /home/u/p/target',
};

function report(durationMs: number, scannedAt = 1_700_000_000, uuid = VOLUME): ScanReport {
  return {
    volume: {
      uuid,
      fsType: 'ext4',
      encrypted: false,
      sizeBytes: 500_000_000_000,
      usedBytes: 200_000_000_000,
      availBytes: 275_000_000_000,
      mounts: [{ target: '/data', fsroot: '/', subvolume: null, options: ['rw'] }],
      containsHome: false,
    },
    categories: [
      {
        id: 'cargo-target',
        category: 'build-artifacts',
        label: 'Cargo target',
        items: [safe],
        readings: [],
        totalBytes: 2048,
        error: null,
        denied: null,
      },
    ],
    denied: [],
    unclaimedBytes: 0,
    durationMs,
    scannedAt,
    snapperConfigured: false,
    pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
  };
}

const DAY_SECS = 86_400;

/** An emerald Item last used 10 days before `report()`'s default `scannedAt`. */
const aged: ScanItem = {
  ...safe,
  path: '/home/u/q/target',
  clean: { kind: 'remove-tree', path: '/home/u/q/target' },
  staleness: { kind: 'explicit', at: 1_700_000_000 - 10 * DAY_SECS },
  command: 'rm -rf --one-file-system -- /home/u/q/target',
};

/** `report(1)` with `items` as its only Category's Items. */
function reportWith(items: ScanItem[]): ScanReport {
  const base = report(1);
  return { ...base, categories: base.categories.map((result) => ({ ...result, items })) };
}

/** The held report's `preselected` flag for `path`. */
function preselectedOf(path: string): boolean | undefined {
  return getScan()
    .report?.categories.flatMap((result) => result.items)
    .find((item) => item.path === path)?.preselected;
}

function rescanCalls(): number {
  return vi
    .mocked(invoke)
    .mock.calls.filter(([cmd]) => cmd === 'start_scan' || cmd === 'rescan_category').length;
}

/** An idle snapshot holding `held` from a Scan, with the default staleness threshold. */
function idleWith(held: ScanReport | null) {
  return {
    run: { phase: 'idle' },
    report: held,
    staleAfterSecs: DEFAULT_SCAN_STALE_AFTER_SECS,
    fromCache: false,
  };
}

const firstRun = idleWith(null);

const pacman: FoundSoFar = {
  id: 'pacman-cache',
  category: 'package-caches',
  label: 'Pacman cache',
  totalBytes: 4096,
  sizeComplete: true,
};

const progress: ScanProgress = {
  files: 12,
  bytes: 4096,
  currentPath: '/home/u',
  elapsedMs: 300,
  usedBytes: 1 << 20,
  found: [],
};

interface Pending {
  resolve: (outcome: ScanOutcome) => void;
  reject: (reason: unknown) => void;
}

/** Holds every `start_scan` open until the test settles it; `cancel_scan` answers `cancel`. */
function mockScan(cancel: () => Promise<boolean> = async () => true): Pending[] {
  const pending: Pending[] = [];
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'start_scan') {
      return new Promise((resolve, reject) => {
        pending.push({ resolve, reject });
      });
    }
    if (cmd === 'cancel_scan') {
      return cancel();
    }
    return defaultInvoke?.(cmd, args);
  });
  return pending;
}

/** The Channel the last `start_scan` call was given as `onProgress`. */
function sentChannel(): Channel<ScanProgress> {
  const calls = vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'start_scan');
  const args: unknown = calls[calls.length - 1]?.[1];
  if (typeof args !== 'object' || args === null || !('onProgress' in args)) {
    throw new Error('start_scan was not given an onProgress channel');
  }
  const channel: unknown = args.onProgress;
  if (!(channel instanceof Channel)) {
    throw new Error('onProgress is not a Channel');
  }
  return channel;
}

interface PendingLoad {
  /** Takes `unknown`: the command's answer is read back from disk and may have any shape. */
  resolve: (cached: unknown) => void;
  reject: (reason: unknown) => void;
}

/** Holds every `load_cached_scan` open until the test settles it; other commands fall through. */
function mockLoad(): PendingLoad[] {
  const pending: PendingLoad[] = [];
  const previous = vi.mocked(invoke).getMockImplementation();
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'load_cached_scan') {
      return new Promise((resolve, reject) => {
        pending.push({ resolve, reject });
      });
    }
    return previous?.(cmd, args);
  });
  return pending;
}

function startScanCalls(): number {
  return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'start_scan').length;
}

/** Lets settled promises run their handlers. */
async function flush(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 0));
}

beforeEach(() => {
  vi.mocked(invoke).mockClear();
});

afterEach(() => {
  act(() => {
    resetScan();
    resetSelection();
  });
  if (defaultInvoke) {
    vi.mocked(invoke).mockImplementation(defaultInvoke);
  }
});

describe('beginScan', () => {
  it('starts idle with no report', () => {
    expect(getScan()).toEqual(firstRun);
  });

  it('enters scanning with no progress yet', () => {
    mockScan();
    beginScan(VOLUME);
    expect(getScan().run).toEqual({
      phase: 'scanning',
      volumeId: VOLUME,
      progress: null,
      found: [],
    });
    expect(invoke).toHaveBeenCalledWith('start_scan', {
      volumeId: VOLUME,
      onProgress: expect.any(Channel),
    });
  });

  it('replaces progress with each Channel message', () => {
    mockScan();
    beginScan(VOLUME);
    sentChannel().onmessage(progress);
    expect(getScan().run).toEqual({ phase: 'scanning', volumeId: VOLUME, progress, found: [] });
    const later = { ...progress, files: 30, bytes: 8192, currentPath: '/home/u/p' };
    sentChannel().onmessage(later);
    expect(getScan().run).toEqual({
      phase: 'scanning',
      volumeId: VOLUME,
      progress: later,
      found: [],
    });
  });

  it('merges the early findings each message brings, by id', () => {
    mockScan();
    beginScan(VOLUME);
    const journal = { ...pacman, id: 'journal', label: 'Journal', totalBytes: 10 };
    sentChannel().onmessage({ ...progress, found: [journal] });
    sentChannel().onmessage({ ...progress, found: [] });
    const grown = { ...journal, totalBytes: 20 };
    sentChannel().onmessage({ ...progress, found: [pacman, grown] });
    expect(getScan().run).toMatchObject({ phase: 'scanning', found: [pacman, grown] });
  });

  it('is a no-op while a Scan runs', () => {
    mockScan();
    beginScan(VOLUME);
    beginScan('another-volume');
    expect(startScanCalls()).toBe(1);
    expect(getScan().run).toMatchObject({ phase: 'scanning', volumeId: VOLUME });
  });
});

describe('settlement', () => {
  it('completed sets the report, goes idle and seeds the selection', async () => {
    const pending = mockScan();
    beginScan(VOLUME);
    const done = report(1);
    pending[0]?.resolve({ outcome: 'completed', report: done });
    await flush();
    expect(getScan()).toEqual(idleWith(done));
    expect([...getSelection()]).toEqual([safe.path]);
  });

  it('ignores progress delivered after a Scan settles', async () => {
    const pending = mockScan();
    beginScan(VOLUME);
    const channel = sentChannel();
    const done = report(1);
    pending[0]?.resolve({ outcome: 'completed', report: done });
    await flush();

    channel.onmessage(progress);
    expect(getScan()).toEqual(idleWith(done));
  });

  it('cancelled keeps what was found so far as incomplete, beside the prior report', async () => {
    const pending = mockScan();
    const prior = report(1);
    beginScan(VOLUME);
    pending[0]?.resolve({ outcome: 'completed', report: prior });
    await flush();
    const selected = [...getSelection()];

    beginScan(VOLUME);
    const early = { ...progress, found: [pacman] };
    sentChannel().onmessage(early);
    pending[1]?.resolve({ outcome: 'cancelled' });
    await flush();
    expect(getScan()).toEqual({
      ...idleWith(prior),
      run: { phase: 'cancelled', volumeId: VOLUME, progress: early, found: [pacman] },
    });
    // Never Plan input: the report and the selection are the completed Scan's.
    expect([...getSelection()]).toEqual(selected);
  });

  it('a new Scan replaces the cancelled partial', async () => {
    const pending = mockScan();
    beginScan(VOLUME);
    pending[0]?.resolve({ outcome: 'cancelled' });
    await flush();
    beginScan(VOLUME);
    expect(getScan().run).toEqual({
      phase: 'scanning',
      volumeId: VOLUME,
      progress: null,
      found: [],
    });
  });

  it('a rejection gives error with the message and keeps the prior report', async () => {
    const pending = mockScan();
    const prior = report(1);
    beginScan(VOLUME);
    pending[0]?.resolve({ outcome: 'completed', report: prior });
    await flush();

    beginScan(VOLUME);
    pending[1]?.reject('a Scan is already running');
    await flush();
    expect(getScan()).toEqual({
      run: { phase: 'error', volumeId: VOLUME, message: 'a Scan is already running' },
      report: prior,
      staleAfterSecs: DEFAULT_SCAN_STALE_AFTER_SECS,
      fromCache: false,
    });
  });

  it('stringifies a rejection that is not a string', async () => {
    const pending = mockScan();
    beginScan(VOLUME);
    pending[0]?.reject(new Error('boom'));
    await flush();
    expect(getScan().run).toEqual({ phase: 'error', volumeId: VOLUME, message: 'Error: boom' });
  });

  it('can start again after an error', async () => {
    const pending = mockScan();
    beginScan(VOLUME);
    pending[0]?.reject('boom');
    await flush();
    beginScan(VOLUME);
    expect(startScanCalls()).toBe(2);
    expect(getScan().run).toEqual({
      phase: 'scanning',
      volumeId: VOLUME,
      progress: null,
      found: [],
    });
  });
});

describe('supersession', () => {
  it('drops the settlement and progress of an attempt superseded by resetScan', async () => {
    const pending = mockScan();
    beginScan(VOLUME);
    const stale = sentChannel();
    resetScan();

    stale.onmessage(progress);
    expect(getScan()).toEqual(firstRun);
    pending[0]?.resolve({ outcome: 'completed', report: report(1) });
    await flush();
    expect(getScan()).toEqual(firstRun);
    expect(getSelection().size).toBe(0);
  });

  it('lets only the latest attempt land', async () => {
    const pending = mockScan();
    beginScan(VOLUME);
    resetScan();
    beginScan(VOLUME);
    const fresh = report(2);

    pending[0]?.reject('stale');
    pending[1]?.resolve({ outcome: 'completed', report: fresh });
    await flush();
    expect(getScan()).toEqual(idleWith(fresh));
  });
});

describe('loadCached', () => {
  const CACHED_STALE_AFTER = 3600;

  function cached(held: ScanReport): CachedScan {
    return { report: held, staleAfterSecs: CACHED_STALE_AFTER, staleAfterDays: 14 };
  }

  it('publishes the cached report and threshold, and seeds the selection', async () => {
    const loads = mockLoad();
    const held = report(1);
    loadCached(VOLUME);
    expect(invoke).toHaveBeenCalledWith('load_cached_scan', { volumeId: VOLUME });
    loads[0]?.resolve(cached(held));
    await flush();
    expect(getScan()).toEqual({
      run: { phase: 'idle' },
      report: held,
      staleAfterSecs: CACHED_STALE_AFTER,
      fromCache: true,
    });
    expect([...getSelection()]).toEqual([safe.path]);
  });

  it('leaves the first-run state when there is no cache', async () => {
    const loads = mockLoad();
    loadCached(VOLUME);
    loads[0]?.resolve(null);
    await flush();
    expect(getScan()).toEqual(firstRun);
    expect(getSelection().size).toBe(0);
  });

  it('logs a rejection and leaves the state alone', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    const loads = mockLoad();
    const before = getScan();
    loadCached(VOLUME);
    loads[0]?.reject('unreadable cache');
    await flush();
    expect(getScan()).toBe(before);
    expect(error).toHaveBeenCalled();
    error.mockRestore();
  });

  it('logs a rejection with the [leteo] prefix', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    const loads = mockLoad();
    loadCached(VOLUME);
    loads[0]?.reject('unreadable cache');
    await flush();
    expect(error).toHaveBeenCalledExactlyOnceWith(
      '[leteo] could not load the cached Scan:',
      'unreadable cache',
    );
    error.mockRestore();
  });

  // Vitest fails the run on any unhandled rejection, so these also prove there is none.
  describe('a cached Scan of an unexpected shape', () => {
    beforeEach(() => {
      vi.spyOn(console, 'error').mockImplementation(() => {});
    });

    afterEach(() => {
      vi.restoreAllMocks();
    });

    it('leaves the first-run state for { report: {} } without an unhandled rejection', async () => {
      const loads = mockLoad();
      expect(() => loadCached(VOLUME)).not.toThrow();
      loads[0]?.resolve({ report: {} });
      await flush();
      await flush();
      expect(getScan()).toEqual(firstRun);
      expect(getSelection().size).toBe(0);
    });

    it('publishes nothing when seedSelection throws, and logs it', async () => {
      vi.mocked(seedSelection).mockImplementationOnce(() => {
        throw new TypeError('report.categories is not iterable');
      });
      const loads = mockLoad();
      const before = getScan();
      loadCached(VOLUME);
      loads[0]?.resolve(cached(report(1)));
      await flush();
      await flush();
      expect(getScan()).toBe(before);
      expect(getSelection().size).toBe(0);
      expect(console.error).toHaveBeenCalledWith(
        '[leteo] discarding the cached Scan:',
        expect.any(TypeError),
      );
    });
  });

  it("loads another Volume's cached Scan while a Scan runs", async () => {
    const scans = mockScan();
    const loads = mockLoad();
    beginScan(VOLUME);
    const other = report(1, 1_700_000_000, 'other-volume');
    loadCached('other-volume');
    loads[0]?.resolve(cached(other));
    await flush();
    expect(getScan()).toEqual({
      run: { phase: 'scanning', volumeId: VOLUME, progress: null, found: [] },
      report: other,
      staleAfterSecs: CACHED_STALE_AFTER,
      fromCache: true,
    });
    expect([...getSelection()]).toEqual([safe.path]);

    // The running Scan still lands over it: the store keeps one report.
    const done = report(2, 1_700_000_100);
    scans[0]?.resolve({ outcome: 'completed', report: done });
    await flush();
    expect(getScan().run).toEqual({ phase: 'idle' });
    expect(getScan().report).toBe(done);
  });

  it('is dropped when it resolves while a Scan of the same Volume runs', async () => {
    const scans = mockScan();
    const loads = mockLoad();
    loadCached(VOLUME);
    beginScan(VOLUME);
    loads[0]?.resolve(cached(report(1)));
    await flush();
    expect(getScan()).toEqual({
      run: { phase: 'scanning', volumeId: VOLUME, progress: null, found: [] },
      report: null,
      staleAfterSecs: DEFAULT_SCAN_STALE_AFTER_SECS,
      fromCache: false,
    });
    expect(getSelection().size).toBe(0);

    // It never supersedes the running Scan, which still lands.
    const done = report(2, 1_700_000_100);
    scans[0]?.resolve({ outcome: 'completed', report: done });
    await flush();
    expect(getScan()).toEqual(idleWith(done));
  });

  it('is dropped when a report as new or newer for the Volume is already held', async () => {
    const scans = mockScan();
    const loads = mockLoad();
    loadCached(VOLUME);
    beginScan(VOLUME);
    const done = report(2, 1_700_000_100);
    scans[0]?.resolve({ outcome: 'completed', report: done });
    await flush();

    loads[0]?.resolve(cached(report(1, 1_700_000_000)));
    await flush();
    expect(getScan()).toEqual(idleWith(done));

    loadCached(VOLUME);
    loads[1]?.resolve(cached(report(3, 1_700_000_100)));
    await flush();
    expect(getScan()).toEqual(idleWith(done));
  });

  it('replaces a held report of the Volume that is older', async () => {
    const scans = mockScan();
    const loads = mockLoad();
    beginScan(VOLUME);
    scans[0]?.resolve({ outcome: 'completed', report: report(1, 1_700_000_000) });
    await flush();

    const newer = report(2, 1_700_000_100);
    loadCached(VOLUME);
    loads[0]?.resolve(cached(newer));
    await flush();
    expect(getScan().report).toBe(newer);
  });

  it('lets only the latest of overlapping loads land', async () => {
    const loads = mockLoad();
    const first = report(1);
    const second = report(2);
    loadCached(VOLUME);
    loadCached(VOLUME);

    loads[0]?.resolve(cached(first));
    await flush();
    expect(getScan()).toEqual(firstRun);

    loads[1]?.resolve(cached(second));
    await flush();
    expect(getScan().report).toBe(second);
  });

  it('is dropped once resetScan has run', async () => {
    const loads = mockLoad();
    loadCached(VOLUME);
    resetScan();
    loads[0]?.resolve(cached(report(1)));
    await flush();
    expect(getScan()).toEqual(firstRun);
    expect(getSelection().size).toBe(0);
  });

  it('keeps the cached report through a cancelled Scan', async () => {
    const scans = mockScan();
    const loads = mockLoad();
    const held = report(1);
    loadCached(VOLUME);
    loads[0]?.resolve(cached(held));
    await flush();

    beginScan(VOLUME);
    scans[0]?.resolve({ outcome: 'cancelled' });
    await flush();
    expect(getScan()).toEqual({
      run: { phase: 'cancelled', volumeId: VOLUME, progress: null, found: [] },
      report: held,
      staleAfterSecs: CACHED_STALE_AFTER,
      fromCache: true,
    });
  });

  it('marks the report as cached until a Scan completes, and clears it on resetScan', async () => {
    const scans = mockScan();
    const loads = mockLoad();
    loadCached(VOLUME);
    loads[0]?.resolve(cached(report(1)));
    await flush();
    expect(getScan().fromCache).toBe(true);

    const [first] = report(1).categories;
    if (!first) throw new Error('no Category');
    mergeCategory({ ...first, id: 'snapper' });
    expect(getScan().fromCache).toBe(true);

    beginScan(VOLUME);
    scans[0]?.resolve({ outcome: 'completed', report: report(2, 1_700_000_100) });
    await flush();
    expect(getScan().fromCache).toBe(false);

    loadCached('other-volume');
    loads[1]?.resolve(cached(report(1, 1_700_000_000, 'other-volume')));
    await flush();
    expect(getScan().fromCache).toBe(true);
    resetScan();
    expect(getScan().fromCache).toBe(false);
  });

  it("applies the answer's staleAfterDays, not the cached flags", async () => {
    const loads = mockLoad();
    // Flags as a Scan under 14 days, then under 7, left them.
    const held = reportWith([safe, { ...aged, preselected: false }]);
    loadCached(VOLUME);
    loads[0]?.resolve({ ...cached(held), staleAfterDays: 7 });
    await flush();
    expect(preselectedOf(aged.path)).toBe(true);
    expect([...getSelection()].sort()).toEqual([safe.path, aged.path].sort());

    const flagged = report(2, 1_700_000_100);
    const item: ScanItem = {
      ...aged,
      staleness: { kind: 'explicit', at: 1_700_000_100 - 10 * DAY_SECS },
    };
    flagged.categories = [{ ...held.categories[0], items: [safe, { ...item, preselected: true }] }];
    loadCached(VOLUME);
    loads[1]?.resolve({ ...cached(flagged), staleAfterDays: 14 });
    await flush();
    expect(getScan().report?.scannedAt).toBe(1_700_000_100);
    expect(preselectedOf(aged.path)).toBe(false);
    expect([...getSelection()]).toEqual([safe.path]);
  });

  it('lets thresholds applied while it is in flight win over the answer', async () => {
    const loads = mockLoad();
    loadCached(VOLUME);
    applyStaleAfterDays(7);
    applyStaleAfterSecs(60);
    loads[0]?.resolve(cached(reportWith([safe, { ...aged, preselected: false }])));
    await flush();
    expect(getScan().staleAfterSecs).toBe(60);
    expect(preselectedOf(aged.path)).toBe(true);
    expect(getSelection().has(aged.path)).toBe(true);
  });

  it('restores the default threshold on resetScan', async () => {
    const loads = mockLoad();
    loadCached(VOLUME);
    loads[0]?.resolve(cached(report(1)));
    await flush();
    resetScan();
    expect(getScan()).toEqual(firstRun);
  });
});

describe('threshold changes', () => {
  async function holdScan(held: ScanReport): Promise<Pending[]> {
    const scans = mockScan();
    beginScan(VOLUME);
    scans[0]?.resolve({ outcome: 'completed', report: held });
    await flush();
    vi.mocked(invoke).mockClear();
    return scans;
  }

  it('re-applies staleAfterDays to the held report and selection without rescanning', async () => {
    // As core judged them under the default 14 days.
    await holdScan(reportWith([safe, { ...aged, preselected: false }]));
    expect(getSelection().has(aged.path)).toBe(false);

    applyStaleAfterDays(7);
    expect(preselectedOf(aged.path)).toBe(true);
    expect([...getSelection()].sort()).toEqual([safe.path, aged.path].sort());

    applyStaleAfterDays(14);
    expect(preselectedOf(aged.path)).toBe(false);
    expect([...getSelection()]).toEqual([safe.path]);
    expect(rescanCalls()).toBe(0);
    expect(invoke).not.toHaveBeenCalled();
  });

  it('judges age at scannedAt, not now', async () => {
    // 10 days old at scannedAt; far older by the wall clock.
    await holdScan(reportWith([{ ...aged, preselected: false }]));
    applyStaleAfterDays(14);
    expect(preselectedOf(aged.path)).toBe(false);
    applyStaleAfterDays(10);
    expect(preselectedOf(aged.path)).toBe(false);
    applyStaleAfterDays(9);
    expect(preselectedOf(aged.path)).toBe(true);
  });

  it('never pre-selects a protected Item', async () => {
    await holdScan(reportWith([{ ...aged, preselected: false, protected: true }]));
    applyStaleAfterDays(7);
    expect(preselectedOf(aged.path)).toBe(false);
    expect(getSelection().size).toBe(0);
  });

  it('keeps the snapshot when no flag changes', async () => {
    await holdScan(reportWith([safe]));
    const before = getScan();
    applyStaleAfterDays(7);
    expect(getScan()).toBe(before);
  });

  it('publishes nothing and does not throw with no report held', () => {
    const before = getScan();
    expect(() => applyStaleAfterDays(7)).not.toThrow();
    expect(getScan()).toBe(before);
    expect(invoke).not.toHaveBeenCalled();
  });

  it('applies to a Scan that was running when the threshold changed', async () => {
    const scans = mockScan();
    beginScan(VOLUME);
    applyStaleAfterDays(7);
    scans[0]?.resolve({
      outcome: 'completed',
      report: reportWith([safe, { ...aged, preselected: false }]),
    });
    await flush();
    expect(preselectedOf(aged.path)).toBe(true);
    expect(getSelection().has(aged.path)).toBe(true);
  });

  it('publishes staleAfterSecs at once, with no invoke', () => {
    applyStaleAfterSecs(7200);
    expect(getScan()).toEqual({ ...firstRun, staleAfterSecs: 7200 });
    expect(invoke).not.toHaveBeenCalled();
  });
});

describe('mergeCategory', () => {
  const snapshotItem: ScanItem = {
    ...safe,
    path: 'snapper:root/412',
    category: 'snapshots',
    safety: 'your-call',
    clean: { kind: 'privileged', op: { op: 'snapper-delete', config: 'root', ids: [412] } },
    detector: 'snapper',
    label: 'Snapshot 412',
    command: '/usr/bin/snapper --config root delete 412',
  };

  const snapshots: CategoryResult = {
    id: 'snapper',
    category: 'snapshots',
    label: 'Snapshots',
    items: [snapshotItem],
    readings: [],
    totalBytes: 0,
    error: null,
    denied: null,
  };

  async function hold(held: ScanReport): Promise<void> {
    const scans = mockScan();
    beginScan(VOLUME);
    scans[0]?.resolve({ outcome: 'completed', report: held });
    await flush();
  }

  it('appends an absent Category and publishes a new report identity', async () => {
    const held = report(1);
    await hold(held);
    const before = getScan();
    mergeCategory(snapshots);
    const after = getScan();
    expect(after).not.toBe(before);
    expect(after.report).not.toBe(held);
    expect(after.report?.categories.map((result) => result.id)).toEqual([
      'cargo-target',
      'snapper',
    ]);
    expect(after.report?.categories[1]).toBe(snapshots);
    expect(after.run).toEqual(before.run);
    expect(after.staleAfterSecs).toBe(before.staleAfterSecs);
  });

  it('replaces a present Category in place', async () => {
    const held = report(1);
    await hold({ ...held, categories: [...held.categories, snapshots] });
    const replaced = { ...snapshots, items: [{ ...snapshotItem, path: 'snapper:root/413' }] };
    mergeCategory(replaced);
    const categories = getScan().report?.categories;
    expect(categories?.map((result) => result.id)).toEqual(['cargo-target', 'snapper']);
    expect(categories?.[1]).toBe(replaced);
  });

  it('deselects a selected path that is gone and keeps the others', async () => {
    await hold({ ...report(1), categories: [...report(1).categories, snapshots] });
    setItemSelected(snapshotItem, true);
    expect([...getSelection()].sort()).toEqual([safe.path, snapshotItem.path].sort());
    mergeCategory({ ...snapshots, items: [] });
    expect([...getSelection()]).toEqual([safe.path]);
  });

  it('deselects a selected snapshot that is now unavailable', async () => {
    await hold({ ...report(1), categories: [...report(1).categories, snapshots] });
    setItemSelected(snapshotItem, true);
    mergeCategory({
      ...snapshots,
      items: [{ ...snapshotItem, unavailable: 'This is the snapshot you are running.' }],
    });
    expect([...getSelection()]).toEqual([safe.path]);
  });

  it('selects nothing new, not even a preselected or emerald Item', async () => {
    await hold(report(1));
    mergeCategory({
      ...snapshots,
      items: [
        { ...snapshotItem, preselected: true },
        { ...aged, preselected: true },
      ],
    });
    expect([...getSelection()]).toEqual([safe.path]);
  });

  it('keeps the selection identity when no selected path is gone', async () => {
    await hold(report(1));
    const selected = getSelection();
    mergeCategory(snapshots);
    expect(getSelection()).toBe(selected);
  });

  it('does nothing with no report held', () => {
    const before = getScan();
    mergeCategory(snapshots);
    expect(getScan()).toBe(before);
  });
});

describe('removeCategory', () => {
  const snapshotItem: ScanItem = {
    ...safe,
    path: 'snapper:root/412',
    category: 'snapshots',
    safety: 'your-call',
    clean: { kind: 'privileged', op: { op: 'snapper-delete', config: 'root', ids: [412] } },
    preselected: false,
  };
  const snapshots: CategoryResult = {
    id: 'snapper',
    category: 'snapshots',
    label: 'Snapshots',
    items: [snapshotItem],
    readings: [],
    totalBytes: 0,
    error: null,
    denied: null,
  };

  async function hold(held: ScanReport): Promise<void> {
    const scans = mockScan();
    beginScan(VOLUME);
    scans[0]?.resolve({ outcome: 'completed', report: held });
    await flush();
  }

  it('takes the Category out and deselects its paths, keeping the others', async () => {
    await hold({ ...report(1), categories: [...report(1).categories, snapshots] });
    setItemSelected(snapshotItem, true);
    removeCategory('snapper');
    expect(getScan().report?.categories.map((result) => result.id)).toEqual(['cargo-target']);
    expect([...getSelection()]).toEqual([safe.path]);
  });

  it('publishes nothing when the report has no such Category, or no report is held', async () => {
    const empty = getScan();
    removeCategory('snapper');
    expect(getScan()).toBe(empty);
    await hold(report(1));
    const before = getScan();
    removeCategory('snapper');
    expect(getScan()).toBe(before);
  });
});

describe('stopScan', () => {
  it('calls cancel_scan', () => {
    mockScan();
    beginScan(VOLUME);
    stopScan();
    expect(invoke).toHaveBeenCalledWith('cancel_scan');
  });

  it('is harmless when cancel_scan resolves false', async () => {
    mockScan(async () => false);
    stopScan();
    await flush();
    expect(getScan()).toEqual(firstRun);
  });

  it('ignores a rejection from cancel_scan', async () => {
    const pending = mockScan(async () => {
      throw 'boom';
    });
    beginScan(VOLUME);
    stopScan();
    await flush();
    expect(getScan().run).toEqual({
      phase: 'scanning',
      volumeId: VOLUME,
      progress: null,
      found: [],
    });
    pending[0]?.resolve({ outcome: 'cancelled' });
    await flush();
    expect(getScan().run).toEqual({
      phase: 'cancelled',
      volumeId: VOLUME,
      progress: null,
      found: [],
    });
  });
});

describe('snapshots', () => {
  it('publishes a new snapshot on every change and keeps it between changes', () => {
    mockScan();
    const seen = [getScan()];
    beginScan(VOLUME);
    seen.push(getScan());
    sentChannel().onmessage(progress);
    seen.push(getScan());
    resetScan();
    seen.push(getScan());
    expect(new Set(seen).size).toBe(seen.length);
    expect(getScan()).toBe(getScan());
  });

  it('re-renders useScan subscribers on change', () => {
    mockScan();
    const { result } = renderHook(() => useScan());
    expect(result.current.run.phase).toBe('idle');
    act(() => {
      beginScan(VOLUME);
    });
    expect(result.current.run).toEqual({
      phase: 'scanning',
      volumeId: VOLUME,
      progress: null,
      found: [],
    });
  });
});

describe('remembered choices and the last Run', () => {
  it('keeps an emerald opt-out across a Rescan and a cached load', async () => {
    const pending = mockScan();
    beginScan(VOLUME);
    pending[0]?.resolve({ outcome: 'completed', report: report(1) });
    await flush();
    setItemSelected(safe, false);

    beginScan(VOLUME);
    pending[1]?.resolve({ outcome: 'completed', report: report(2, 1_700_000_100) });
    await flush();
    expect(getSelection().size).toBe(0);
    expect(getKeptFromLastPlan()).toBe(1);

    const loads = mockLoad();
    loadCached(VOLUME);
    loads[0]?.resolve({
      report: report(3, 1_700_000_200),
      staleAfterSecs: 3600,
      staleAfterDays: 14,
    });
    await flush();
    expect(getScan().fromCache).toBe(true);
    expect(getSelection().size).toBe(0);
  });

  it('ends the marks of the scanned Volume on a completed Scan, not on a cached load', async () => {
    const held = report(1);
    markRemovedInLastRun(held, [safe.path]);

    const loads = mockLoad();
    loadCached(VOLUME);
    loads[0]?.resolve({ report: held, staleAfterSecs: 3600, staleAfterDays: 14 });
    await flush();
    expect(getRemovedInLastRun()?.volume).toBe(VOLUME);
    expect(getSelection().size).toBe(0);

    const pending = mockScan();
    beginScan('other-volume');
    pending[0]?.resolve({ outcome: 'completed', report: report(2, 1_700_000_100, 'other-volume') });
    await flush();
    expect(getRemovedInLastRun()?.volume).toBe(VOLUME);

    beginScan(VOLUME);
    pending[1]?.resolve({ outcome: 'completed', report: report(3, 1_700_000_200) });
    await flush();
    expect(getRemovedInLastRun()).toBeNull();
    expect([...getSelection()]).toEqual([safe.path]);
  });

  it('keeps the marks when a Scan is cancelled', async () => {
    markRemovedInLastRun(report(1), [safe.path]);
    const pending = mockScan();
    beginScan(VOLUME);
    pending[0]?.resolve({ outcome: 'cancelled' });
    await flush();
    expect(getRemovedInLastRun()).not.toBeNull();
  });
});

describe('remembered choices across a restart', () => {
  /** Holds `load_remembered_choices` open until the test settles it. */
  function holdChoices(): (choices: unknown) => void {
    let land: (choices: unknown) => void = () => {};
    const previous = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'load_remembered_choices') return new Promise((resolve) => (land = resolve));
      return previous?.(cmd, args);
    });
    return (choices) => land(choices);
  }

  const optedOut = [{ key: qualifiedKey(safe), chosen: false, seenAt: 1_650_000_000 }];

  it('seeds a cached load only once the remembered choices have loaded', async () => {
    const loads = mockLoad();
    const land = holdChoices();
    loadCached(VOLUME);
    loads[0]?.resolve({ report: report(1), staleAfterSecs: 3600, staleAfterDays: 14 });
    await flush();
    expect(getScan().report).toBeNull();
    land(optedOut);
    await flush();
    expect(getScan().report).not.toBeNull();
    expect(getSelection().size).toBe(0);
    expect(getKeptFromLastPlan()).toBe(1);
  });

  it('seeds a completed Scan only once the remembered choices have loaded', async () => {
    const pending = mockScan();
    const land = holdChoices();
    beginScan(VOLUME);
    pending[0]?.resolve({ outcome: 'completed', report: report(1) });
    await flush();
    expect(getScan().run.phase).toBe('scanning');
    land(optedOut);
    await flush();
    expect(getScan().run.phase).toBe('idle');
    expect(getSelection().size).toBe(0);
    expect(getKeptFromLastPlan()).toBe(1);
  });

  it('loads the remembered choices once for every Scan and load', async () => {
    const pending = mockScan();
    const loads = mockLoad();
    loadCached(VOLUME);
    beginScan(VOLUME);
    loads[0]?.resolve(null);
    pending[0]?.resolve({ outcome: 'cancelled' });
    await flush();
    const calls = vi.mocked(invoke).mock.calls.filter(([c]) => c === 'load_remembered_choices');
    expect(calls).toHaveLength(1);
  });
});
