import { Channel, invoke } from '@tauri-apps/api/core';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  type CachedScan,
  type CategoryResult,
  cancelScan,
  type Item,
  isCachedScan,
  loadCachedScan,
  type Owner,
  preselectedAt,
  type RescanOutcome,
  rescanCategory,
  type ScanOutcome,
  type ScanProgress,
  type ScanReport,
  type SnapshotMeta,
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
      unavailable: null,
      preselected: true,
      protected: false,
      sizeComplete: false,
      command: 'rm -rf --one-file-system -- /home/u/p/target',
    },
  ],
  readings: [],
  totalBytes: 2048,
  error: null,
  denied: null,
};

const report: ScanReport = {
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
  scannedAt: 1_700_000_000,
  snapperConfigured: false,
  pins: {
    pinned: { node: { '20.11.1': ['/data/web', '/data/api'] }, rust: { stable: ['/data/cli'] } },
    unknown: { python: ['/data/ml'] },
    unknownAnyTool: ['/data/odd'],
  },
};

const completed: ScanOutcome = { outcome: 'completed', report };

const progress: ScanProgress = {
  files: 12,
  bytes: 4096,
  currentPath: '/home/u',
  elapsedMs: 300,
  usedBytes: 1 << 20,
  found: [],
};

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

describe('loadCachedScan', () => {
  const cached: CachedScan = {
    report,
    staleAfterSecs: 86_400,
    staleAfterDays: 14,
  };

  it('calls load_cached_scan with the Volume id', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(null);
    await loadCachedScan('0f3c2a1e');
    expect(invoke).toHaveBeenLastCalledWith('load_cached_scan', { volumeId: '0f3c2a1e' });
  });

  it('returns null unchanged when there is no cached Scan', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(null);
    await expect(loadCachedScan('0f3c2a1e')).resolves.toBeNull();
  });

  it('returns the cached Scan unchanged', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(cached);
    await expect(loadCachedScan('0f3c2a1e')).resolves.toEqual(cached);
  });

  describe('a cached Scan of an unexpected shape', () => {
    afterEach(() => {
      vi.restoreAllMocks();
    });

    it.each([
      ['an empty report', { report: {} }],
      ['a report with an empty volume', { report: { volume: {} } }],
      ['a threshold that is not a number', { report, staleAfterSecs: 'x', staleAfterDays: 14 }],
      ['no pre-selection threshold', { report, staleAfterSecs: 86_400 }],
      [
        'categories that are not an array',
        { report: { ...report, categories: {} }, staleAfterSecs: 1, staleAfterDays: 14 },
      ],
    ])('resolves to null and logs once for %s', async (_, payload) => {
      const error = vi.spyOn(console, 'error').mockImplementation(() => {});
      vi.mocked(invoke).mockResolvedValueOnce(payload);
      await expect(loadCachedScan('0f3c2a1e')).resolves.toBeNull();
      expect(error).toHaveBeenCalledExactlyOnceWith(
        '[leteo] discarding a cached Scan of an unexpected shape',
      );
    });
  });
});

