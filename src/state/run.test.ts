import { Channel, invoke } from '@tauri-apps/api/core';
import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { RunEvent, RunReport } from '../lib/run';
import { beginRun, getRun, RUN_OUTPUT_LIMIT, resetRun, useRun } from './run';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();
const selection = ['/home/ana/.cache/uv', '/home/ana/project/target'];
const fingerprint = 'a1b2c3d4e5f60718';
const report: RunReport = {
  steps: [{ step: 1, outcome: { outcome: 'done' }, deletedBytes: 1024 }],
  reconciliation: {
    deletedBytes: 1024,
    availBeforeBytes: 1000,
    availAfterBytes: 2024,
    gainedBytes: 1024,
    notYetReturnedBytes: 0,
    measuredAt: 1_790_000_000,
    mayStillBeSettling: false,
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

beforeEach(() => {
  vi.mocked(invoke).mockClear();
});

afterEach(() => {
  act(() => resetRun());
  if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
});

describe('beginRun', () => {
  it('passes the selection and reviewed fingerprint, and publishes running to useRun', () => {
    mockRun();
    const { result } = renderHook(useRun);
    expect(result.current).toEqual({ phase: 'idle' });

    act(() => beginRun(selection, fingerprint));

    expect(invoke).toHaveBeenCalledWith('start_run', {
      selection,
      reviewedFingerprint: fingerprint,
      onEvent: expect.any(Channel),
    });
    expect(result.current).toEqual({ phase: 'running', events: [] });
    expect(getRun()).toBe(result.current);
  });

  it('appends channel events in arrival order, publishing a new snapshot each time', () => {
    mockRun();
    const { result } = renderHook(useRun);
    act(() => beginRun(selection, fingerprint));
    const first: RunEvent = { kind: 'step-started', step: 1 };
    const second: RunEvent = { kind: 'line', step: 1, stream: 'stdout', line: 'done' };
    const before = getRun();

    act(() => sentChannel().onmessage(first));
    const afterFirst = getRun();
    expect(afterFirst).not.toBe(before);
    expect(result.current).toEqual({ phase: 'running', events: [first] });

    act(() => sentChannel().onmessage(second));
    expect(getRun()).not.toBe(afterFirst);
    expect(result.current).toEqual({ phase: 'running', events: [first, second] });
  });

  it('publishes done with the report and events when start_run resolves', async () => {
    const pending = mockRun();
    const { result } = renderHook(useRun);
    act(() => beginRun(selection, fingerprint));
    const event: RunEvent = { kind: 'step-started', step: 1 };
    act(() => sentChannel().onmessage(event));

    await act(async () => pending[0]?.resolve(report));

    expect(result.current).toEqual({ phase: 'done', events: [event], report });
  });

  it('retains only recent events across many Steps without losing the final report', async () => {
    const pending = mockRun();
    beginRun(selection, fingerprint);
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

  it('keeps an error message after earlier output is evicted', async () => {
    const pending = mockRun();
    beginRun(selection, fingerprint);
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
    act(() => beginRun(selection, fingerprint));
    const event: RunEvent = { kind: 'step-started', step: 1 };
    act(() => sentChannel().onmessage(event));

    await act(async () => pending[0]?.reject('the Plan changed since it was reviewed'));

    expect(getRun()).toEqual({
      phase: 'error',
      events: [event],
      message: 'the Plan changed since it was reviewed',
    });
  });

  it('stringifies a non-string rejection', async () => {
    const pending = mockRun();
    beginRun(selection, fingerprint);
    await act(async () => pending[0]?.reject(new Error('busy')));
    expect(getRun()).toEqual({ phase: 'error', events: [], message: 'Error: busy' });
  });

  it('drops events and settlement from an attempt superseded by resetRun', async () => {
    const pending = mockRun();
    beginRun(selection, fingerprint);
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
    beginRun(selection, fingerprint);
    const stale = sentChannel();
    resetRun();

    beginRun(['/new/item'], 'fedcba9876543210');
    const active = getRun();
    act(() => stale.onmessage({ kind: 'step-started', step: 1 }));
    await act(async () => pending[0]?.reject('old Run failed'));

    expect(getRun()).toBe(active);
    expect(getRun()).toEqual({ phase: 'running', events: [] });
    expect(runCalls()).toBe(2);

    await act(async () => pending[1]?.resolve(report));
    expect(getRun()).toEqual({ phase: 'done', events: [], report });
  });

  it('does not start a second Run while running', () => {
    mockRun();
    beginRun(selection, fingerprint);
    const running = getRun();

    beginRun(['/different'], 'different-fingerprint');

    expect(runCalls()).toBe(1);
    expect(getRun()).toBe(running);
  });
});
