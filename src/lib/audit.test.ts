import { invoke } from '@tauri-apps/api/core';
import { describe, expect, it, vi } from 'vitest';
import { type AuditEntry, listPrivilegedActions, runOf } from './audit';
import type { RunRecord } from './history';

const entry: AuditEntry = {
  timestamp: 1_791_300_000,
  pkexecUid: 1000,
  op: 'paccache-trim',
  args: '{"keep":1,"keepUninstalled":0}',
  argv: [['/usr/bin/paccache', '-r', '-k', '1']],
  statuses: [0],
  result: 'ok',
  exit: 0,
  durationMs: 1834,
  reason: null,
};

/** A Run spanning `startedAt` to `endedAt`; only the window matters to `runOf`. */
function run(startedAt: number, endedAt: number): RunRecord {
  return {
    schemaVersion: 1,
    id: `${startedAt}-4242-0`,
    startedAt,
    endedAt,
    volume: { uuid: '8c5e2f41-9a7b-4d3c-b1e0-6f2a3d4c5b6a', fsType: 'btrfs', mountPoint: '/' },
    fingerprint: '66ae756a965e368f',
    plannedSteps: [],
    steps: [],
    reconciliation: {
      deletedBytes: 0,
      movedBytes: 0,
      availBeforeBytes: null,
      availAfterBytes: null,
      gainedBytes: null,
      notYetReturnedBytes: null,
      measuredAt: endedAt,
      mayStillBeSettling: false,
      mayBeCompressed: false,
    },
  };
}

/** The entry, logged at `timestamp`. */
function at(timestamp: number): AuditEntry {
  return { ...entry, timestamp };
}

describe('listPrivilegedActions', () => {
  it('calls the list_privileged_actions command with no arguments', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([entry]);
    await listPrivilegedActions();
    expect(invoke).toHaveBeenLastCalledWith('list_privileged_actions');
    expect(vi.mocked(invoke).mock.lastCall).toHaveLength(1);
  });

  it('returns the resolved entries unchanged', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([entry]);
    await expect(listPrivilegedActions()).resolves.toEqual([entry]);
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('permission denied');
    await expect(listPrivilegedActions()).rejects.toBe('permission denied');
  });
});

describe('runOf', () => {
  const window = run(1_791_300_000, 1_791_300_030);

  it('links an entry logged at the Run start', () => {
    expect(runOf(at(1_791_300_000), [window])).toBe(window);
  });

  it('links an entry logged at the Run end', () => {
    expect(runOf(at(1_791_300_030), [window])).toBe(window);
  });

  it('links nothing one second before the Run start', () => {
    expect(runOf(at(1_791_299_999), [window])).toBeUndefined();
  });

  it('links nothing one second after the Run end', () => {
    expect(runOf(at(1_791_300_031), [window])).toBeUndefined();
  });

  it('prefers the shortest of overlapping windows', () => {
    const long = run(1_791_299_900, 1_791_300_100);
    const short = run(1_791_300_010, 1_791_300_020);
    expect(runOf(at(1_791_300_015), [long, short])).toBe(short);
    expect(runOf(at(1_791_300_015), [short, long])).toBe(short);
  });

  it('prefers the later start between windows of equal length', () => {
    const earlier = run(1_791_300_000, 1_791_300_020);
    const later = run(1_791_300_010, 1_791_300_030);
    expect(runOf(at(1_791_300_015), [earlier, later])).toBe(later);
    expect(runOf(at(1_791_300_015), [later, earlier])).toBe(later);
  });

  it('links nothing when there are no Runs', () => {
    expect(runOf(entry, [])).toBeUndefined();
  });
});
