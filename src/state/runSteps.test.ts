import { describe, expect, it } from 'vitest';
import { formatBytes } from '../lib/format';
import type {
  GapCause,
  GateSkipReason,
  MoveStage,
  PreflightResult,
  Reconciliation,
  Step,
  StepOutcome,
} from '../lib/run';
import { describeResult } from './review';
import type { RunState, StepState } from './run';
import {
  describeStep,
  GAP_SUMMARY,
  gapCauseView,
  isNearBottom,
  reconciliationLabel,
  reconciliationShares,
  runOutcome,
  type StepView,
  settleRemainingSecs,
} from './runSteps';

function step(id: number, needsRoot = false): Step {
  return {
    id,
    title: `Step ${id}`,
    category: 'build-artifacts',
    itemIds: [id],
    itemPaths: [`/home/ana/project-${id}/target`],
    display: `rm -- /home/ana/project-${id}/target`,
    kind: needsRoot
      ? { kind: 'privileged', op: { op: 'coredump-clean' } }
      : { kind: 'user-command', argv: ['rm', '--', `/home/ana/project-${id}/target`] },
    needsRoot,
    expectedBytes: 1024,
    dependsOn: [],
  };
}

function moveStep(id: number): Step {
  const source = '/home/ana/vms/win.qcow2';
  const destination = '/mnt/big/vms/win.qcow2';
  return {
    ...step(id),
    title: 'win.qcow2',
    category: 'large-files',
    itemPaths: [source],
    display: `cp --reflink=never --sparse=always -- ${source} ${destination}`,
    kind: {
      kind: 'move',
      source,
      destination,
      argvs: [
        ['cp', '--reflink=never', '--sparse=always', '--', source, destination],
        ['sync', '--', destination],
        ['cmp', '--', source, destination],
        ['rm', '--', source],
      ],
    },
  };
}

function finished(outcome: StepOutcome): StepState {
  return { state: 'finished', outcome, deletedBytes: 0 };
}

const queuedGate: StepView = {
  key: 'queued',
  label: 'Queued',
  tone: 'inert',
  glyph: 'lock',
  detail: 'needs admin rights',
};

const legacyGate: StepView = {
  key: 'gate',
  label: 'Not available yet',
  tone: 'inert',
  glyph: 'lock',
  detail: 'Needs administrator rights; arrives in a later release.',
};

const waiting: StepState = {
  state: 'waiting',
  launch: ['/usr/bin/pkexec', '--disable-internal-agent', '/usr/lib/leteo/leteo-helper'],
  commands: [['/usr/bin/coredumpctl', '--quiet', 'vacuum']],
  timeoutSecs: 600,
};

const gateSkips: [GateSkipReason, string][] = [
  ['by-you', 'by you'],
  ['polkit-dismissed', 'you dismissed the polkit dialog'],
  ['polkit-denied', 'polkit denied or could not ask'],
  ['helper-missing', 'needs the installed package: leteo-bin from the AUR, or the .deb or .rpm'],
  ['timed-out', 'timed out waiting for your answer; nothing ran'],
  ['stopped', 'Run stopped while waiting for your answer; nothing ran'],
];

