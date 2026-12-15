import { Channel, invoke } from '@tauri-apps/api/core';
import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Plan, RunEvent, RunReport, Step } from '../lib/run';
import type { ScanItem, ScanReport } from '../lib/scan';
import type { Volume } from '../lib/volumes';
import { qualifiedKey } from './itemKey';
import { getMoves, queueMove, resetMoves } from './moves';
import {
  answerGateDecision,
  beginRun,
  GATE_ANSWER_REFUSED,
  getGateAnswer,
  getRun,
  RUN_OUTPUT_LIMIT,
  rescanAfterRun,
  resetRun,
  type Settling,
  type StepState,
  useGateAnswer,
  useRun,
} from './run';
import { beginScan, getScan, resetScan } from './scan';
import { getRemovedInLastRun, getSelection, resetSelection } from './selection';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();
const selection = ['/home/ana/.cache/uv', '/home/ana/project/target'];
const fingerprint = 'a1b2c3d4e5f60718';
const startedAt = 1_790_000_000_000;

function step(id: number, path: string, dependsOn: number[] = []): Step {
  return {
    id,
    title: path,
    category: 'build-artifacts',
    itemIds: [id],
    itemPaths: [path],
    display: `rm -rf -- ${path}`,
    kind: { kind: 'user-command', argv: ['rm', '-rf', '--', path] },
    needsRoot: false,
    expectedBytes: 1024,
    dependsOn,
  };
}

const plan: Plan = {
  fingerprint,
  steps: [step(1, '/home/ana/.cache/uv'), step(2, '/home/ana/project/target', [1])],
};
const queued: StepState[] = [{ state: 'queued' }, { state: 'queued' }];
const report: RunReport = {
  steps: [{ step: 1, outcome: { outcome: 'done' }, deletedBytes: 1024 }],
  reconciliation: {
    deletedBytes: 1024,
    movedBytes: 0,
    availBeforeBytes: 1000,
    availAfterBytes: 2024,
    gainedBytes: 1024,
    notYetReturnedBytes: 0,
    measuredAt: 1_790_000_000,
    mayStillBeSettling: false,
    mayBeCompressed: false,
  },
};

interface Pending {
  resolve: (report: RunReport) => void;
  reject: (reason: unknown) => void;
}

function mockRun(): Pending[] {
  const pending: Pending[] = [];
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'start_run') {
      return new Promise((resolve, reject) => {
        pending.push({ resolve, reject });
      });
    }
    return defaultInvoke?.(cmd, args);
  });
  return pending;
}

function sentChannel(): Channel<RunEvent> {
  const args: unknown = vi.mocked(invoke).mock.calls.find(([cmd]) => cmd === 'start_run')?.[1];
  if (typeof args !== 'object' || args === null || !('onEvent' in args)) {
    throw new Error('start_run was not given an onEvent channel');
  }
  const channel: unknown = args.onEvent;
  if (!(channel instanceof Channel)) throw new Error('onEvent is not a Channel');
  return channel;
}

function runCalls(): number {
  return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'start_run').length;
}

function running(): Extract<ReturnType<typeof getRun>, { phase: 'running' }> {
  const current = getRun();
  if (current.phase !== 'running') throw new Error(`expected running, got ${current.phase}`);
  return current;
}

beforeEach(() => {
  vi.mocked(invoke).mockClear();
  vi.spyOn(Date, 'now').mockReturnValue(startedAt);
});

afterEach(() => {
  act(() => resetRun());
  vi.mocked(Date.now).mockRestore();
  if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
});

