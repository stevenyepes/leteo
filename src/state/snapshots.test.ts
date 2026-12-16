import { invoke } from '@tauri-apps/api/core';
import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CategoryResult, ScanItem, ScanOutcome, ScanReport } from '../lib/scan';
import type { SnapshotsOutcome, SnapshotsView } from '../lib/snapshots';
import { beginScan, getScan, loadCached, resetScan } from './scan';
import { getSelection, resetSelection, setItemSelected } from './selection';
import {
  authenticateListing,
  getSnapshots,
  QUOTAS_INCONSISTENT,
  QUOTAS_OFF,
  QUOTAS_UNREAD,
  resetSnapshots,
  skipListing,
  useSnapshots,
} from './snapshots';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();

const VOLUME = '0f3c2a1e-7b4d-4e8a-9c21-5d6e7f809a1b';

const held: ScanReport = {
  volume: {
    uuid: VOLUME,
    fsType: 'btrfs',
    encrypted: false,
    sizeBytes: 500_000_000_000,
    usedBytes: 200_000_000_000,
    availBytes: 275_000_000_000,
    mounts: [{ target: '/', fsroot: '/@', subvolume: '@', options: ['rw'] }],
    containsHome: true,
  },
  categories: [],
  denied: [],
  unclaimedBytes: 0,
  durationMs: 1,
  scannedAt: 1_700_000_000,
  snapperConfigured: true,
  pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
};

const snapshotItem: ScanItem = {
  path: 'snapper:root/412',
  category: 'snapshots',
  safety: 'your-call',
  clean: { kind: 'privileged', op: { op: 'snapper-delete', config: 'root', ids: [412] } },
  sizeBytes: 0,
  staleness: { kind: 'explicit', at: 1_600_000_000 },
  orphaned: false,
  project: null,
  detector: 'snapper',
  label: 'Snapshot 412',
  recurrenceTip: null,
  note: null,
  unavailable: null,
  preselected: false,
  protected: false,
  sizeComplete: false,
  command: '/usr/bin/snapper --config root delete 412',
};

const category: CategoryResult = {
  id: 'snapper',
  category: 'snapshots',
  label: 'Snapshots',
  items: [snapshotItem],
  readings: [],
  totalBytes: 0,
  error: null,
  denied: null,
};

const snapper: SnapshotsView = {
  source: 'snapper',
  category,
  failed: [],
  quotas: { state: 'off' },
  configs: [{ config: 'root', subvolume: '/' }],
};

const btrfs: SnapshotsView = {
  source: 'btrfs',
  filesystems: [
    {
      mount: '/',
      uuid: VOLUME,
      listing: { state: 'listed', subvolumes: [{ id: 260, path: '.snapshots/1/snapshot' }] },
    },
  ],
};

interface Pending {
  resolve: (outcome: SnapshotsOutcome) => void;
  reject: (reason: unknown) => void;
}

interface PendingScan {
  (outcome: ScanOutcome): void;
  reject: (reason: unknown) => void;
}

/** Holds every `list_snapshots` and `start_scan` open until the test settles it. */
function mockCommands(): { listings: Pending[]; scans: PendingScan[] } {
  const listings: Pending[] = [];
  const scans: PendingScan[] = [];
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'list_snapshots') {
      return new Promise((resolve, reject) => {
        listings.push({ resolve, reject });
      });
    }
    if (cmd === 'start_scan') {
      return new Promise((resolve, reject) => {
        scans.push(Object.assign((outcome: ScanOutcome) => resolve(outcome), { reject }));
      });
    }
    return defaultInvoke?.(cmd, args);
  });
  return { listings, scans };
}

function listCalls(): number {
  return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'list_snapshots').length;
}

/** Lets settled promises run their handlers. */
async function flush(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 0));
}

/** Begins a Scan and completes it with `held`, through `scans` from mockCommands. */
async function holdReport(scans: PendingScan[]): Promise<void> {
  beginScan(VOLUME);
  scans[scans.length - 1]?.({ outcome: 'completed', report: held });
  await flush();
}

beforeEach(() => {
  vi.mocked(invoke).mockClear();
});

afterEach(() => {
  act(() => {
    resetScan();
    resetSelection();
    resetSnapshots();
  });
  if (defaultInvoke) {
    vi.mocked(invoke).mockImplementation(defaultInvoke);
  }
});