const cases: { name: string; step: Step; state: StepState; expected: StepView }[] = [
  {
    name: 'queued',
    step: step(1),
    state: { state: 'queued' },
    expected: { key: 'queued', label: 'Queued', tone: 'inert', glyph: 'ring-dashed' },
  },
  {
    name: 'running',
    step: step(1),
    state: { state: 'running' },
    expected: { key: 'running', label: 'Running', tone: 'live', glyph: 'ring-spin' },
  },
  {
    name: 'done',
    step: step(1),
    state: finished({ outcome: 'done' }),
    expected: { key: 'done', label: 'Done', tone: 'safe', glyph: 'check' },
  },
  {
    name: 'failed',
    step: step(1),
    state: finished({ outcome: 'failed', exitCode: 1, signal: null, stderrTail: ['denied'] }),
    expected: { key: 'failed', label: 'Failed', tone: 'error', glyph: 'cross', detail: 'exit 1' },
  },
  {
    name: 'skipped',
    step: step(1),
    state: finished({ outcome: 'skipped', preflight: { kind: 'missing', path: '/gone' } }),
    expected: {
      key: 'skipped',
      label: 'Skipped',
      tone: 'inert',
      glyph: 'skip',
      detail: 'missing · /gone',
    },
  },
  {
    name: 'in-use',
    step: step(1),
    state: finished({ outcome: 'in-use', pid: 42, comm: 'cargo', cwd: '/home/ana/project-1' }),
    expected: {
      key: 'in-use',
      label: 'In use',
      tone: 'decision',
      glyph: 'pause',
      detail: 'cargo (PID 42) in /home/ana/project-1',
    },
  },
  {
    name: 'not-run, depends-on',
    step: step(2),
    state: finished({ outcome: 'not-run', reason: { kind: 'depends-on', step: 1 } }),
    expected: {
      key: 'not-run',
      label: 'Not run',
      tone: 'inert',
      glyph: 'dash',
      detail: 'depends on Step 1',
    },
  },
  {
    name: 'not-run, stopped',
    step: step(2),
    state: finished({ outcome: 'not-run', reason: { kind: 'stopped' } }),
    expected: {
      key: 'not-run',
      label: 'Not run',
      tone: 'inert',
      glyph: 'dash',
      detail: 'Run stopped',
    },
  },
  {
    name: 'stopped',
    step: step(1),
    state: finished({ outcome: 'stopped' }),
    expected: {
      key: 'stopped',
      label: 'Stopped',
      tone: 'error',
      glyph: 'stop',
      detail: 'Stopped by you',
    },
  },
  ...gateSkips.map(([reason, detail]) => ({
    name: `gate-skipped, ${reason}`,
    step: step(3, true),
    state: finished({ outcome: 'gate-skipped', reason }),
    expected: { key: 'skipped', label: 'Skipped', tone: 'inert', glyph: 'skip', detail } as const,
  })),
  { name: 'gate, queued', step: step(3, true), state: { state: 'queued' }, expected: queuedGate },
  {
    name: 'gate, waiting',
    step: step(3, true),
    state: waiting,
    expected: { key: 'waiting', label: 'Waiting on you', tone: 'decision', glyph: 'lock' },
  },
  {
    name: 'gate, not-run gate-not-available-yet',
    step: step(3, true),
    state: finished({ outcome: 'not-run', reason: { kind: 'gate-not-available-yet' } }),
    expected: legacyGate,
  },
];