describe('beginRun', () => {
  it('passes the selection and the Plan fingerprint, and publishes running to useRun', () => {
    mockRun();
    const { result } = renderHook(useRun);
    expect(result.current).toEqual({ phase: 'idle' });

    act(() => beginRun(selection, [], plan));

    expect(invoke).toHaveBeenCalledWith('start_run', {
      selection,
      moves: [],
      reviewedFingerprint: fingerprint,
      approveGates: false,
      onEvent: expect.any(Channel),
    });
    expect(result.current).toEqual({
      phase: 'running',
      plan,
      startedAt,
      volume: null,
      snapperConfigured: false,
      steps: queued,
      events: [],
      dropped: 0,
      settling: null,
    });
    expect(getRun()).toBe(result.current);
  });

  it('sends the queued moves to start_run beside the selection and the fingerprint', () => {
    mockRun();
    const moves = [
      { path: '/home/user/vm/disk.qcow2', targetDir: '/mnt/archive' },
      { path: '/home/user/models/big.gguf', targetDir: '/mnt/archive/models' },
    ];

    act(() => beginRun(selection, moves, plan));

    expect(invoke).toHaveBeenCalledWith('start_run', {
      selection,
      moves,
      reviewedFingerprint: fingerprint,
      approveGates: false,
      onEvent: expect.any(Channel),
    });
    expect(runCalls()).toBe(1);
  });

  it('appends channel events in arrival order, publishing a new snapshot each time', () => {
    mockRun();
    const { result } = renderHook(useRun);
    act(() => beginRun(selection, [], plan));
    const first: RunEvent = { kind: 'step-started', step: 1 };
    const second: RunEvent = { kind: 'line', step: 1, stream: 'stdout', line: 'done' };
    const before = getRun();

    act(() => sentChannel().onmessage(first));
    const afterFirst = getRun();
    expect(afterFirst).not.toBe(before);
    expect(result.current).toMatchObject({ phase: 'running', events: [first] });

    act(() => sentChannel().onmessage(second));
    expect(getRun()).not.toBe(afterFirst);
    expect(result.current).toMatchObject({ phase: 'running', events: [first, second] });
  });

  it('publishes done with the report and events when start_run resolves', async () => {
    const pending = mockRun();
    const { result } = renderHook(useRun);
    act(() => beginRun(selection, [], plan));
    const event: RunEvent = { kind: 'step-started', step: 1 };
    act(() => sentChannel().onmessage(event));

    await act(async () => pending[0]?.resolve(report));

    expect(result.current).toEqual({
      phase: 'done',
      plan,
      startedAt,
      volume: null,
      snapperConfigured: false,
      steps: [{ state: 'finished', outcome: { outcome: 'done' }, deletedBytes: 1024 }, queued[1]],
      events: [event],
      dropped: 0,
      report,
    });
  });

  it('retains only recent events across many Steps without losing the final report', async () => {
    const pending = mockRun();
    beginRun(selection, [], plan);
    const channel = sentChannel();
    const total = RUN_OUTPUT_LIMIT * 3;
    let atLimit: readonly RunEvent[] | undefined;

    for (let index = 0; index < total; index += 1) {
      channel.onmessage({
        kind: 'line',
        step: Math.floor(index / 50) + 1,
        stream: 'stdout',
        line: `line ${index}`,
      });
      const current = getRun();
      expect(current.phase).toBe('running');
      if (current.phase === 'running') {
        expect(current.events.length).toBeLessThanOrEqual(RUN_OUTPUT_LIMIT);
        if (index === RUN_OUTPUT_LIMIT - 1) atLimit = current.events;
      }
    }

    const running = getRun();
    expect(running.phase).toBe('running');
    if (running.phase !== 'running') return;
    expect(running.events).toHaveLength(RUN_OUTPUT_LIMIT);
    expect(running.events[0]).toMatchObject({ line: `line ${total - RUN_OUTPUT_LIMIT}` });
    expect(running.events[running.events.length - 1]).toMatchObject({ line: `line ${total - 1}` });
    expect(atLimit?.[0]).toMatchObject({ line: 'line 0' });

    await act(async () => pending[0]?.resolve(report));
    const done = getRun();
    expect(done.phase).toBe('done');
    if (done.phase !== 'done') return;
    expect(done.events).toHaveLength(RUN_OUTPUT_LIMIT);
    expect(done.report).toBe(report);
    expect(done.report.reconciliation.gainedBytes).toBe(1024);
  });

  it('counts evicted events, resetting on a new Run and keeping the count when it ends', async () => {
    const pending = mockRun();
    beginRun(selection, [], plan);
    const channel = sentChannel();
    const send = (count: number) => {
      for (let index = 0; index < count; index += 1) {
        channel.onmessage({ kind: 'line', step: 1, stream: 'stdout', line: `line ${index}` });
      }
    };

    send(RUN_OUTPUT_LIMIT);
    expect(running().dropped).toBe(0);
    send(50);
    expect(running().dropped).toBe(50);
    expect(running().events[0]).toMatchObject({ line: 'line 50' });

    await act(async () => pending[0]?.resolve(report));
    expect(getRun()).toMatchObject({ phase: 'done', dropped: 50 });

    vi.mocked(invoke).mockClear();
    beginRun(selection, [], plan);
    expect(running().dropped).toBe(0);
    const second = sentChannel();
    for (let index = 0; index < RUN_OUTPUT_LIMIT + 7; index += 1) {
      second.onmessage({ kind: 'line', step: 1, stream: 'stderr', line: `again ${index}` });
    }
    await act(async () => pending[1]?.reject('Run refused'));
    expect(getRun()).toMatchObject({ phase: 'error', dropped: 7 });
  });

  it('keeps an error message after earlier output is evicted', async () => {
    const pending = mockRun();
    beginRun(selection, [], plan);
    const channel = sentChannel();
    for (let index = 0; index <= RUN_OUTPUT_LIMIT; index += 1) {
      channel.onmessage({ kind: 'line', step: 1, stream: 'stderr', line: `line ${index}` });
    }

    await act(async () => pending[0]?.reject('Run refused'));
    const failed = getRun();
    expect(failed.phase).toBe('error');
    if (failed.phase !== 'error') return;
    expect(failed.events).toHaveLength(RUN_OUTPUT_LIMIT);
    expect(failed.message).toBe('Run refused');
  });

  it('publishes error with the rejection message and prior events', async () => {
    const pending = mockRun();
    act(() => beginRun(selection, [], plan));
    const event: RunEvent = { kind: 'step-started', step: 1 };
    act(() => sentChannel().onmessage(event));

    await act(async () => pending[0]?.reject('the Plan changed since it was reviewed'));

    expect(getRun()).toEqual({
      phase: 'error',
      plan,
      startedAt,
      volume: null,
      snapperConfigured: false,
      steps: [{ state: 'running' }, queued[1]],
      events: [event],
      dropped: 0,
      message: 'the Plan changed since it was reviewed',
    });
  });

  it('stringifies a non-string rejection', async () => {
    const pending = mockRun();
    beginRun(selection, [], plan);
    await act(async () => pending[0]?.reject(new Error('busy')));
    expect(getRun()).toMatchObject({ phase: 'error', events: [], message: 'Error: busy' });
  });

  it('drops events and settlement from an attempt superseded by resetRun', async () => {
    const pending = mockRun();
    beginRun(selection, [], plan);
    const stale = sentChannel();
    resetRun();
    const idle = getRun();

    act(() => stale.onmessage({ kind: 'step-started', step: 1 }));
    await act(async () => pending[0]?.resolve(report));

    expect(getRun()).toBe(idle);
    expect(getRun()).toEqual({ phase: 'idle' });
  });

  it('keeps a new Run when a reset attempt later rejects or emits events', async () => {
    const pending = mockRun();
    beginRun(selection, [], plan);
    const stale = sentChannel();
    resetRun();

    const newPlan: Plan = { fingerprint: 'fedcba9876543210', steps: [step(1, '/new/item')] };
    beginRun(['/new/item'], [], newPlan);
    const active = getRun();
    act(() => stale.onmessage({ kind: 'step-started', step: 1 }));
    await act(async () => pending[0]?.reject('old Run failed'));

    expect(getRun()).toBe(active);
    expect(getRun()).toEqual({
      phase: 'running',
      plan: newPlan,
      startedAt,
      volume: null,
      snapperConfigured: false,
      steps: [{ state: 'queued' }],
      events: [],
      dropped: 0,
      settling: null,
    });
    expect(runCalls()).toBe(2);

    await act(async () => pending[1]?.resolve(report));
    expect(getRun()).toMatchObject({ phase: 'done', plan: newPlan, events: [], report });
  });

  it('does not start a second Run while running', () => {
    mockRun();
    beginRun(selection, [], plan);
    const running = getRun();

    beginRun(['/different'], [], { fingerprint: 'different-fingerprint', steps: [] });

    expect(runCalls()).toBe(1);
    expect(getRun()).toBe(running);
  });
});