describe('isCachedScan', () => {
  const cached: CachedScan = { report, staleAfterSecs: 86_400, staleAfterDays: 14 };
  const item = category.items[0];

  it('accepts a well-formed cached Scan', () => {
    expect(isCachedScan(cached)).toBe(true);
  });

  it('accepts an Item without an owner, as a cache from an older build holds', () => {
    expect('owner' in item).toBe(false);
    expect(isCachedScan(cached)).toBe(true);
  });

  it('accepts an Item with an owner', () => {
    const owner: Owner = {
      kind: 'worktree',
      group: '/home/u/p',
      worktree: { gitdirMissing: false, lastCommitAt: 1_699_000_000 },
    };
    const value: CachedScan = {
      ...cached,
      report: { ...report, categories: [{ ...category, items: [{ ...item, owner }] }] },
    };
    expect(isCachedScan(value)).toBe(true);
  });

  it('accepts an Item without snapshot metadata, as a cache from an older build holds', () => {
    expect('snapshot' in item).toBe(false);
    expect(isCachedScan(cached)).toBe(true);
  });

  it.each<[string, SnapshotMeta | null]>([
    ['null', null],
    [
      'set',
      {
        config: 'root',
        number: 412,
        kind: 'post',
        date: '2026-10-01 09:12:44',
        description: 'pacman -Syu',
        cleanup: 'number',
        preNumber: 411,
      },
    ],
  ])('accepts an Item with snapshot metadata %s', (_, snapshot) => {
    const value: CachedScan = {
      ...cached,
      report: { ...report, categories: [{ ...category, items: [{ ...item, snapshot }] }] },
    };
    expect(isCachedScan(value)).toBe(true);
  });

  it('accepts an unavailable Item', () => {
    const value: CachedScan = {
      ...cached,
      report: {
        ...report,
        categories: [{ ...category, items: [{ ...item, unavailable: 'Install pacman-contrib.' }] }],
      },
    };
    expect(isCachedScan(value)).toBe(true);
  });

  it.each([
    ['null', null],
    ['an array', [cached]],
    ['an infinite threshold', { ...cached, staleAfterSecs: Number.POSITIVE_INFINITY }],
    ['a missing pre-selection threshold', { ...cached, staleAfterDays: undefined }],
    ['a pre-selection threshold that is not a number', { ...cached, staleAfterDays: '14' }],
    ['a report that is not an object', { ...cached, report: 'report' }],
    [
      'a volume uuid that is not a string',
      { ...cached, report: { ...report, volume: { ...report.volume, uuid: 1 } } },
    ],
    [
      'a volume without sizes',
      { ...cached, report: { ...report, volume: { uuid: 'u', fsType: 'ext4' } } },
    ],
    ['a missing scannedAt', { ...cached, report: { ...report, scannedAt: undefined } }],
    ['a NaN scannedAt', { ...cached, report: { ...report, scannedAt: Number.NaN } }],
    [
      'a missing snapperConfigured',
      { ...cached, report: { ...report, snapperConfigured: undefined } },
    ],
    ['a denied list that is not an array', { ...cached, report: { ...report, denied: null } }],
    [
      'a denied path without a path',
      { ...cached, report: { ...report, denied: [{ reason: 'unreadable' }] } },
    ],
    ['a Category that is null', { ...cached, report: { ...report, categories: [null] } }],
    [
      'a Category without an id',
      { ...cached, report: { ...report, categories: [{ ...category, id: undefined }] } },
    ],
    [
      'a Category without items',
      { ...cached, report: { ...report, categories: [{ ...category, items: undefined }] } },
    ],
    [
      'a Category with an undefined error',
      { ...cached, report: { ...report, categories: [{ ...category, error: undefined }] } },
    ],
    [
      'a Category without totalBytes',
      { ...cached, report: { ...report, categories: [{ ...category, totalBytes: '2 kB' }] } },
    ],
    [
      'an Item that is null',
      { ...cached, report: { ...report, categories: [{ ...category, items: [null] }] } },
    ],
    [
      'an Item without a command',
      {
        ...cached,
        report: {
          ...report,
          categories: [{ ...category, items: [{ ...item, command: undefined }] }],
        },
      },
    ],
    [
      'an Item without a clean method',
      {
        ...cached,
        report: { ...report, categories: [{ ...category, items: [{ ...item, clean: null }] }] },
      },
    ],
    [
      'an Item without preselected',
      {
        ...cached,
        report: {
          ...report,
          categories: [{ ...category, items: [{ ...item, preselected: 'yes' }] }],
        },
      },
    ],
    ...(
      [
        ['without orphaned', { orphaned: undefined }],
        ['with an orphaned that is not a boolean', { orphaned: 'no' }],
        ['without unavailable, as a v2 cache holds', { unavailable: undefined }],
        ['with an unavailable that is not a string', { unavailable: true }],
        ['without staleness', { staleness: undefined }],
        ['with a staleness that is null', { staleness: null }],
        ['with a staleness of an unknown kind', { staleness: { kind: 'atime', at: 1_000 } }],
        ['with an explicit staleness without at', { staleness: { kind: 'explicit' } }],
        [
          'with an evidence-mtime staleness without a file',
          { staleness: { kind: 'evidence-mtime', at: 1_000 } },
        ],
        [
          'with an evidence-mtime staleness with a NaN at',
          { staleness: { kind: 'evidence-mtime', file: 'CACHEDIR.TAG', at: Number.NaN } },
        ],
      ] as const
    ).map(([what, patch]): [string, unknown] => [
      `an Item ${what}`,
      {
        ...cached,
        report: { ...report, categories: [{ ...category, items: [{ ...item, ...patch }] }] },
      },
    ]),
    [
      'an Item without protected, as a v1 cache holds',
      {
        ...cached,
        report: {
          ...report,
          categories: [{ ...category, items: [{ ...item, protected: undefined }] }],
        },
      },
    ],
  ])('rejects %s', (_, value) => {
    expect(isCachedScan(value)).toBe(false);
  });
});

describe('preselectedAt', () => {
  const NOW = 1_800_000_000;
  const DAY = 86_400;
  const usedSecsAgo = (secs: number): Item['staleness'] => ({ kind: 'explicit', at: NOW - secs });

  // The same rows as `shared_truth_table` in crates/leteo-core/src/domain/preselect.rs.
  it.each<[string, Pick<Item, 'safety' | 'staleness' | 'orphaned'>, number, boolean]>([
    [
      'amber',
      { safety: 'your-call', staleness: usedSecsAgo(30 * DAY), orphaned: false },
      14,
      false,
    ],
    [
      'orphaned emerald',
      { safety: 'regenerates', staleness: usedSecsAgo(0), orphaned: true },
      14,
      true,
    ],
    [
      'age == threshold',
      { safety: 'regenerates', staleness: usedSecsAgo(14 * DAY), orphaned: false },
      14,
      false,
    ],
    [
      'age == threshold + 1 s',
      { safety: 'regenerates', staleness: usedSecsAgo(14 * DAY + 1), orphaned: false },
      14,
      true,
    ],
    [
      'unknown staleness',
      { safety: 'regenerates', staleness: { kind: 'unknown' }, orphaned: false },
      14,
      false,
    ],
    [
      'threshold 1 day, age 1 day',
      { safety: 'regenerates', staleness: usedSecsAgo(DAY), orphaned: false },
      1,
      false,
    ],
    [
      'threshold 1 day, age 1 day + 1 s',
      { safety: 'regenerates', staleness: usedSecsAgo(DAY + 1), orphaned: false },
      1,
      true,
    ],
    [
      'amber orphan',
      { safety: 'your-call', staleness: usedSecsAgo(30 * DAY), orphaned: true },
      14,
      false,
    ],
    [
      'stale by evidence mtime',
      {
        safety: 'regenerates',
        staleness: { kind: 'evidence-mtime', file: 'Cargo.lock', at: NOW - 15 * DAY },
        orphaned: false,
      },
      14,
      true,
    ],
    [
      'used after the Scan',
      { safety: 'regenerates', staleness: usedSecsAgo(-30 * DAY), orphaned: false },
      14,
      false,
    ],
  ])('%s', (_, item, staleAfterDays, expected) => {
    expect(preselectedAt(item, NOW, staleAfterDays)).toBe(expected);
  });
});