describe('QUOTAS_*', () => {
  it('keeps the quota notes the Snapshots screen shows', () => {
    expect(QUOTAS_OFF).toBe('Sizes need btrfs quotas, which Leteo does not enable.');
    expect(QUOTAS_UNREAD).toBe('Leteo could not read the btrfs quotas, so sizes are not shown.');
    expect(QUOTAS_INCONSISTENT).toBe(
      'btrfs marks its quota numbers inconsistent, so sizes may be stale.',
    );
  });
});

describe('skipListing', () => {
  it('goes from idle to skipped by-you without invoking anything', () => {
    expect(getSnapshots()).toEqual({ phase: 'idle' });
    skipListing();
    expect(getSnapshots()).toEqual({ phase: 'skipped', reason: 'by-you' });
    expect(invoke).not.toHaveBeenCalled();
  });
});

describe('authenticateListing', () => {
  it('lists, then merges the snapper Category into the scan report', async () => {
    const { listings, scans } = mockCommands();
    await holdReport(scans);
    authenticateListing(VOLUME);
    expect(getSnapshots()).toEqual({ phase: 'listing' });
    expect(invoke).toHaveBeenCalledWith('list_snapshots', { volumeId: VOLUME });
    listings[0]?.resolve({ state: 'listed', view: snapper });
    await flush();
    expect(getSnapshots()).toEqual({ phase: 'listed', view: snapper, volumeId: VOLUME });
    expect(getScan().report?.categories).toEqual([category]);
  });

  it('does not merge a btrfs view', async () => {
    const { listings, scans } = mockCommands();
    await holdReport(scans);
    const before = getScan().report;
    authenticateListing(VOLUME);
    listings[0]?.resolve({ state: 'listed', view: btrfs });
    await flush();
    expect(getSnapshots()).toEqual({ phase: 'listed', view: btrfs, volumeId: VOLUME });
    expect(getScan().report).toBe(before);
  });

  it('gives skipped, not failed, when polkit is dismissed', async () => {
    const { listings } = mockCommands();
    authenticateListing(VOLUME);
    listings[0]?.resolve({ state: 'skipped', reason: 'polkit-dismissed' });
    await flush();
    expect(getSnapshots()).toEqual({ phase: 'skipped', reason: 'polkit-dismissed' });
  });

  it('gives failed with the message when the call rejects', async () => {
    const { listings } = mockCommands();
    authenticateListing(VOLUME);
    listings[0]?.reject('No Scan is stored yet.');
    await flush();
    expect(getSnapshots()).toEqual({ phase: 'failed', message: 'No Scan is stored yet.' });
  });

  it('refuses a second Authenticate while listing', async () => {
    const { listings } = mockCommands();
    authenticateListing(VOLUME);
    authenticateListing(VOLUME);
    expect(listCalls()).toBe(1);
    listings[0]?.resolve({ state: 'listed', view: btrfs });
    await flush();
    expect(getSnapshots()).toEqual({ phase: 'listed', view: btrfs, volumeId: VOLUME });
  });

  it('takes the earlier snapper Category and its selection out of the report when it starts', async () => {
    const { listings, scans } = mockCommands();
    await holdReport(scans);
    authenticateListing(VOLUME);
    listings[0]?.resolve({ state: 'listed', view: snapper });
    await flush();
    setItemSelected(snapshotItem, true);
    expect([...getSelection()]).toEqual([snapshotItem.path]);
    authenticateListing(VOLUME);
    expect(getSnapshots()).toEqual({ phase: 'listing' });
    expect(getScan().report?.categories).toEqual([]);
    expect(getSelection().size).toBe(0);
  });

  it.each<[string, (pending: Pending) => void]>([
    ['skipped', (pending) => pending.resolve({ state: 'skipped', reason: 'polkit-dismissed' })],
    ['failed', (pending) => pending.reject('the query exited 5')],
    ['btrfs', (pending) => pending.resolve({ state: 'listed', view: btrfs })],
  ])('leaves no snapper Category after a re-list that is %s', async (_, settle) => {
    const { listings, scans } = mockCommands();
    await holdReport(scans);
    authenticateListing(VOLUME);
    listings[0]?.resolve({ state: 'listed', view: snapper });
    await flush();
    authenticateListing(VOLUME);
    const relist = listings[1];
    if (relist) settle(relist);
    await flush();
    expect(getSnapshots().phase).not.toBe('listing');
    expect(getScan().report?.categories).toEqual([]);
  });

  it('never merges a snapper Category into a held report of another Volume', async () => {
    const { listings, scans } = mockCommands();
    await holdReport(scans);
    const before = getScan().report;
    authenticateListing('another-volume');
    expect(invoke).toHaveBeenCalledWith('list_snapshots', { volumeId: 'another-volume' });
    listings[0]?.resolve({ state: 'listed', view: snapper });
    await flush();
    expect(getSnapshots()).toEqual({
      phase: 'listed',
      view: snapper,
      volumeId: 'another-volume',
    });
    expect(getScan().report).toBe(before);
  });

  it('merges into a cached report of the listed Volume', async () => {
    const { listings } = mockCommands();
    vi.mocked(invoke).mockImplementationOnce(async () => ({
      report: held,
      staleAfterDays: 30,
      staleAfterSecs: 86_400,
    }));
    loadCached(VOLUME);
    await flush();
    expect(getScan().fromCache).toBe(true);
    authenticateListing(VOLUME);
    listings[0]?.resolve({ state: 'listed', view: snapper });
    await flush();
    expect(getScan().report?.categories).toEqual([category]);
    expect(getScan().fromCache).toBe(true);
  });

  it('notifies useSnapshots subscribers', () => {
    mockCommands();
    const { result } = renderHook(() => useSnapshots());
    act(() => authenticateListing(VOLUME));
    expect(result.current).toEqual({ phase: 'listing' });
  });
});

