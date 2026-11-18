import { invoke } from '@tauri-apps/api/core';
import { describe, expect, it, vi } from 'vitest';
import { listRuns, type RunRecord, stepsRan } from './history';
import type { StepOutcome } from './run';

const record: RunRecord = {
  schemaVersion: 1,
  id: '1760000000-4242-0',
  startedAt: 1_760_000_000,
  endedAt: 1_760_000_012,
  volume: {
    uuid: '8c5e2f41-9a7b-4d3c-b1e0-6f2a3d4c5b6a',
    fsType: 'btrfs',
    mountPoint: '/',
  },
  fingerprint: '66ae756a965e368f',
  plannedSteps: [
    {
      step: 1,
      title: 'Test',
      display: 'uv cache clean --cache-dir /home/ana/.cache/uv',
      expectedBytes: 3072,
      gated: false,
      destination: null,
    },
    {
      step: 2,
      title: 'VM image',
      display: [
        'cp --no-dereference --no-target-directory --no-clobber --sparse=auto --preserve=timestamps -- /home/ana/vm/win11.qcow2 /mnt/data/VMs/win11.qcow2',
        'sync --data -- /mnt/data/VMs/win11.qcow2',
        'cmp --silent -- /home/ana/vm/win11.qcow2 /mnt/data/VMs/win11.qcow2',
        'rm -- /home/ana/vm/win11.qcow2',
      ].join('\n'),
      expectedBytes: 4096,
      gated: false,
      destination: '/mnt/data/VMs/win11.qcow2',
    },
  ],
  steps: [
    { step: 1, outcome: { outcome: 'done' }, deletedBytes: 3072 },
    { step: 2, outcome: { outcome: 'done' }, deletedBytes: 4096 },
  ],
  reconciliation: {
    deletedBytes: 7168,
    movedBytes: 4096,
    availBeforeBytes: 1_000_000,
    availAfterBytes: 1_002_048,
    gainedBytes: 2048,
    notYetReturnedBytes: 1024,
    measuredAt: 1_760_000_012,
    mayStillBeSettling: true,
    mayBeCompressed: false,
  },
};

/** A record whose Steps ended with `outcomes`, in order. */
function withOutcomes(outcomes: StepOutcome[]): RunRecord {
  return {
    ...record,
    steps: outcomes.map((outcome, i) => ({ step: i + 1, outcome, deletedBytes: 0 })),
  };
}

describe('listRuns', () => {
  it('calls the list_runs command with no arguments', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([record]);
    await listRuns();
    expect(invoke).toHaveBeenLastCalledWith('list_runs');
  });

  it('returns the resolved records unchanged', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([record]);
    await expect(listRuns()).resolves.toEqual([record]);
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('permission denied');
    await expect(listRuns()).rejects.toBe('permission denied');
  });
});

describe('stepsRan', () => {
  const done: StepOutcome = { outcome: 'done' };
  const failed: StepOutcome = {
    outcome: 'failed',
    exitCode: 1,
    signal: null,
    stderrTail: ['error: boom'],
  };
  const stopped: StepOutcome = { outcome: 'stopped' };
  const skipped: StepOutcome = { outcome: 'skipped', preflight: { kind: 'missing', path: '/x' } };
  const inUse: StepOutcome = { outcome: 'in-use', pid: 4242, comm: 'cargo', cwd: '/x' };
  const notRun: StepOutcome = { outcome: 'not-run', reason: { kind: 'stopped' } };
  const gateSkipped: StepOutcome = { outcome: 'gate-skipped', reason: 'polkit-denied' };

  it.each([
    ['done', done, 1],
    ['failed', failed, 1],
    ['stopped', stopped, 1],
    ['skipped', skipped, 0],
    ['in-use', inUse, 0],
    ['not-run', notRun, 0],
    ['gate-skipped', gateSkipped, 0],
  ])('counts a %s Step as %i', (_name, outcome, expected) => {
    expect(stepsRan(withOutcomes([outcome]))).toBe(expected);
  });

  it.each(['by-you', 'polkit-dismissed', 'polkit-denied', 'helper-missing'] as const)(
    'never counts a Gate skipped with reason %s, as the helper never ran',
    (reason) => {
      expect(stepsRan(withOutcomes([{ outcome: 'gate-skipped', reason }]))).toBe(0);
    },
  );

  it('counts only the Steps that were attempted across a mixed Run', () => {
    expect(
      stepsRan(withOutcomes([done, skipped, failed, inUse, stopped, notRun, gateSkipped])),
    ).toBe(3);
  });

  it('is 0 for a Run with no Steps', () => {
    expect(stepsRan(withOutcomes([]))).toBe(0);
  });
});