describe('Run settling', () => {
  const interim: Settling = {
    reconciliation: {
      ...report.reconciliation,
      availAfterBytes: 1500,
      gainedBytes: 500,
      notYetReturnedBytes: 524,
      mayStillBeSettling: true,
    },
    settleBy: 1_790_000_040,
    commitSecs: 30,
    deadlineSecs: 40,
  };
  const settlingEvent: RunEvent = { kind: 'settling', ...interim };

  it('sets running.settling without touching events or dropped', () => {
    mockRun();
    const { result } = renderHook(useRun);
    act(() => beginRun(selection, [], plan));
    const started: RunEvent = { kind: 'step-started', step: 1 };
    act(() => sentChannel().onmessage(started));
    const before = running();

    act(() => sentChannel().onmessage(settlingEvent));

    const after = running();
    expect(after).not.toBe(before);
    expect(after.settling).toEqual(interim);
    expect(after.events).toBe(before.events);
    expect(after.events).toEqual([started]);
    expect(after.dropped).toBe(0);
    expect(after.steps).toBe(before.steps);
    expect(result.current).toBe(after);
  });

  it('keeps the dropped count and output window when settling arrives after eviction', () => {
    mockRun();
    beginRun(selection, [], plan);
    const channel = sentChannel();
    for (let index = 0; index < RUN_OUTPUT_LIMIT + 5; index += 1) {
      channel.onmessage({ kind: 'line', step: 1, stream: 'stdout', line: `line ${index}` });
    }
    const before = running();

    channel.onmessage(settlingEvent);

    expect(running().dropped).toBe(5);
    expect(running().events).toBe(before.events);
    expect(running().events.some((event) => event.kind === 'settling')).toBe(false);
  });

  it('replaces the interim figures with each later settling event', () => {
    mockRun();
    beginRun(selection, [], plan);
    const later: Settling = {
      ...interim,
      reconciliation: { ...interim.reconciliation, availAfterBytes: 2024, gainedBytes: 1024 },
    };

    sentChannel().onmessage(settlingEvent);
    sentChannel().onmessage({ kind: 'settling', ...later });

    expect(running().settling).toEqual(later);
  });

  it('ignores a settling event from a superseded attempt', () => {
    mockRun();
    beginRun(selection, [], plan);
    const stale = sentChannel();
    resetRun();
    vi.mocked(invoke).mockClear();
    beginRun(selection, [], plan);
    const active = running();

    act(() => stale.onmessage(settlingEvent));

    expect(getRun()).toBe(active);
    expect(active.settling).toBeNull();
  });

  it('publishes done with the resolved report and no settling data', async () => {
    const pending = mockRun();
    beginRun(selection, [], plan);
    act(() => sentChannel().onmessage(settlingEvent));

    await act(async () => pending[0]?.resolve(report));

    const done = getRun();
    expect(done).toEqual({
      phase: 'done',
      plan,
      startedAt,
      volume: null,
      snapperConfigured: false,
      steps: [{ state: 'finished', outcome: { outcome: 'done' }, deletedBytes: 1024 }, queued[1]],
      events: [],
      dropped: 0,
      report,
    });
    expect('settling' in done).toBe(false);
  });

  it('publishes error with no settling data when start_run rejects', async () => {
    const pending = mockRun();
    beginRun(selection, [], plan);
    act(() => sentChannel().onmessage(settlingEvent));

    await act(async () => pending[0]?.reject('Run failed'));

    const failed = getRun();
    expect(failed).toMatchObject({ phase: 'error', events: [], dropped: 0, message: 'Run failed' });
    expect('settling' in failed).toBe(false);
  });
});