describe('reset', () => {
  /** Holds a report and lists `snapper` into it, through the commands from mockCommands. */
  async function listSnapper(commands: ReturnType<typeof mockCommands>): Promise<void> {
    await holdReport(commands.scans);
    authenticateListing(VOLUME);
    commands.listings[commands.listings.length - 1]?.resolve({ state: 'listed', view: snapper });
    await flush();
    expect(getSnapshots()).toEqual({ phase: 'listed', view: snapper, volumeId: VOLUME });
  }

  it('stays listed while a new Scan runs, and goes back to idle only when it completes', async () => {
    const commands = mockCommands();
    await listSnapper(commands);
    beginScan(VOLUME);
    expect(getSnapshots()).toEqual({ phase: 'listed', view: snapper, volumeId: VOLUME });
    commands.scans[1]?.({ outcome: 'completed', report: held });
    await flush();
    expect(getSnapshots()).toEqual({ phase: 'idle' });
  });

  it('stays listed when a new Scan is cancelled', async () => {
    const commands = mockCommands();
    await listSnapper(commands);
    beginScan(VOLUME);
    commands.scans[1]?.({ outcome: 'cancelled' });
    await flush();
    expect(getScan().run).toMatchObject({ phase: 'cancelled' });
    expect(getSnapshots()).toEqual({ phase: 'listed', view: snapper, volumeId: VOLUME });
    expect(getScan().report?.categories).toEqual([category]);
  });

  it('stays listed when a new Scan fails', async () => {
    const commands = mockCommands();
    await listSnapper(commands);
    beginScan(VOLUME);
    commands.scans[1]?.reject('the walk failed');
    await flush();
    expect(getScan().run).toMatchObject({ phase: 'error' });
    expect(getSnapshots()).toEqual({ phase: 'listed', view: snapper, volumeId: VOLUME });
  });

  it('lands a listing in flight when a Scan pressed meanwhile is refused as busy', async () => {
    const { listings, scans } = mockCommands();
    await holdReport(scans);
    authenticateListing(VOLUME);
    beginScan(VOLUME);
    scans[1]?.reject('Snapshots are being listed; answer or dismiss the polkit dialog first.');
    await flush();
    listings[0]?.resolve({ state: 'listed', view: snapper });
    await flush();
    expect(getSnapshots()).toEqual({ phase: 'listed', view: snapper, volumeId: VOLUME });
    expect(getScan().report?.categories).toEqual([category]);
  });

  it('goes back to idle when a cached load lands', async () => {
    mockCommands();
    skipListing();
    vi.mocked(invoke).mockImplementationOnce(async () => ({
      report: held,
      staleAfterDays: 30,
      staleAfterSecs: 86_400,
    }));
    loadCached(VOLUME);
    await flush();
    expect(getScan().report).not.toBeNull();
    expect(getSnapshots()).toEqual({ phase: 'idle' });
  });

  it('drops a listing that lands after a new Scan completed, merging nothing', async () => {
    const { listings, scans } = mockCommands();
    await holdReport(scans);
    authenticateListing(VOLUME);
    await holdReport(scans);
    listings[0]?.resolve({ state: 'listed', view: snapper });
    await flush();
    expect(getSnapshots()).toEqual({ phase: 'idle' });
    expect(getScan().report?.categories).toEqual([]);
  });
});