describe('describeStep', () => {
  it.each(cases)('maps $name', ({ step, state, expected }) => {
    expect(describeStep(step, state)).toStrictEqual(expected);
  });

  it('gives every state key its own label', () => {
    const labels = new Map<string, string>();
    for (const { step, state } of cases) {
      const view = describeStep(step, state);
      labels.set(view.key, view.label);
    }

    expect([...labels.keys()].sort()).toStrictEqual([
      'done',
      'failed',
      'gate',
      'in-use',
      'not-run',
      'queued',
      'running',
      'skipped',
      'stopped',
      'waiting',
    ]);
    expect(new Set(labels.values()).size).toBe(10);
  });

  it('reads a queued Gate as queued and only a legacy not-run Gate as not available yet', () => {
    const gated = step(4, true);

    expect(describeStep(gated, { state: 'queued' }).label).toBe('Queued');
    expect(
      describeStep(
        gated,
        finished({ outcome: 'not-run', reason: { kind: 'gate-not-available-yet' } }),
      ).label,
    ).toBe('Not available yet');
  });

  it('reads a queued, waiting or running Step as not run once the Run has ended', () => {
    const notRun: StepView = {
      key: 'not-run',
      label: 'Not run',
      tone: 'inert',
      glyph: 'dash',
      detail: 'Run ended before this Step',
    };

    expect(describeStep(step(1), { state: 'queued' }, true)).toStrictEqual(notRun);
    expect(describeStep(step(1), { state: 'running' }, true)).toStrictEqual(notRun);
    expect(describeStep(step(4, true), { state: 'queued' }, true)).toStrictEqual(notRun);
    expect(describeStep(step(4, true), waiting, true)).toStrictEqual(notRun);
  });

  it.each(cases.filter(({ state }) => state.state === 'finished'))(
    'leaves a finished $name Step unchanged once the Run has ended',
    ({ step, state }) => {
      expect(describeStep(step, state, true)).toStrictEqual(describeStep(step, state));
    },
  );

  it('shows the signal when a failed Step has no exit code', () => {
    const view = describeStep(
      step(1),
      finished({ outcome: 'failed', exitCode: null, signal: 9, stderrTail: [] }),
    );

    expect(view.detail).toBe('signal 9');
  });

  it('says the command could not start when it has neither exit code nor signal', () => {
    const view = describeStep(
      step(1),
      finished({ outcome: 'failed', exitCode: null, signal: null, stderrTail: ['ENOENT'] }),
    );

    expect(view.detail).toBe('could not start');
  });

  it.each<[MoveStage, string]>([
    ['copy', 'Copy'],
    ['sync', 'Sync'],
    ['verify', 'Verify'],
  ])('says a %s failure kept the source and names the destination', (stage, name) => {
    const view = describeStep(
      moveStep(1),
      finished({
        outcome: 'move-failed',
        stage,
        exitCode: 1,
        signal: null,
        stderrTail: ['differ: byte 1'],
        destination: '/mnt/big/vms/win.qcow2',
      }),
    );

    expect(view).toStrictEqual({
      key: 'failed',
      label: 'Failed',
      tone: 'error',
      glyph: 'cross',
      detail: `${name} failed (exit 1) — source kept; copy left at /mnt/big/vms/win.qcow2`,
    });
    expect(`${view.label} ${view.detail}`).not.toMatch(/polkit|admin/i);
  });

  it('says how a move stage ended when it has no exit code', () => {
    const view = describeStep(
      moveStep(1),
      finished({
        outcome: 'move-failed',
        stage: 'copy',
        exitCode: null,
        signal: null,
        stderrTail: [],
        destination: '/mnt/big/vms/win.qcow2',
      }),
    );

    expect(view.detail).toBe(
      'Copy failed (could not start) — source kept; copy left at /mnt/big/vms/win.qcow2',
    );
  });

  it.each<MoveStage>(['copy', 'sync', 'verify'])(
    'says a Stop during %s kept the source and names the destination',
    (stage) => {
      const view = describeStep(
        moveStep(1),
        finished({ outcome: 'move-stopped', stage, destination: '/mnt/big/vms/win.qcow2' }),
      );

      expect(view).toStrictEqual({
        key: 'stopped',
        label: 'Stopped',
        tone: 'error',
        glyph: 'stop',
        detail: `Stopped by you during ${stage} — source kept; copy left at /mnt/big/vms/win.qcow2`,
      });
      expect(`${view.label} ${view.detail}`).not.toMatch(/polkit|admin/i);
    },
  );

  it.each<StepOutcome>([
    {
      outcome: 'move-failed',
      stage: 'remove',
      exitCode: 1,
      signal: null,
      stderrTail: ['rm: cannot remove'],
      destination: '/mnt/big/vms/win.qcow2',
    },
    { outcome: 'move-stopped', stage: 'remove', destination: '/mnt/big/vms/win.qcow2' },
  ])('never promises the source is kept after a $outcome at remove (D269)', (result) => {
    const view = describeStep(moveStep(1), finished(result));

    expect(view.detail).not.toContain('source kept');
    expect(view.detail).toMatch(
      /the source may already be removed; copy left at \/mnt\/big\/vms\/win\.qcow2$/,
    );
  });

  it.each<MoveStage>(['copy', 'verify'])('still says the source is kept at %s', (stage) => {
    const destination = '/mnt/big/vms/win.qcow2';
    const failed = describeStep(
      moveStep(1),
      finished({
        outcome: 'move-failed',
        stage,
        exitCode: 1,
        signal: null,
        stderrTail: [],
        destination,
      }),
    );
    const stopped = describeStep(
      moveStep(1),
      finished({ outcome: 'move-stopped', stage, destination }),
    );

    expect(failed.detail).toContain('source kept');
    expect(stopped.detail).toContain('source kept');
  });

  it('names the file and the target folder of a queued or running move Step', () => {
    const detail = 'Move win.qcow2 to /mnt/big/vms';

    expect(describeStep(moveStep(1), { state: 'queued' })).toStrictEqual({
      key: 'queued',
      label: 'Queued',
      tone: 'inert',
      glyph: 'ring-dashed',
      detail,
    });
    expect(describeStep(moveStep(1), { state: 'running' })).toStrictEqual({
      key: 'running',
      label: 'Running',
      tone: 'live',
      glyph: 'ring-spin',
      detail,
    });
  });

  const preflights: PreflightResult[] = [
    { kind: 'ok' },
    { kind: 'missing', path: '/gone' },
    { kind: 'symlink', path: '/link' },
    { kind: 'device-changed', path: '/mnt', recorded: 1, now: 2 },
    { kind: 'device-unknown', path: '/mnt' },
    { kind: 'unreadable', path: '/locked', error: 'Permission denied' },
    {
      kind: 'protected',
      path: '/home/ana/.ssh',
      resolved: '/home/ana/.ssh',
      protected: { kind: 'floor', floor: '/home/ana/.ssh' },
    },
    { kind: 'resolves-elsewhere', path: '/a/b', resolved: '/c/b' },
    { kind: 'tool-cleans-elsewhere', path: '/a/b', cleans: '/c/b' },
    { kind: 'worktree-blocked', path: '/wt', reason: 'This worktree is locked in git.' },
    { kind: 'in-use', pid: 42, comm: 'cargo', cwd: '/project' },
    { kind: 'gate-not-available-yet' },
    { kind: 'gate-asks-polkit' },
    { kind: 'gate-needs-package' },
    { kind: 'not-a-file', path: '/home/ana/vms' },
    { kind: 'open-by', path: '/home/ana/vms/win.qcow2', pid: 4242, comm: 'qemu-system-x86' },
    { kind: 'destination-exists', path: '/mnt/big/vms/win.qcow2' },
    { kind: 'destination-parent-missing', path: '/mnt/big/vms' },
    { kind: 'destination-not-directory', path: '/mnt/big/vms' },
    { kind: 'destination-same-device', path: '/home/ana/elsewhere' },
    { kind: 'destination-pseudo-fs', path: '/tmp', fsType: 'tmpfs' },
    { kind: 'destination-too-large', path: '/mnt/stick', needed: 8_000_000_000, fsType: 'vfat' },
    { kind: 'no-space', path: '/mnt/big', needed: 40_000_000_000, avail: 12_400_000_000 },
  ];

  it.each(preflights)('keeps a skipped Step inert with the skip glyph for $kind', (preflight) => {
    const view = describeStep(step(1), finished({ outcome: 'skipped', preflight }));
    const result = describeResult(preflight);

    expect(view).toMatchObject({ key: 'skipped', label: 'Skipped', tone: 'inert', glyph: 'skip' });
    expect(view.detail).toBe(result.detail ? `${result.label} · ${result.detail}` : result.label);
  });

  it('says what a skipped move Step found', () => {
    const view = describeStep(
      moveStep(1),
      finished({
        outcome: 'skipped',
        preflight: {
          kind: 'no-space',
          path: '/mnt/big',
          needed: 40_000_000_000,
          avail: 12_400_000_000,
        },
      }),
    );

    expect(view.detail).toBe(
      'not enough space · /mnt/big · needs 40 GB plus room to spare, 12 GB free',
    );
  });

  it.each(gateSkips)('never draws a gate-skipped %s Step as an error', (reason) => {
    const view = describeStep(step(3, true), finished({ outcome: 'gate-skipped', reason }));

    expect(view.tone).not.toBe('error');
    expect(view.tone).toBe('inert');
    expect(view.glyph).toBe('skip');
  });

  it('covers preflight kinds that describeResult draws as errors', () => {
    const errorKinds = preflights.filter((p) => describeResult(p).tone === 'error');

    expect(errorKinds.map((p) => p.kind)).toContain('symlink');
    for (const preflight of errorKinds) {
      expect(describeStep(step(1), finished({ outcome: 'skipped', preflight })).tone).toBe('inert');
    }
  });
});

