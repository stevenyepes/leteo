import { Channel, invoke } from '@tauri-apps/api/core';
import { describe, expect, it, vi } from 'vitest';
import {
  answerGate,
  buildPlan,
  type MoveRequest,
  type Plan,
  preflight,
  type RunEvent,
  type RunReport,
  type StepPreflight,
  startRun,
  stopRun,
} from './run';

const selection = ['/home/ana/.cache/uv', '/var/lib/systemd/coredump'];
const moves: MoveRequest[] = [{ path: '/home/ana/vm/disk.img', targetDir: '/mnt/disk2' }];
const fingerprint = '66ae756a965e368f';

// The same Plan the core serde test pins, so a drift between the two is easy to spot.
const plan: Plan = {
  steps: [
    {
      id: 1,
      title: 'Test',
      category: 'package-caches',
      itemIds: [0, 1],
      itemPaths: ['/home/ana/.cache/uv/wheels-v5', '/home/ana/.cache/uv/archive-v0'],
      display: 'uv cache clean --cache-dir /home/ana/.cache/uv',
      kind: {
        kind: 'user-command',
        argv: ['uv', 'cache', 'clean', '--cache-dir', '/home/ana/.cache/uv'],
      },
      needsRoot: false,
      expectedBytes: 3072,
      dependsOn: [],
    },
    {
      id: 2,
      title: 'Test',
      category: 'system-apps',
      itemIds: [4],
      itemPaths: ['/var/lib/systemd/coredump'],
      display:
        "/usr/bin/find /var/lib/systemd/coredump -xdev -mindepth 1 -maxdepth 1 -type f -name 'core.*' -delete",
      kind: { kind: 'privileged', op: { op: 'coredump-clean' } },
      needsRoot: true,
      expectedBytes: 300,
      dependsOn: [],
    },
  ],
  fingerprint,
};

const checks: StepPreflight[] = [
  {
    step: 1,
    result: {
      kind: 'protected',
      path: '/home/ana/.cache/uv',
      resolved: '/home/ana/.ssh',
      protected: { kind: 'floor', floor: '/home/ana/.ssh' },
    },
  },
  { step: 2, result: { kind: 'gate-not-available-yet' } },
  {
    step: 3,
    result: {
      kind: 'resolves-elsewhere',
      path: '/home/ana/proj/target',
      resolved: '/home/ana/other/target',
    },
  },
];

const report: RunReport = {
  steps: [
    { step: 1, outcome: { outcome: 'done' }, deletedBytes: 3072 },
    {
      step: 2,
      outcome: { outcome: 'not-run', reason: { kind: 'gate-not-available-yet' } },
      deletedBytes: 0,
    },
  ],
  reconciliation: {
    deletedBytes: 3072,
    movedBytes: 0,
    availBeforeBytes: 1_000_000,
    availAfterBytes: 999_000,
    gainedBytes: -1000,
    notYetReturnedBytes: 4072,
    measuredAt: 1_790_000_000,
    mayStillBeSettling: true,
    mayBeCompressed: false,
  },
};

const event: RunEvent = { kind: 'line', step: 1, stream: 'stderr', line: 'Removed 2 files' };

/** The Channel the last `invoke` call was given as `onEvent`. */
function sentChannel(): Channel<RunEvent> {
  const args: unknown = vi.mocked(invoke).mock.lastCall?.[1];
  if (typeof args !== 'object' || args === null || !('onEvent' in args)) {
    throw new Error('invoke was not given an onEvent channel');
  }
  const channel: unknown = args.onEvent;
  if (!(channel instanceof Channel)) {
    throw new Error('onEvent is not a Channel');
  }
  return channel;
}

describe('buildPlan', () => {
  it('calls build_plan with the moves beside the selection', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(plan);
    await buildPlan(selection, moves);
    expect(invoke).toHaveBeenLastCalledWith('build_plan', { selection, moves });
  });

  it('sends no moves when given none', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(plan);
    await buildPlan(selection);
    expect(invoke).toHaveBeenLastCalledWith('build_plan', { selection, moves: [] });
  });

  it('returns the resolved Plan unchanged', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(plan);
    await expect(buildPlan(selection)).resolves.toEqual(plan);
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('no Scan to plan from');
    await expect(buildPlan(selection)).rejects.toBe('no Scan to plan from');
  });
});

describe('preflight', () => {
  it('calls preflight with the selection, the moves and the reviewed fingerprint', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(checks);
    await preflight(selection, moves, fingerprint);
    expect(invoke).toHaveBeenLastCalledWith('preflight', {
      selection,
      moves,
      reviewedFingerprint: fingerprint,
    });
  });

  it('returns the resolved results unchanged', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(checks);
    await expect(preflight(selection, [], fingerprint)).resolves.toEqual(checks);
  });

  it('returns a user-protected refusal with its entry path', async () => {
    const userProtected: StepPreflight[] = [
      {
        step: 1,
        result: {
          kind: 'protected',
          path: '/home/ana/work/app/target',
          resolved: '/home/ana/work/app/target',
          protected: { kind: 'user', protectedPath: '/home/ana/work' },
        },
      },
    ];
    vi.mocked(invoke).mockResolvedValueOnce(userProtected);
    await expect(preflight(selection, [], fingerprint)).resolves.toEqual(userProtected);
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('the Plan changed since it was reviewed');
    await expect(preflight(selection, [], fingerprint)).rejects.toBe(
      'the Plan changed since it was reviewed',
    );
  });
});