describe('Queued moves after a Run', () => {
  const disk = '/home/ana/vm/disk.qcow2';
  const model = '/home/ana/models/big.gguf';
  const moves = [
    { path: disk, targetDir: '/mnt/archive' },
    { path: model, targetDir: '/mnt/archive/models' },
  ];

  function moveStep(id: number, source: string, targetDir: string): Step {
    const destination = `${targetDir}/${source.slice(source.lastIndexOf('/') + 1)}`;
    return {
      id,
      title: source,
      category: 'large-files',
      itemIds: [id],
      itemPaths: [source],
      display: `cp --no-clobber -- ${source} ${destination}`,
      kind: { kind: 'move', source, destination, argvs: [] },
      needsRoot: false,
      expectedBytes: 4096,
      dependsOn: [],
    };
  }

  const movePlan: Plan = {
    fingerprint,
    steps: [moveStep(1, disk, '/mnt/archive'), moveStep(2, model, '/mnt/archive/models')],
  };

  beforeEach(() => {
    resetMoves();
    for (const move of moves) queueMove(move.path, move.targetDir);
  });

  afterEach(() => resetMoves());

  it('drops the moves whose Step ended done and keeps the rest queued', async () => {
    const pending = mockRun();
    act(() => beginRun([], moves, movePlan));
    expect(getMoves()).toEqual(moves);

    await act(async () =>
      pending[0]?.resolve({
        ...report,
        steps: [
          { step: 1, outcome: { outcome: 'done' }, deletedBytes: 4096 },
          {
            step: 2,
            outcome: {
              outcome: 'move-failed',
              stage: 'verify',
              exitCode: 1,
              signal: null,
              stderrTail: [],
              destination: '/mnt/archive/models/big.gguf',
            },
            deletedBytes: 0,
          },
        ],
      }),
    );

    expect(getRun()).toMatchObject({ phase: 'done' });
    expect(getMoves()).toEqual([{ path: model, targetDir: '/mnt/archive/models' }]);
  });

  it('keeps every move queued when the Run errors', async () => {
    const pending = mockRun();
    act(() => beginRun([], moves, movePlan));

    await act(async () => pending[0]?.reject('the Plan changed since it was reviewed'));

    expect(getRun()).toMatchObject({ phase: 'error' });
    expect(getMoves()).toEqual(moves);
  });

  it('keeps every move queued when a superseded Run later ends done', async () => {
    const pending = mockRun();
    beginRun([], moves, movePlan);
    resetRun();

    await act(async () =>
      pending[0]?.resolve({
        ...report,
        steps: [
          { step: 1, outcome: { outcome: 'done' }, deletedBytes: 4096 },
          { step: 2, outcome: { outcome: 'done' }, deletedBytes: 4096 },
        ],
      }),
    );

    expect(getRun()).toEqual({ phase: 'idle' });
    expect(getMoves()).toEqual(moves);
  });
});