function reconciliation(overrides: Partial<Reconciliation>): Reconciliation {
  return {
    deletedBytes: 4_000_000_000,
    movedBytes: 0,
    availBeforeBytes: 10_000_000_000,
    availAfterBytes: 13_000_000_000,
    gainedBytes: 3_000_000_000,
    notYetReturnedBytes: 1_000_000_000,
    measuredAt: 1_760_000_000,
    mayStillBeSettling: false,
    mayBeCompressed: false,
    ...overrides,
  };
}

function expectFractions(shares: { gained: number; pending: number }) {
  for (const share of [shares.gained, shares.pending]) {
    expect(Number.isNaN(share)).toBe(false);
    expect(share).toBeGreaterThanOrEqual(0);
    expect(share).toBeLessThanOrEqual(1);
  }
}

describe('reconciliationShares', () => {
  it('splits deleted space into gained and not yet returned', () => {
    const shares = reconciliationShares(reconciliation({}));

    expect(shares).toEqual({ gained: 0.75, pending: 0.25 });
    expectFractions(shares);
  });

  it('returns 0, never NaN, when nothing was deleted', () => {
    const shares = reconciliationShares(
      reconciliation({ deletedBytes: 0, gainedBytes: 0, notYetReturnedBytes: 0 }),
    );

    expect(shares).toEqual({ gained: 0, pending: 0 });
  });

  it('returns 0, never NaN, when nothing was deleted but space was gained', () => {
    const shares = reconciliationShares(
      reconciliation({ deletedBytes: 0, gainedBytes: 500, notYetReturnedBytes: 0 }),
    );

    expect(shares).toEqual({ gained: 0, pending: 0 });
  });

  it('draws null readings at width 0', () => {
    const shares = reconciliationShares(
      reconciliation({ gainedBytes: null, notYetReturnedBytes: null }),
    );

    expect(shares).toEqual({ gained: 0, pending: 0 });
  });

  it('clamps a negative gain to 0 and scales pending above deleted to the whole bar', () => {
    const shares = reconciliationShares(
      reconciliation({ deletedBytes: 100, gainedBytes: -10, notYetReturnedBytes: 110 }),
    );

    expect(shares).toEqual({ gained: 0, pending: 1 });
    expectFractions(shares);
  });

  it('keeps shares within the bar when the Volume gained more than was deleted', () => {
    const shares = reconciliationShares(
      reconciliation({ deletedBytes: 100, gainedBytes: 200, notYetReturnedBytes: 0 }),
    );

    expect(shares).toEqual({ gained: 1, pending: 0 });
  });
});

