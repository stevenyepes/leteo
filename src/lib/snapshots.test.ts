import { invoke } from '@tauri-apps/api/core';
import { describe, expect, it, vi } from 'vitest';
import {
  isListingGate,
  type ListingGate,
  listSnapshots,
  type SnapshotsOutcome,
  snapshotListingGate,
} from './snapshots';

// One snapper snapshot, one config that failed and both configs' subvolumes, as the core serde test shapes them.
const listed: SnapshotsOutcome = {
  state: 'listed',
  view: {
    source: 'snapper',
    category: {
      id: 'snapper',
      category: 'snapshots',
      label: 'Snapper snapshots',
      items: [
        {
          path: 'snapper:root/412',
          category: 'snapshots',
          safety: 'your-call',
          clean: { kind: 'privileged', op: { op: 'snapper-delete', config: 'root', ids: [412] } },
          sizeBytes: 4096,
          staleness: { kind: 'unknown' },
          orphaned: false,
          project: null,
          detector: 'snapper',
          label: 'Snapper snapshot',
          recurrenceTip: null,
          note: null,
          unavailable: null,
          snapshot: {
            config: 'root',
            number: 412,
            kind: 'post',
            date: '2026-10-01 09:12:44',
            description: 'pacman -Syu',
            cleanup: 'number',
            preNumber: 411,
          },
          preselected: false,
          protected: false,
          sizeComplete: true,
          command: '/usr/bin/snapper --config root delete 412',
        },
      ],
      readings: [],
      totalBytes: 4096,
      error: null,
      denied: null,
    },
    failed: [{ target: 'home', status: 1, stderr: 'Unknown config.' }],
    quotas: { state: 'on', inconsistent: false },
    configs: [
      { config: 'root', subvolume: '/' },
      { config: 'home', subvolume: null },
    ],
  },
};

describe('listSnapshots', () => {
  it('calls list_snapshots with the Volume to place the snapshots on', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(listed);
    await listSnapshots('8c5e2f41');
    expect(invoke).toHaveBeenLastCalledWith('list_snapshots', { volumeId: '8c5e2f41' });
  });

  it('returns a listed outcome unchanged', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(listed);
    await expect(listSnapshots('8c5e2f41')).resolves.toEqual(listed);
  });

  it('returns a btrfs view unchanged', async () => {
    const btrfs: SnapshotsOutcome = {
      state: 'listed',
      view: {
        source: 'btrfs',
        filesystems: [
          {
            mount: '/',
            uuid: '8c5e2f41-9a7b-4d3c-b1e0-6f2a3d4c5b6a',
            listing: { state: 'listed', subvolumes: [{ id: 257, path: '@snapshots/1' }] },
          },
          {
            mount: '/data',
            uuid: '0f3c2a1e-7b4d-4e8a-9c21-5d6e7f809a1b',
            listing: { state: 'failed', status: 1, stderr: 'ERROR: not a btrfs filesystem' },
          },
        ],
      },
    };
    vi.mocked(invoke).mockResolvedValueOnce(btrfs);
    await expect(listSnapshots('8c5e2f41')).resolves.toEqual(btrfs);
  });

  it('returns a skipped outcome unchanged', async () => {
    const skipped: SnapshotsOutcome = { state: 'skipped', reason: 'polkit-dismissed' };
    vi.mocked(invoke).mockResolvedValueOnce(skipped);
    await expect(listSnapshots('8c5e2f41')).resolves.toEqual(skipped);
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('no Scan to add the snapshots to');
    await expect(listSnapshots('8c5e2f41')).rejects.toBe('no Scan to add the snapshots to');
  });
});

const gate: ListingGate = {
  launch: ['/usr/bin/pkexec', '--disable-internal-agent', '/usr/lib/leteo/leteo-helper'],
  ops: [{ op: 'snapshot-list' }, { op: 'qgroup-show' }],
};

describe('snapshotListingGate', () => {
  it('calls snapshot_listing_gate with no arguments and returns the Gate unchanged', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(gate);
    await expect(snapshotListingGate()).resolves.toEqual(gate);
    expect(invoke).toHaveBeenLastCalledWith('snapshot_listing_gate');
  });

  it('throws on a payload of an unexpected shape', async () => {
    vi.mocked(invoke).mockResolvedValueOnce({ launch: gate.launch });
    await expect(snapshotListingGate()).rejects.toThrow('unexpected shape');
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('no gate');
    await expect(snapshotListingGate()).rejects.toBe('no gate');
  });
});

describe('isListingGate', () => {
  it('accepts a launch and the listing ops', () => {
    expect(isListingGate(gate)).toBe(true);
  });

  it.each([
    ['null', null],
    ['an empty launch', { ...gate, launch: [] }],
    ['a launch part that is not a string', { ...gate, launch: ['/usr/bin/pkexec', 1] }],
    ['no ops', { ...gate, ops: [] }],
    ['an op that is not a listing op', { ...gate, ops: [{ op: 'coredump-clean' }] }],
    ['an op with a field', { ...gate, ops: [{ op: 'snapshot-list', config: 'root' }] }],
  ])('rejects %s', (_, value) => {
    expect(isListingGate(value)).toBe(false);
  });
});