describe('Run Step states', () => {
  it('moves a Step from queued to running to finished', () => {
    mockRun();
    beginRun(selection, [], plan);
    const channel = sentChannel();
    expect(running().steps).toEqual(queued);

    act(() => channel.onmessage({ kind: 'step-started', step: 1 }));
    expect(running().steps).toEqual([{ state: 'running' }, { state: 'queued' }]);

    act(() =>
      channel.onmessage({
        kind: 'step-finished',
        step: 1,
        outcome: { outcome: 'done' },
        deletedBytes: 1024,
      }),
    );
    expect(running().steps).toEqual([
      { state: 'finished', outcome: { outcome: 'done' }, deletedBytes: 1024 },
      { state: 'queued' },
    ]);
  });

  it('finishes a Step that was never spawned straight from queued', () => {
    mockRun();
    beginRun(selection, [], plan);
    const outcome = { outcome: 'not-run', reason: { kind: 'depends-on', step: 1 } } as const;

    act(() =>
      sentChannel().onmessage({ kind: 'step-finished', step: 2, outcome, deletedBytes: 0 }),
    );

    expect(running().steps).toEqual([
      { state: 'queued' },
      { state: 'finished', outcome, deletedBytes: 0 },
    ]);
  });

  it('keeps Step states while more than the window of line events evicts old events', () => {
    mockRun();
    beginRun(selection, [], plan);
    const channel = sentChannel();
    channel.onmessage({ kind: 'step-started', step: 1 });
    channel.onmessage({
      kind: 'step-finished',
      step: 1,
      outcome: { outcome: 'done' },
      deletedBytes: 1024,
    });
    channel.onmessage({ kind: 'step-started', step: 2 });
    const total = RUN_OUTPUT_LIMIT + 50;
    for (let index = 0; index < total; index += 1) {
      channel.onmessage({ kind: 'line', step: 2, stream: 'stdout', line: `line ${index}` });
    }

    const current = running();
    expect(current.events).toHaveLength(RUN_OUTPUT_LIMIT);
    expect(current.events.some((event) => event.kind !== 'line')).toBe(false);
    expect(current.steps).toEqual([
      { state: 'finished', outcome: { outcome: 'done' }, deletedBytes: 1024 },
      { state: 'running' },
    ]);
  });

  it('keeps line events in arrival order', () => {
    mockRun();
    beginRun(selection, [], plan);
    const channel = sentChannel();
    const lines = ['first', 'second', 'third', 'fourth'];
    lines.forEach((line, index) => {
      channel.onmessage({
        kind: 'line',
        step: (index % 2) + 1,
        stream: index % 2 ? 'stderr' : 'stdout',
        line,
      });
    });

    expect(running().events.map((event) => (event.kind === 'line' ? event.line : null))).toEqual(
      lines,
    );
  });

  it('puts events for an unknown Step in the window without touching Step states', () => {
    mockRun();
    beginRun(selection, [], plan);
    const before = running().steps;
    const event: RunEvent = { kind: 'step-started', step: 9 };

    act(() => sentChannel().onmessage(event));

    expect(running().steps).toBe(before);
    expect(running().events).toEqual([event]);
  });

  it('rebuilds Step states from report.steps when the Run ends', async () => {
    const pending = mockRun();
    beginRun(selection, [], plan);
    const channel = sentChannel();
    channel.onmessage({ kind: 'step-started', step: 1 });
    channel.onmessage({
      kind: 'step-finished',
      step: 1,
      outcome: { outcome: 'done' },
      deletedBytes: 1,
    });
    channel.onmessage({ kind: 'step-started', step: 2 });
    const stopped: RunReport = {
      ...report,
      steps: [
        { step: 1, outcome: { outcome: 'done' }, deletedBytes: 1024 },
        { step: 2, outcome: { outcome: 'stopped' }, deletedBytes: 0 },
      ],
    };

    await act(async () => pending[0]?.resolve(stopped));

    const done = getRun();
    expect(done.phase).toBe('done');
    if (done.phase !== 'done') return;
    expect(done.steps).toEqual([
      { state: 'finished', outcome: { outcome: 'done' }, deletedBytes: 1024 },
      { state: 'finished', outcome: { outcome: 'stopped' }, deletedBytes: 0 },
    ]);
  });

  it('keeps the Plan, start time and Step states when start_run rejects', async () => {
    const pending = mockRun();
    beginRun(selection, [], plan);
    sentChannel().onmessage({ kind: 'step-started', step: 1 });
    const steps = running().steps;

    await act(async () => pending[0]?.reject('Run refused'));

    const failed = getRun();
    expect(failed.phase).toBe('error');
    if (failed.phase !== 'error') return;
    expect(failed.plan).toBe(plan);
    expect(failed.startedAt).toBe(startedAt);
    expect(failed.steps).toBe(steps);
    expect(failed.steps).toEqual([{ state: 'running' }, { state: 'queued' }]);
  });

  it('ignores Step events and settlement from a superseded attempt', async () => {
    const pending = mockRun();
    beginRun(selection, [], plan);
    const stale = sentChannel();
    resetRun();
    beginRun(selection, [], plan);
    const active = running();

    act(() => {
      stale.onmessage({ kind: 'step-started', step: 1 });
      stale.onmessage({
        kind: 'step-finished',
        step: 2,
        outcome: { outcome: 'done' },
        deletedBytes: 1024,
      });
    });
    await act(async () => pending[0]?.resolve(report));

    expect(getRun()).toBe(active);
    expect(active.steps).toEqual(queued);
  });
});