describe('reconciliationLabel', () => {
  it('holds the deleted, signed gained and not yet returned values', () => {
    const label = reconciliationLabel(reconciliation({}));

    expect(label).toBe(
      `Deleted ${formatBytes(4_000_000_000)}; free space gained +${formatBytes(3_000_000_000)}; not yet returned ${formatBytes(1_000_000_000)}`,
    );
  });

  it('reads not measured for null readings, never 0 B', () => {
    const label = reconciliationLabel(
      reconciliation({ gainedBytes: null, notYetReturnedBytes: null }),
    );

    expect(label).toBe(
      `Deleted ${formatBytes(4_000_000_000)}; free space gained not measured; not yet returned not measured`,
    );
    expect(label).not.toContain('0 B');
  });

  it('signs a negative gain with a minus and does not clamp it', () => {
    const label = reconciliationLabel(
      reconciliation({ deletedBytes: 100, gainedBytes: -3_000_000_000, notYetReturnedBytes: 110 }),
    );

    expect(label).toContain(`free space gained −${formatBytes(3_000_000_000)}`);
  });

  it('says the numbers may still be settling only when they may', () => {
    expect(reconciliationLabel(reconciliation({ mayStillBeSettling: true }))).toMatch(
      /; may still be settling$/,
    );
    expect(reconciliationLabel(reconciliation({}))).not.toContain('settling');
  });

  it('says Deleted is the uncompressed size only when the Volume compresses, after settling', () => {
    expect(
      reconciliationLabel(reconciliation({ mayStillBeSettling: true, mayBeCompressed: true })),
    ).toMatch(
      /; may still be settling; Deleted is the uncompressed size, so part of not yet returned may be compression$/,
    );
    expect(reconciliationLabel(reconciliation({ mayBeCompressed: true }))).toMatch(
      /not yet returned \S+ \S+; Deleted is the uncompressed size/,
    );
    expect(reconciliationLabel(reconciliation({}))).not.toContain('uncompressed');
  });
});

describe('isNearBottom', () => {
  it('is true exactly at the bottom', () => {
    expect(isNearBottom(600, 400, 1000)).toBe(true);
  });

  it('is true within the slack', () => {
    expect(isNearBottom(592, 400, 1000)).toBe(true);
  });

  it('is false above the slack', () => {
    expect(isNearBottom(591, 400, 1000)).toBe(false);
  });

  it('takes a custom slack', () => {
    expect(isNearBottom(550, 400, 1000, 50)).toBe(true);
  });
});

