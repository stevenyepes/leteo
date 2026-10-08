import { Channel, invoke } from '@tauri-apps/api/core';
import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ScanItem, ScanOutcome, ScanProgress, ScanReport } from '../lib/scan';
import { beginScan, getScan, resetScan, stopScan, useScan } from './scan';
import { getSelection, resetSelection } from './selection';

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
  sizeComplete: true,
  command: 'rm -rf --one-file-system -- /home/u/p/target',
};

function report(durationMs: number): ScanReport {
  return {
    volume: {
      uuid: VOLUME,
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
    snapperConfigured: false,
    pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
  };
}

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
    expect(getScan()).toEqual({ run: { phase: 'idle' }, report: null });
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
    expect(getScan()).toEqual({ run: { phase: 'idle' }, report: done });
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
    expect(getScan()).toEqual({ run: { phase: 'idle' }, report: done });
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
    expect(getScan()).toEqual({ run: { phase: 'idle' }, report: prior });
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
    expect(getScan()).toEqual({ run: { phase: 'idle' }, report: null });
    pending[0]?.resolve({ outcome: 'completed', report: report(1) });
    await flush();
    expect(getScan()).toEqual({ run: { phase: 'idle' }, report: null });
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
    expect(getScan()).toEqual({ run: { phase: 'idle' }, report: fresh });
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
    expect(getScan()).toEqual({ run: { phase: 'idle' }, report: null });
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
