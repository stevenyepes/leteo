import { Channel, invoke } from '@tauri-apps/api/core';
import { describe, expect, it, vi } from 'vitest';
import {
  type CategoryResult,
  cancelScan,
  type RescanOutcome,
  rescanCategory,
  type ScanOutcome,
  type ScanProgress,
  startScan,
} from './scan';

const category: CategoryResult = {
  id: 'cargo-target',
  category: 'build-artifacts',
  label: 'Cargo target',
  items: [
    {
      path: '/home/u/p/target',
      category: 'build-artifacts',
      safety: 'regenerates',
      clean: { kind: 'remove-tree', path: '/home/u/p/target' },
      sizeBytes: 2048,
      staleness: { kind: 'evidence-mtime', file: 'CACHEDIR.TAG', at: 1_000 },
      orphaned: false,
      project: null,
      detector: 'cargo-target',
      label: 'Cargo target',
      recurrenceTip: null,
      note: null,
      preselected: true,
      sizeComplete: false,
      command: 'rm -rf --one-file-system -- /home/u/p/target',
    },
  ],
  readings: [],
  totalBytes: 2048,
  error: null,
  denied: null,
};

const completed: ScanOutcome = {
  outcome: 'completed',
  report: {
    volume: {
      uuid: '0f3c2a1e-7b4d-4e8a-9c21-5d6e7f809a1b',
      fsType: 'ext4',
      encrypted: false,
      sizeBytes: 500_000_000_000,
      usedBytes: 200_000_000_000,
      availBytes: 275_000_000_000,
      mounts: [{ target: '/data', fsroot: '/', subvolume: null, options: ['rw'] }],
      containsHome: false,
    },
    categories: [category],
    denied: [{ path: '/root', reason: 'permission-denied', uid: 0, mode: 0o700 }],
    unclaimedBytes: 3,
    durationMs: 42,
    snapperConfigured: false,
    pins: {
      pinned: { node: { '20.11.1': ['/data/web', '/data/api'] }, rust: { stable: ['/data/cli'] } },
      unknown: { python: ['/data/ml'] },
      unknownAnyTool: ['/data/odd'],
    },
  },
};

const progress: ScanProgress = { files: 12, bytes: 4096, currentPath: '/home/u' };

/** The Channel the last `invoke` call was given as `onProgress`. */
function sentChannel(): Channel<ScanProgress> {
  const args: unknown = vi.mocked(invoke).mock.lastCall?.[1];
  if (typeof args !== 'object' || args === null || !('onProgress' in args)) {
    throw new Error('invoke was not given an onProgress channel');
  }
  const channel: unknown = args.onProgress;
  if (!(channel instanceof Channel)) {
    throw new Error('onProgress is not a Channel');
  }
  return channel;
}

describe('startScan', () => {
  it('calls start_scan with the Volume id and a progress channel', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(completed);
    await startScan('0f3c2a1e', () => {});
    expect(invoke).toHaveBeenLastCalledWith('start_scan', {
      volumeId: '0f3c2a1e',
      onProgress: expect.any(Channel),
    });
  });

  it('returns the resolved outcome unchanged', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(completed);
    await expect(startScan('0f3c2a1e', () => {})).resolves.toEqual(completed);
  });

  it('forwards each progress message to the callback', async () => {
    const onProgress = vi.fn();
    vi.mocked(invoke).mockResolvedValueOnce({ outcome: 'cancelled' });
    await startScan('0f3c2a1e', onProgress);
    sentChannel().onmessage(progress);
    expect(onProgress).toHaveBeenCalledExactlyOnceWith(progress);
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('a Scan is already running');
    await expect(startScan('0f3c2a1e', () => {})).rejects.toBe('a Scan is already running');
  });
});

describe('cancelScan', () => {
  it('calls the cancel_scan command', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(true);
    await cancelScan();
    expect(invoke).toHaveBeenLastCalledWith('cancel_scan');
  });

  it('returns whether a Scan was running', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(false);
    await expect(cancelScan()).resolves.toBe(false);
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('boom');
    await expect(cancelScan()).rejects.toBe('boom');
  });
});

describe('rescanCategory', () => {
  const rescanned: RescanOutcome = { outcome: 'completed', category };

  it('calls rescan_category with the Category id and a progress channel', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(rescanned);
    await rescanCategory('cargo-target', () => {});
    expect(invoke).toHaveBeenLastCalledWith('rescan_category', {
      categoryId: 'cargo-target',
      onProgress: expect.any(Channel),
    });
  });

  it('returns the resolved outcome unchanged', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(rescanned);
    await expect(rescanCategory('cargo-target', () => {})).resolves.toEqual(rescanned);
  });

  it('forwards each progress message to the callback', async () => {
    const onProgress = vi.fn();
    vi.mocked(invoke).mockResolvedValueOnce({ outcome: 'cancelled' });
    await rescanCategory('cargo-target', onProgress);
    sentChannel().onmessage(progress);
    expect(onProgress).toHaveBeenCalledExactlyOnceWith(progress);
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('no Scan to rescan');
    await expect(rescanCategory('cargo-target', () => {})).rejects.toBe('no Scan to rescan');
  });
});