describe('Gate waiting', () => {
  const gated: Step = {
    ...step(2, '/var/cache/pacman/pkg'),
    category: 'package-caches',
    display: 'paccache -rk2',
    kind: { kind: 'privileged', op: { op: 'paccache-trim', keep: 2, keepUninstalled: 0 } },
    needsRoot: true,
    dependsOn: [],
  };
  const gatePlan: Plan = { fingerprint, steps: [step(1, '/home/ana/.cache/uv'), gated] };
  const waiting: Extract<RunEvent, { kind: 'gate-waiting' }> = {
    kind: 'gate-waiting',
    step: 2,
    launch: ['/usr/bin/pkexec', '--disable-internal-agent', '/usr/lib/leteo/leteo-helper'],
    commands: [['/usr/bin/paccache', '-rk2']],
    timeoutSecs: 600,
  };

  it('puts the Gate Step in waiting with its launch and commands', () => {
    mockRun();
    beginRun(selection, [], gatePlan);

    act(() => sentChannel().onmessage(waiting));

    expect(running().steps).toEqual([
      { state: 'queued' },
      {
        state: 'waiting',
        launch: ['/usr/bin/pkexec', '--disable-internal-agent', '/usr/lib/leteo/leteo-helper'],
        commands: [['/usr/bin/paccache', '-rk2']],
        timeoutSecs: 600,
      },
    ]);
    expect(running().events).toEqual([waiting]);
  });

  it('moves a waiting Gate to running on step-started, then to finished', () => {
    mockRun();
    beginRun(selection, [], gatePlan);
    const channel = sentChannel();
    act(() => channel.onmessage(waiting));

    act(() => channel.onmessage({ kind: 'step-started', step: 2 }));
    expect(running().steps[1]).toEqual({ state: 'running' });

    act(() =>
      channel.onmessage({
        kind: 'step-finished',
        step: 2,
        outcome: { outcome: 'done' },
        deletedBytes: 1024,
      }),
    );
    expect(running().steps[1]).toEqual({
      state: 'finished',
      outcome: { outcome: 'done' },
      deletedBytes: 1024,
    });
  });

  it('finishes a skipped Gate straight from waiting', () => {
    mockRun();
    beginRun(selection, [], gatePlan);
    const channel = sentChannel();
    const outcome = { outcome: 'gate-skipped', reason: 'by-you' } as const;
    act(() => channel.onmessage(waiting));

    act(() => channel.onmessage({ kind: 'step-finished', step: 2, outcome, deletedBytes: 0 }));

    expect(running().steps[1]).toEqual({ state: 'finished', outcome, deletedBytes: 0 });
  });

  it('does not return a running or finished Step to waiting', () => {
    mockRun();
    beginRun(selection, [], gatePlan);
    const channel = sentChannel();
    act(() => channel.onmessage({ kind: 'step-started', step: 2 }));
    const before = running().steps;

    act(() => channel.onmessage(waiting));

    expect(running().steps).toBe(before);
    expect(running().steps[1]).toEqual({ state: 'running' });
  });

  it('ignores a gate-waiting event from a superseded attempt', () => {
    mockRun();
    beginRun(selection, [], gatePlan);
    const stale = sentChannel();
    resetRun();
    beginRun(selection, [], gatePlan);
    const active = running();

    act(() => stale.onmessage(waiting));

    expect(getRun()).toBe(active);
    expect(active.steps).toEqual(queued);
    expect(active.events).toEqual([]);
  });

  describe('answerGateDecision', () => {
    interface Answer {
      resolve: (accepted: boolean) => void;
      reject: (reason: unknown) => void;
    }

    function mockAnswers(): { runs: Pending[]; answers: Answer[] } {
      const runs = mockRun();
      const startRun = vi.mocked(invoke).getMockImplementation();
      const answers: Answer[] = [];
      vi.mocked(invoke).mockImplementation(async (cmd, args) => {
        if (cmd === 'answer_gate') {
          return new Promise((resolve, reject) => {
            answers.push({ resolve, reject });
          });
        }
        return startRun?.(cmd, args);
      });
      return { runs, answers };
    }

    function waitingRun(): void {
      beginRun(selection, [], gatePlan);
      act(() => sentChannel().onmessage(waiting));
    }

    it('sends the Step and the decision to answer_gate', async () => {
      mockRun();
      waitingRun();

      await act(async () => answerGateDecision(2, 'authenticate'));

      expect(invoke).toHaveBeenCalledWith('answer_gate', { step: 2, decision: 'authenticate' });
    });

    it('goes from idle to pending, then accepted, and publishes to useGateAnswer', async () => {
      const { answers } = mockAnswers();
      const { result } = renderHook(useGateAnswer);
      waitingRun();
      expect(result.current).toEqual({ status: 'idle' });

      act(() => answerGateDecision(2, 'skip'));
      expect(result.current).toEqual({ status: 'pending', step: 2, decision: 'skip' });

      await act(async () => answers[0]?.resolve(true));
      expect(result.current).toEqual({ status: 'accepted', step: 2, decision: 'skip' });
      expect(getGateAnswer()).toBe(result.current);
    });

    it('fails with the rejection message', async () => {
      const { answers } = mockAnswers();
      waitingRun();

      act(() => answerGateDecision(2, 'authenticate'));
      await act(async () => answers[0]?.reject('step 9 is not in this Run'));

      expect(getGateAnswer()).toEqual({
        status: 'failed',
        step: 2,
        decision: 'authenticate',
        message: 'step 9 is not in this Run',
      });
    });

    it('stringifies a non-string rejection', async () => {
      const { answers } = mockAnswers();
      waitingRun();

      act(() => answerGateDecision(2, 'skip'));
      await act(async () => answers[0]?.reject(new Error('ipc closed')));

      expect(getGateAnswer()).toMatchObject({ status: 'failed', message: 'Error: ipc closed' });
    });

    it('fails when the answer is refused', async () => {
      const { answers } = mockAnswers();
      waitingRun();

      act(() => answerGateDecision(2, 'authenticate'));
      await act(async () => answers[0]?.resolve(false));

      expect(getGateAnswer()).toEqual({
        status: 'failed',
        step: 2,
        decision: 'authenticate',
        message: GATE_ANSWER_REFUSED,
      });
    });

    it('ignores a reply that lands after a newer answer', async () => {
      const { answers } = mockAnswers();
      waitingRun();

      act(() => answerGateDecision(2, 'authenticate'));
      act(() => answerGateDecision(2, 'skip'));
      await act(async () => answers[0]?.resolve(false));

      expect(getGateAnswer()).toEqual({ status: 'pending', step: 2, decision: 'skip' });

      await act(async () => answers[1]?.resolve(true));
      expect(getGateAnswer()).toEqual({ status: 'accepted', step: 2, decision: 'skip' });
    });

    it('resets when the next Gate starts waiting', async () => {
      const { answers } = mockAnswers();
      beginRun(selection, [], { ...gatePlan, steps: [...gatePlan.steps, { ...gated, id: 3 }] });
      const channel = sentChannel();
      act(() => channel.onmessage(waiting));
      act(() => answerGateDecision(2, 'skip'));
      await act(async () => answers[0]?.resolve(true));
      expect(getGateAnswer()).toMatchObject({ status: 'accepted', step: 2 });

      act(() => channel.onmessage({ ...waiting, step: 3 }));
      expect(getGateAnswer()).toEqual({ status: 'idle' });
    });

    it('resets when a new Run starts and ignores the earlier reply', async () => {
      const { runs, answers } = mockAnswers();
      waitingRun();
      act(() => answerGateDecision(2, 'skip'));
      await act(async () => runs[0]?.resolve(report));

      act(() => beginRun(selection, [], gatePlan));
      expect(getGateAnswer()).toEqual({ status: 'idle' });

      await act(async () => answers[0]?.reject('no Run is waiting'));
      expect(getGateAnswer()).toEqual({ status: 'idle' });
    });
  });
});