describe('runOutcome', () => {
  const plan = { fingerprint: 'a1b2c3d4e5f60718', steps: [step(1), step(2)] };
  const live = {
    plan,
    startedAt: 0,
    volume: null,
    snapperConfigured: false,
    steps: [],
    events: [],
    dropped: 0,
  };
  const failed: StepOutcome = { outcome: 'failed', exitCode: 1, signal: null, stderrTail: [] };
  const done: StepOutcome = { outcome: 'done' };
  const settling = {
    reconciliation: reconciliation({ mayStillBeSettling: true }),
    settleBy: 1_700_000_065,
    commitSecs: 30,
    deadlineSecs: 65,
  };

  function doneRun(outcomes: StepOutcome[], mayStillBeSettling: boolean): RunState {
    return {
      phase: 'done',
      ...live,
      report: {
        steps: outcomes.map((outcome, i) => ({ step: i + 1, outcome, deletedBytes: 0 })),
        reconciliation: reconciliation({ mayStillBeSettling }),
      },
    };
  }

  it.each<{ expected: string; outcome: StepOutcome }>([
    { expected: 'Failed', outcome: failed },
    { expected: 'Stopped', outcome: { outcome: 'stopped' } },
    {
      expected: 'Failed',
      outcome: {
        outcome: 'move-failed',
        stage: 'verify',
        exitCode: 1,
        signal: null,
        stderrTail: [],
        destination: '/mnt/big/vms/win.qcow2',
      },
    },
    {
      expected: 'Stopped',
      outcome: { outcome: 'move-stopped', stage: 'copy', destination: '/mnt/big/vms/win.qcow2' },
    },
    {
      expected: 'Incomplete',
      outcome: { outcome: 'skipped', preflight: { kind: 'missing', path: '/home/ana/x' } },
    },
    {
      expected: 'Incomplete',
      outcome: { outcome: 'in-use', pid: 4242, comm: 'cargo', cwd: '/home/ana' },
    },
    { expected: 'Incomplete', outcome: { outcome: 'not-run', reason: { kind: 'stopped' } } },
    ...gateSkips.map(([reason]) => ({
      expected: 'Incomplete',
      outcome: { outcome: 'gate-skipped', reason } as const,
    })),
  ])('reads $expected for a $outcome.outcome Step, settling or not', ({ expected, outcome }) => {
    expect(runOutcome(doneRun([done, outcome], true))).toBe(expected);
    expect(runOutcome(doneRun([done, outcome], false))).toBe(expected);
  });

  it('ranks Failed over Stopped over Incomplete', () => {
    const stopped: StepOutcome = { outcome: 'stopped' };
    const notRun: StepOutcome = { outcome: 'not-run', reason: { kind: 'stopped' } };

    expect(runOutcome(doneRun([notRun, stopped, failed], true))).toBe('Failed');
    expect(runOutcome(doneRun([notRun, stopped], true))).toBe('Stopped');
  });

  it('reads Finished for an all-Done Run, may still be settling or not', () => {
    expect(runOutcome(doneRun([done, done], true))).toBe('Finished');
    expect(runOutcome(doneRun([done, done], false))).toBe('Finished');
  });

  it('reads Settling while the running Run waits for btrfs to settle', () => {
    const steps: StepState[] = [{ state: 'finished', outcome: done, deletedBytes: 0 }];
    expect(runOutcome({ phase: 'running', ...live, steps, settling })).toBe('Settling');
  });

  it('reads Waiting on you over Settling while a Step waits at its Gate', () => {
    expect(runOutcome({ phase: 'running', ...live, steps: [waiting], settling })).toBe(
      'Waiting on you',
    );
  });

  it('reads Waiting on you while the running Run waits on a Step', () => {
    const steps: StepState[] = [{ state: 'finished', outcome: done, deletedBytes: 0 }, waiting];
    expect(runOutcome({ phase: 'running', ...live, steps, settling: null })).toBe('Waiting on you');
    expect(
      runOutcome({ phase: 'running', ...live, steps: [{ state: 'running' }], settling: null }),
    ).toBe('Running');
  });

  it('names the phase while the Run is not done', () => {
    expect(runOutcome({ phase: 'running', ...live, settling: null })).toBe('Running');
    expect(runOutcome({ phase: 'error', ...live, message: 'refused' })).toBe('Failed');
    expect(runOutcome({ phase: 'idle' })).toBe('No Run yet');
  });
});

describe('settleRemainingSecs', () => {
  it('counts the whole seconds left until the final reading', () => {
    expect(settleRemainingSecs(1_700_000_065, 1_700_000_000_000)).toBe(65);
  });

  it('is 0 once the final reading is due', () => {
    expect(settleRemainingSecs(1_700_000_065, 1_700_000_070_000)).toBe(0);
  });

  it('rounds a part second up', () => {
    expect(settleRemainingSecs(1_700_000_065, 1_700_000_000_400)).toBe(65);
    expect(settleRemainingSecs(1_700_000_065, 1_700_000_064_999)).toBe(1);
  });
});