describe('startRun', () => {
  it('calls start_run with the selection, the moves, the reviewed fingerprint and an event channel', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(report);
    await startRun(selection, moves, fingerprint, () => {});
    expect(invoke).toHaveBeenLastCalledWith('start_run', {
      selection,
      moves,
      reviewedFingerprint: fingerprint,
      approveGates: false,
      onEvent: expect.any(Channel),
    });
  });

  it('sends the approval of every gated Step when the user gave it', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(report);
    await startRun(selection, [], fingerprint, () => {}, true);
    expect(invoke).toHaveBeenLastCalledWith(
      'start_run',
      expect.objectContaining({ approveGates: true }),
    );
  });

  it('returns the resolved report unchanged', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(report);
    await expect(startRun(selection, [], fingerprint, () => {})).resolves.toEqual(report);
  });

  it('forwards each event to the callback', async () => {
    const onEvent = vi.fn();
    vi.mocked(invoke).mockResolvedValueOnce(report);
    await startRun(selection, [], fingerprint, onEvent);
    sentChannel().onmessage(event);
    expect(onEvent).toHaveBeenCalledExactlyOnceWith(event);
  });

  it('forwards the count of lines a Step wrote past the limit', async () => {
    const omitted: RunEvent = { kind: 'lines-omitted', step: 1, count: 99_000 };
    const onEvent = vi.fn();
    vi.mocked(invoke).mockResolvedValueOnce(report);
    await startRun(selection, [], fingerprint, onEvent);
    sentChannel().onmessage(omitted);
    expect(onEvent).toHaveBeenCalledExactlyOnceWith(omitted);
  });

  it('forwards a settling event with its interim Reconciliation unchanged', async () => {
    const settling: RunEvent = {
      kind: 'settling',
      reconciliation: { ...report.reconciliation, mayStillBeSettling: true },
      settleBy: 1_790_000_040,
      commitSecs: 30,
      deadlineSecs: 40,
    };
    const onEvent = vi.fn();
    vi.mocked(invoke).mockResolvedValueOnce(report);
    await startRun(selection, [], fingerprint, onEvent);
    sentChannel().onmessage(settling);
    expect(onEvent).toHaveBeenCalledExactlyOnceWith(settling);
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('a Run is already running');
    await expect(startRun(selection, [], fingerprint, () => {})).rejects.toBe(
      'a Run is already running',
    );
  });
});

describe('stopRun', () => {
  it('calls the stop_run command', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(true);
    await stopRun();
    expect(invoke).toHaveBeenLastCalledWith('stop_run');
  });

  it('returns whether a Run was running', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(false);
    await expect(stopRun()).resolves.toBe(false);
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('boom');
    await expect(stopRun()).rejects.toBe('boom');
  });
});

describe('answerGate', () => {
  it('calls answer_gate with only the Step id and the decision', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(true);
    await answerGate(3, 'skip');
    expect(invoke).toHaveBeenLastCalledWith('answer_gate', { step: 3, decision: 'skip' });
  });

  it('returns whether the answer was accepted', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(false);
    await expect(answerGate(3, 'authenticate')).resolves.toBe(false);
  });

  it('propagates a rejection as a string', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('no Run is waiting on a Gate');
    const reason: unknown = await answerGate(3, 'skip').catch((e: unknown) => e);
    expect(typeof reason === 'string' && reason).toBe('no Run is waiting on a Gate');
  });
});

describe('the mocked Run commands', () => {
  it('answer without a per-test mock, with or without moves', async () => {
    await expect(buildPlan([])).resolves.toEqual({ steps: [], fingerprint: '0000000000000000' });
    await expect(buildPlan([], moves)).resolves.toEqual({
      steps: [],
      fingerprint: '0000000000000000',
    });
    await expect(preflight([], moves, '0000000000000000')).resolves.toEqual([]);
    await expect(startRun([], moves, '0000000000000000', () => {})).resolves.toEqual({
      steps: [],
      reconciliation: {
        deletedBytes: 0,
        availBeforeBytes: null,
        availAfterBytes: null,
        gainedBytes: null,
        notYetReturnedBytes: null,
        measuredAt: 0,
        mayStillBeSettling: false,
        mayBeCompressed: false,
      },
    });
    await expect(stopRun()).resolves.toBe(false);
    await expect(answerGate(1, 'skip')).resolves.toBe(true);
  });
});