describe("The Run's Volume", () => {
  const volume: Volume = {
    uuid: '0f3c2a1e-7b4d-4e8a-9c21-5d6e7f809a1b',
    fsType: 'btrfs',
    encrypted: false,
    sizeBytes: 500_000_000_000,
    usedBytes: 200_000_000_000,
    availBytes: 275_000_000_000,
    mounts: [{ target: '/', fsroot: '/@', subvolume: '@', options: ['rw'] }],
    containsHome: true,
  };
  const held: ScanReport = {
    volume,
    categories: [],
    denied: [],
    unclaimedBytes: 0,
    durationMs: 1,
    scannedAt: 1_700_000_000,
    snapperConfigured: true,
    pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
  };

  /** Completes a Scan with `report` on top of the current `invoke` mock, so it is held. */
  async function holdReport(report: ScanReport): Promise<void> {
    const prior = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd, args) =>
      cmd === 'start_scan' ? { outcome: 'completed', report } : prior?.(cmd, args),
    );
    act(() => beginScan(report.volume.uuid));
    await vi.waitFor(() => expect(getScan().report).toBe(report));
  }

  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
    });
  });

  it("captures the held report's Volume and snapperConfigured, through to done", async () => {
    const pending = mockRun();
    await holdReport(held);

    act(() => beginRun(selection, [], plan));
    expect(running()).toMatchObject({ volume, snapperConfigured: true });

    act(() => sentChannel().onmessage({ kind: 'step-started', step: 1 }));
    expect(running()).toMatchObject({ volume, snapperConfigured: true });

    await holdReport({ ...held, volume: { ...volume, uuid: 'other', fsType: 'ext4' } });
    act(() => resetScan());
    await act(async () => pending[0]?.resolve(report));

    expect(getRun()).toMatchObject({ phase: 'done', volume, snapperConfigured: true });
  });

  it('keeps them through an error', async () => {
    const pending = mockRun();
    await holdReport(held);

    act(() => beginRun(selection, [], plan));
    await act(async () => pending[0]?.reject('Run failed'));

    expect(getRun()).toMatchObject({ phase: 'error', volume, snapperConfigured: true });
  });

  it('gives null and false when no report is held', () => {
    mockRun();

    act(() => beginRun(selection, [], plan));

    expect(running()).toMatchObject({ volume: null, snapperConfigured: false });
  });
});

