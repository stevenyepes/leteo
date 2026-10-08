import { Channel, invoke } from '@tauri-apps/api/core';
import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  type CachedScan,
  DEFAULT_SCAN_STALE_AFTER_SECS,
  type ScanItem,
  type ScanOutcome,
  type ScanProgress,
  type ScanReport,
} from '../lib/scan';
import { beginScan, getScan, loadCached, resetScan, stopScan, useScan } from './scan';
import { getSelection, resetSelection, seedSelection } from './selection';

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
  staleness: { kind: 'unknown' },
  orphaned: false,
  project: null,
  detector: 'cargo-target',
  label: 'Cargo target',
  recurrenceTip: null,
  note: null,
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

/** An idle snapshot holding `held`, with the default staleness threshold. */
function idleWith(held: ScanReport | null) {
  return { run: { phase: 'idle' }, report: held, staleAfterSecs: DEFAULT_SCAN_STALE_AFTER_SECS };
}

const firstRun = idleWith(null);

const progress: ScanProgress = { files: 12, bytes: 4096, currentPath: '/home/u' };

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
    expect(getScan().run).toEqual({ phase: 'scanning', volumeId: VOLUME, progress: null });
    expect(invoke).toHaveBeenCalledWith('start_scan', {
      volumeId: VOLUME,
      onProgress: expect.any(Channel),
    });
  });

  it('replaces progress with each Channel message', () => {
    mockScan();
    beginScan(VOLUME);
    sentChannel().onmessage(progress);
    expect(getScan().run).toEqual({ phase: 'scanning', volumeId: VOLUME, progress });
    const later = { files: 30, bytes: 8192, currentPath: '/home/u/p' };
    sentChannel().onmessage(later);
    expect(getScan().run).toEqual({ phase: 'scanning', volumeId: VOLUME, progress: later });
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

  it('cancelled goes idle and keeps the prior report', async () => {
    const pending = mockScan();
    const prior = report(1);
    beginScan(VOLUME);
    pending[0]?.resolve({ outcome: 'completed', report: prior });
    await flush();

    beginScan(VOLUME);
    pending[1]?.resolve({ outcome: 'cancelled' });
    await flush();
    expect(getScan()).toEqual(idleWith(prior));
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
    expect(getScan().run).toEqual({ phase: 'scanning', volumeId: VOLUME, progress: null });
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
    return { report: held, staleAfterSecs: CACHED_STALE_AFTER };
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
      run: { phase: 'scanning', volumeId: VOLUME, progress: null },
      report: other,
      staleAfterSecs: CACHED_STALE_AFTER,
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
      run: { phase: 'scanning', volumeId: VOLUME, progress: null },
      report: null,
      staleAfterSecs: DEFAULT_SCAN_STALE_AFTER_SECS,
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
      run: { phase: 'idle' },
      report: held,
      staleAfterSecs: CACHED_STALE_AFTER,
    });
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
    expect(getScan().run).toEqual({ phase: 'scanning', volumeId: VOLUME, progress: null });
    pending[0]?.resolve({ outcome: 'cancelled' });
    await flush();
    expect(getScan().run).toEqual({ phase: 'idle' });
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
    expect(result.current.run).toEqual({ phase: 'scanning', volumeId: VOLUME, progress: null });
  });
});