describe('gapCauseView', () => {
  const unexplained: GapCause = { cause: 'unexplained', bytes: 40, returnsOnItsOwn: false };

  it('names each process holding deleted files with what closing it frees', () => {
    const cause: GapCause = {
      cause: 'open-files',
      processes: [
        { pid: 41, process: 'firefox', bytes: 4096 },
        { pid: 7, process: '', bytes: 10 },
      ],
      uninspectedProcesses: 1,
      bytes: 4106,
      returnsOnItsOwn: true,
    };
    const view = gapCauseView(cause, [cause], false);
    expect(view.bytes).toBe(formatBytes(4106));
    expect(view.measured).toBe(true);
    expect(view.returns).toBe(true);
    expect(view.holders).toEqual([
      { name: 'firefox', pid: '41', bytes: formatBytes(4096) },
      { name: 'a process', pid: '7', bytes: formatBytes(10) },
    ]);
    expect(view.actions).toEqual(['1 process could not be inspected, such as a system service.']);
  });

  it('says only that some processes could not be inspected when none of the user’s holds any', () => {
    const cause: GapCause = {
      cause: 'open-files',
      processes: [],
      uninspectedProcesses: 12,
      bytes: null,
      returnsOnItsOwn: false,
    };
    const view = gapCauseView(cause, [cause, unexplained], false);
    expect(view.bytes).toBe('unknown');
    expect(view.measured).toBe(false);
    expect(view.returns).toBe(false);
    expect(view.line).toMatch(/None of your programs/);
    expect(view.actions).toEqual(['12 processes could not be inspected, e.g. system services.']);
  });

  it('points the snapshots cause at the pin check row only when the Run offers it', () => {
    const cause: GapCause = { cause: 'snapshots', bytes: null, returnsOnItsOwn: false };
    expect(gapCauseView(cause, [cause], true).actions).toEqual([
      '“Check snapper snapshots pinning freed space” lists them.',
    ]);
    expect(gapCauseView(cause, [cause], false).actions).toEqual([]);
    expect(gapCauseView(cause, [cause], true).bytes).toBe('unknown');
  });

  it('gives snapshots the most they can pin when the Run measured it', () => {
    const cause: GapCause = {
      cause: 'snapshots',
      atMostBytes: 660_000_000,
      bytes: null,
      returnsOnItsOwn: false,
    };
    const view = gapCauseView(cause, [cause], false);
    expect(view.bytes).toBe(`at most ${formatBytes(660_000_000)}`);
    expect(view.measured).toBe(false);
    expect(view.line).toContain('at most this much');
  });

  it('gives other writers what they wrote, and never a size of their own', () => {
    const cause: GapCause = {
      cause: 'other-writers',
      writtenBytes: 10_000_000,
      bytes: null,
      returnsOnItsOwn: false,
    };
    const view = gapCauseView(cause, [cause], false);
    expect(view.line).toContain(`at least ${formatBytes(10_000_000)} more`);
    expect(view.bytes).toBe('unknown');
  });

  it('only settling comes back on its own among the unmeasured causes', () => {
    const settling = gapCauseView(
      { cause: 'settling', bytes: null, returnsOnItsOwn: true },
      [],
      false,
    );
    expect(settling.returns).toBe(true);
    expect(settling.line).toMatch(/next transaction commit/);
    const compression = gapCauseView(
      { cause: 'compression', bytes: null, returnsOnItsOwn: false },
      [],
      false,
    );
    expect(compression.returns).toBe(false);
    expect(compression.line).toMatch(/never on disk/);
  });

  it('says the unexplained part may be an unmeasured cause only when one is listed', () => {
    const compression: GapCause = { cause: 'compression', bytes: null, returnsOnItsOwn: false };
    expect(gapCauseView(unexplained, [compression, unexplained], false).line).toMatch(
      /may be the causes above/,
    );
    expect(gapCauseView(unexplained, [unexplained], false).line).toBe(
      'Leteo found no cause for this part.',
    );
    expect(gapCauseView(unexplained, [unexplained], false).bytes).toBe(formatBytes(40));
  });

  it('asks the panel question', () => {
    expect(GAP_SUMMARY).toBe('Why hasn’t all of it come back?');
  });
});