describe('Closing the Run', () => {
  const volume: Volume = {
    uuid: '6a1d0c3b-2f4e-4b5a-8c7d-9e0f1a2b3c4d',
    fsType: 'ext4',
    encrypted: false,
    sizeBytes: 500_000_000_000,
    usedBytes: 200_000_000_000,
    availBytes: 275_000_000_000,
    mounts: [{ target: '/', fsroot: '/', subvolume: null, options: ['rw'] }],
    containsHome: true,
  };

  function scanItem(path: string): ScanItem {
    return {
      path,
      category: 'build-artifacts',
      safety: 'regenerates',
      clean: { kind: 'remove-tree', path },
      sizeBytes: 1024,
      staleness: { kind: 'unknown' },
      orphaned: false,
      project: null,
      detector: 'cargo-target',
      label: 'Cargo target',
      recurrenceTip: null,
      note: null,
      unavailable: null,
      preselected: true,
      protected: false,
      sizeComplete: true,
      command: `rm -rf -- ${path}`,
    };
  }

  const uv = scanItem('/home/ana/.cache/uv');
  const target = scanItem('/home/ana/project/target');
  const held: ScanReport = {
    volume,
    categories: [
      {
        id: 'cargo-target',
        category: 'build-artifacts',
        label: 'Cargo target',
        items: [uv, target],
        readings: [],
        totalBytes: 2048,
        error: null,
        denied: null,
      },
    ],
    denied: [],
    unclaimedBytes: 0,
    durationMs: 1,
    scannedAt: 1_700_000_000,
    snapperConfigured: false,
    pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
  };

  /** Completes a Scan with `report` on top of the current `invoke` mock, so it is held. */
  async function holdReport(report: ScanReport): Promise<void> {
    const prior = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd, args) =>
      cmd === 'start_scan' ? { outcome: 'completed', report } : prior?.(cmd, args),
    );
    act(() => beginScan(report.volume.uuid));
    await vi.waitFor(() => expect(getScan().report).toBe(report));
  }

  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
    });
  });

  it('deselects and marks removed only the Items whose Steps ended done', async () => {
    const pending = mockRun();
    await holdReport(held);
    expect([...getSelection()].sort()).toEqual([uv.path, target.path]);

    act(() => beginRun([uv.path, target.path], [], plan));
    await act(async () => pending[0]?.resolve(report));

    expect([...getSelection()]).toEqual([target.path]);
    expect(getRemovedInLastRun()).toEqual({
      volume: volume.uuid,
      keys: new Set([qualifiedKey(uv)]),
    });
  });

  it('marks nothing when the Run errors', async () => {
    const pending = mockRun();
    await holdReport(held);

    act(() => beginRun([uv.path, target.path], [], plan));
    await act(async () => pending[0]?.reject('Run failed'));

    expect([...getSelection()].sort()).toEqual([uv.path, target.path]);
    expect(getRemovedInLastRun()).toBeNull();
  });

  it('marks an Item only when every Step at its path ended done', async () => {
    const pending = mockRun();
    await holdReport(held);
    const twice: Plan = {
      fingerprint,
      steps: [step(1, uv.path), { ...step(2, uv.path), title: 'again' }],
    };

    act(() => beginRun([uv.path], [], twice));
    await act(async () => pending[0]?.resolve(report));

    expect(getSelection().has(uv.path)).toBe(true);
    expect(getRemovedInLastRun()).toEqual({ volume: volume.uuid, keys: new Set() });
  });

  it('never marks the source of a Move Step', async () => {
    const pending = mockRun();
    await holdReport(held);
    const movePlan: Plan = {
      fingerprint,
      steps: [
        {
          ...step(1, uv.path),
          kind: { kind: 'move', source: uv.path, destination: '/mnt/uv', argvs: [] },
        },
      ],
    };

    act(() => beginRun([uv.path], [], movePlan));
    await act(async () => pending[0]?.resolve(report));

    expect(getSelection().has(uv.path)).toBe(true);
  });

  it('ends the marks when the next Scan of that Volume completes', async () => {
    const pending = mockRun();
    await holdReport(held);
    act(() => beginRun([uv.path, target.path], [], plan));
    await act(async () => pending[0]?.resolve(report));

    await holdReport({ ...held, scannedAt: held.scannedAt + 60 });

    expect(getRemovedInLastRun()).toBeNull();
    expect([...getSelection()].sort()).toEqual([uv.path, target.path]);
  });

  it("rescans the Run's Volume once the Run has ended", async () => {
    const pending = mockRun();
    await holdReport(held);
    expect(rescanAfterRun()).toBeNull();

    act(() => beginRun([uv.path], [], plan));
    expect(rescanAfterRun()).toBeNull();
    await act(async () => pending[0]?.resolve(report));
    vi.mocked(invoke).mockClear();

    let started: string | null = null;
    act(() => {
      started = rescanAfterRun();
    });

    expect(started).toBe(volume.uuid);
    expect(invoke).toHaveBeenCalledWith(
      'start_scan',
      expect.objectContaining({ volumeId: volume.uuid }),
    );
  });

  it('starts nothing when the ended Run held no Volume', async () => {
    const pending = mockRun();
    act(() => beginRun(selection, [], plan));
    await act(async () => pending[0]?.reject('Run failed'));
    vi.mocked(invoke).mockClear();

    expect(rescanAfterRun()).toBeNull();
    expect(invoke).not.toHaveBeenCalledWith('start_scan', expect.anything());
  });
});
