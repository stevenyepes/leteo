import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { formatBytes } from '../lib/format';
import type { Plan, RunEvent, RunReport, Step, StepOutcome } from '../lib/run';
import { beginRun, RUN_OUTPUT_LIMIT, resetRun } from '../state/run';
import { RUN_ANNOUNCE_INTERVAL_MS } from '../state/runSteps';
import { RunView } from './RunView';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();
const selection = ['/home/ana/project/target'];

const planFixture: Plan = {
  fingerprint: 'a1b2c3d4e5f60718',
  steps: [
    {
      id: 1,
      title: 'Build output',
      category: 'build-artifacts',
      itemIds: [1],
      itemPaths: ['/home/ana/project/target'],
      display: 'rm -rf -- /home/ana/project/target',
      kind: { kind: 'user-command', argv: ['rm', '-rf', '--', '/home/ana/project/target'] },
      needsRoot: false,
      expectedBytes: 40_000_000,
      dependsOn: [],
    },
  ],
};

function report(mayStillBeSettling = false): RunReport {
  return {
    steps: [{ step: 1, outcome: { outcome: 'done' }, deletedBytes: 40_000_000 }],
    reconciliation: {
      deletedBytes: 40_000_000,
      availBeforeBytes: 100_000_000,
      availAfterBytes: 140_000_000,
      gainedBytes: 40_000_000,
      notYetReturnedBytes: 0,
      measuredAt: 0,
      mayStillBeSettling,
    },
  };
}

interface Deferred<T> {
  resolve: (value: T) => void;
  reject: (reason: unknown) => void;
}

let sendEvent: (event: RunEvent) => void = () => {};

/** Holds `start_run` open and answers `stop_run` with `stop`. */
function mockRun(stop: () => Promise<boolean>): Deferred<RunReport>[] {
  const pending: Deferred<RunReport>[] = [];
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'start_run') {
      sendEvent = (args as { onEvent: { onmessage: (event: RunEvent) => void } }).onEvent.onmessage;
      return new Promise((resolve, reject) => {
        pending.push({ resolve, reject });
      });
    }
    if (cmd === 'stop_run') return stop();
    return defaultInvoke?.(cmd, args);
  });
  return pending;
}

function stopCalls(): number {
  return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'stop_run').length;
}

function startRun(
  stop: () => Promise<boolean> = async () => true,
  plan: Plan = planFixture,
): Deferred<RunReport> {
  const pending = mockRun(stop);
  act(() => beginRun(selection, plan));
  render(<RunView />);
  const run = pending[0];
  if (!run) throw new Error('start_run was not called');
  return run;
}

beforeEach(() => {
  vi.mocked(invoke).mockClear();
});

afterEach(() => {
  act(() => resetRun());
  if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
});

describe('RunView header', () => {
  it('titles the screen and focuses the Running pill on mount', () => {
    startRun();

    expect(screen.getByRole('heading', { name: 'Cleaning run' })).toBeInTheDocument();
    const pill = screen.getByRole('status');
    expect(pill).toHaveTextContent('Running');
    expect(pill).toHaveClass('run-view__status');
    expect(pill).toHaveFocus();
  });

  it('shows a ruby Stop run while running that calls stop_run once', async () => {
    startRun();

    const stop = screen.getByRole('button', { name: 'Stop run' });
    expect(stop).toHaveClass('button', 'button--danger');
    await act(async () => fireEvent.click(stop));

    expect(stopCalls()).toBe(1);
    expect(
      screen.getByText('Stop requested. Waiting for the current Step to finish.'),
    ).toBeInTheDocument();
  });

  it('disables Stop run while the stop request is pending', async () => {
    let answer: (accepted: boolean) => void = () => {};
    startRun(() => new Promise((resolve) => (answer = resolve)));

    fireEvent.click(screen.getByRole('button', { name: 'Stop run' }));
    expect(screen.getByRole('button', { name: 'Stop run' })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: 'Stop run' }));
    expect(stopCalls()).toBe(1);

    await act(async () => answer(true));
    expect(screen.getByRole('button', { name: 'Stop run' })).toBeEnabled();
  });

  it('says so when there is no running Run to stop', async () => {
    startRun(async () => false);

    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Stop run' })));

    expect(screen.getByText('There is no running Run to stop.')).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('raises an alert when stop_run fails', async () => {
    startRun(async () => {
      throw 'helper unreachable';
    });

    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Stop run' })));

    expect(screen.getByRole('alert')).toHaveTextContent('Stop failed: helper unreachable');
  });

  it.each([
    ['resolves', (run: Deferred<RunReport>) => run.resolve(report())],
    ['rejects', (run: Deferred<RunReport>) => run.reject('helper unreachable')],
  ])('clears the stop message once start_run %s', async (_, settle) => {
    const run = startRun();
    const message = 'Stop requested. Waiting for the current Step to finish.';

    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Stop run' })));
    expect(screen.getByText(message)).toBeInTheDocument();

    await act(async () => settle(run));

    expect(screen.queryByText(message)).not.toBeInTheDocument();
  });

  it('removes Stop run once start_run resolves', async () => {
    const run = startRun();

    await act(async () => run.resolve(report()));

    expect(screen.queryByRole('button', { name: 'Stop run' })).not.toBeInTheDocument();
    expect(screen.getByText('Finished', { selector: '.run-view__status' })).toBeInTheDocument();
  });

  it('reads Settling when the finished Run may still be settling', async () => {
    const run = startRun();

    await act(async () => run.resolve(report(true)));

    expect(screen.getByText('Settling', { selector: '.run-view__status' })).toBeInTheDocument();
  });

  it('reads Failed, not Settling, when a Step failed on a Run that may still be settling', async () => {
    const run = startRun();

    await act(async () =>
      run.resolve({
        ...report(true),
        steps: [
          {
            step: 1,
            outcome: { outcome: 'failed', exitCode: 1, signal: null, stderrTail: [] },
            deletedBytes: 0,
          },
        ],
      }),
    );

    expect(screen.getByText('Failed', { selector: '.run-view__status' })).toBeInTheDocument();
    expect(screen.queryByText('Settling', { selector: '.run-view__status' })).toBeNull();
    const region = screen.getByRole('region', { name: 'Reconciliation' });
    expect(within(region).getByText(/may still be settling/)).toBeInTheDocument();
  });

  it('keeps Stop run reachable by keyboard', () => {
    startRun();

    const stop = screen.getByRole('button', { name: 'Stop run' });
    expect(stop.tabIndex).toBeGreaterThanOrEqual(0);
    expect(stop.closest('[inert], [disabled], [aria-disabled="true"]')).toBeNull();
    stop.focus();
    expect(document.activeElement).toBe(stop);
  });
});

function userStep(id: number, title: string, path: string): Step {
  return {
    id,
    title,
    category: 'build-artifacts',
    itemIds: [id],
    itemPaths: [path],
    display: `rm -rf -- ${path}`,
    kind: { kind: 'user-command', argv: ['rm', '-rf', '--', path] },
    needsRoot: false,
    expectedBytes: id * 1_000_000,
    dependsOn: [],
  };
}

const statesPlan: Plan = {
  fingerprint: 'a1b2c3d4e5f60718',
  steps: [
    userStep(1, 'Build output', '/home/ana/project/target'),
    userStep(2, 'Old logs', '/home/ana/logs'),
    userStep(3, 'Node modules', '/home/ana/web/node_modules'),
    userStep(4, 'Cargo target', '/home/ana/crate/target'),
    userStep(5, 'Docs cache', '/home/ana/docs/.cache'),
    { ...userStep(6, 'Thumbnails', '/home/ana/.cache/thumbnails'), dependsOn: [2] },
    userStep(7, 'Pip cache', '/home/ana/.cache/pip'),
    {
      id: 8,
      title: 'Pacman cache',
      category: 'package-caches',
      itemIds: [8],
      itemPaths: ['/var/cache/pacman/pkg'],
      display: 'paccache -rk2 -ruk1',
      kind: { kind: 'privileged', op: { op: 'paccache-trim', keep: 2, keepUninstalled: 1 } },
      needsRoot: true,
      expectedBytes: 8_000_000,
      dependsOn: [],
    },
  ],
};

function stepRows(): HTMLElement[] {
  return within(screen.getByRole('list', { name: 'Steps' })).getAllByRole('listitem');
}

function stepRow(id: number): HTMLElement {
  const row = stepRows()[id - 1];
  if (!row) throw new Error(`no row for Step ${id}`);
  return row;
}

function badge(id: number): string | null | undefined {
  return stepRow(id).querySelector('.run-step__badge')?.textContent;
}

function finish(step: number, outcome: StepOutcome, deletedBytes = 0): void {
  act(() => sendEvent({ kind: 'step-finished', step, outcome, deletedBytes }));
}

function finalReport(results: RunReport['steps']): RunReport {
  return { ...report(), steps: results };
}

describe('RunView Step list', () => {
  it('lists every Step in Plan order with its exact command before any event', () => {
    startRun(undefined, statesPlan);

    const rows = stepRows();
    expect(rows).toHaveLength(statesPlan.steps.length);
    statesPlan.steps.forEach((step, index) => {
      const row = rows[index];
      if (!row) throw new Error(`no row ${index}`);
      expect(row).toHaveTextContent(step.title);
      expect(row.querySelector('code')?.textContent).toBe(step.display);
      expect(row).toHaveTextContent(formatBytes(step.expectedBytes));
      expect(badge(step.id)).toBe(step.needsRoot ? 'Not available yet' : 'Queued');
    });
    expect(screen.queryByRole('button', { name: /authenticate|skip/i })).not.toBeInTheDocument();
    expect(screen.queryByText(/waiting on you|root will run/i)).not.toBeInTheDocument();
  });

  it('moves Steps through every state from Channel events', () => {
    startRun(undefined, statesPlan);
    const labels = new Set<string>();
    const record = (id: number) => {
      const label = badge(id);
      if (label) labels.add(label);
      return label;
    };

    expect(record(1)).toBe('Queued');
    act(() => sendEvent({ kind: 'step-started', step: 1 }));
    expect(record(1)).toBe('Running');
    expect(stepRow(1)).toHaveClass('run-step--running', 'run-step--tone-live');
    finish(1, { outcome: 'done' }, 1_000_000);
    expect(record(1)).toBe('Done');

    act(() => sendEvent({ kind: 'step-started', step: 2 }));
    finish(2, { outcome: 'failed', exitCode: 1, signal: null, stderrTail: ['denied'] });
    expect(record(2)).toBe('Failed');
    finish(3, { outcome: 'skipped', preflight: { kind: 'missing', path: '/home/ana/web' } });
    expect(record(3)).toBe('Skipped');
    finish(5, { outcome: 'in-use', pid: 42, comm: 'vim', cwd: '/home/ana/docs/.cache' });
    expect(record(5)).toBe('In use');
    finish(6, { outcome: 'not-run', reason: { kind: 'depends-on', step: 2 } });
    expect(record(6)).toBe('Not run');
    act(() => sendEvent({ kind: 'step-started', step: 7 }));
    finish(7, { outcome: 'stopped' });
    expect(record(7)).toBe('Stopped');
    expect(record(8)).toBe('Not available yet');
    finish(8, { outcome: 'not-run', reason: { kind: 'gate-not-available-yet' } });
    expect(record(8)).toBe('Not available yet');

    expect([...labels].sort()).toEqual(
      [
        'Done',
        'Failed',
        'In use',
        'Not available yet',
        'Not run',
        'Queued',
        'Running',
        'Skipped',
        'Stopped',
      ].sort(),
    );
  });

  it('tells a skipped Step from a failed one by label, class and glyph', () => {
    startRun(undefined, statesPlan);

    finish(2, { outcome: 'failed', exitCode: 1, signal: null, stderrTail: [] });
    // A symlink preflight maps to the error tone in review; a skipped row stays inert.
    finish(4, {
      outcome: 'skipped',
      preflight: { kind: 'symlink', path: '/home/ana/crate/target' },
    });

    const failed = stepRow(2);
    const skipped = stepRow(4);
    expect(badge(2)).toBe('Failed');
    expect(badge(4)).toBe('Skipped');
    expect(failed).toHaveClass('run-step--failed', 'run-step--tone-error');
    expect(skipped).toHaveClass('run-step--skipped', 'run-step--tone-inert');
    expect(skipped).not.toHaveClass('run-step--tone-error');
    const failedDisc = failed.querySelector('.run-step__disc');
    const skippedDisc = skipped.querySelector('.run-step__disc');
    expect(failedDisc).toHaveClass('run-step__disc--cross');
    expect(skippedDisc).toHaveClass('run-step__disc--skip');
    expect(skippedDisc?.innerHTML).not.toBe(failedDisc?.innerHTML);
  });

  it('keeps a finished Step at Done after more than 200 later output lines', () => {
    startRun(undefined, statesPlan);

    act(() => sendEvent({ kind: 'step-started', step: 1 }));
    finish(1, { outcome: 'done' }, 1_000_000);
    act(() => {
      sendEvent({ kind: 'step-started', step: 2 });
      for (let index = 0; index < 250; index += 1) {
        sendEvent({ kind: 'line', step: 2, stream: 'stdout', line: `removed ${index}` });
      }
    });

    expect(badge(1)).toBe('Done');
    expect(stepRow(1)).toHaveTextContent(formatBytes(1_000_000));
    expect(badge(2)).toBe('Running');
  });

  it('lets the keyboard reach every Step row, named by number, title and state', () => {
    startRun(undefined, statesPlan);
    finish(2, { outcome: 'failed', exitCode: 1, signal: null, stderrTail: [] });

    for (const step of statesPlan.steps) {
      const row = stepRow(step.id);
      const label = badge(step.id) ?? '';
      expect(row.tabIndex).toBeGreaterThanOrEqual(0);
      expect(row.closest('[inert], [disabled], [aria-disabled="true"]')).toBeNull();
      row.focus();
      expect(document.activeElement).toBe(row);
      expect(row).toHaveAccessibleName(new RegExp(`Step ${step.id}\\b.*${step.title}.*${label}`));
    }
  });

  it('reads Finished after every Step ends done', async () => {
    const run = startRun();

    act(() => sendEvent({ kind: 'step-started', step: 1 }));
    finish(1, { outcome: 'done' }, 40_000_000);
    await act(async () => run.resolve(report()));

    expect(screen.getByText('Finished', { selector: '.run-view__status' })).toBeInTheDocument();
    expect(badge(1)).toBe('Done');
    expect(stepRow(1)).toHaveTextContent(formatBytes(40_000_000));
  });

  it('reads Stopped when the running Step is stopped and the rest never run', async () => {
    const plan: Plan = { ...statesPlan, steps: statesPlan.steps.slice(0, 2) };
    const run = startRun(undefined, plan);

    act(() => sendEvent({ kind: 'step-started', step: 1 }));
    finish(1, { outcome: 'stopped' });
    finish(2, { outcome: 'not-run', reason: { kind: 'stopped' } });
    await act(async () =>
      run.resolve(
        finalReport([
          { step: 1, outcome: { outcome: 'stopped' }, deletedBytes: 0 },
          {
            step: 2,
            outcome: { outcome: 'not-run', reason: { kind: 'stopped' } },
            deletedBytes: 0,
          },
        ]),
      ),
    );

    expect(screen.getByText('Stopped', { selector: '.run-view__status' })).toBeInTheDocument();
    expect(badge(1)).toBe('Stopped');
    expect(stepRow(1)).toHaveClass('run-step--stopped');
    expect(badge(2)).toBe('Not run');
    expect(stepRow(2)).toHaveTextContent('Run stopped');
  });

  it('reads Not run, with no size, for every Step of a Run that failed to start', async () => {
    const run = startRun(undefined, statesPlan);

    await act(async () => run.reject('the reviewed Plan no longer matches'));

    expect(screen.getByRole('alert')).toHaveTextContent('Run failed');
    for (const step of statesPlan.steps) {
      const row = stepRow(step.id);
      if (step.needsRoot) {
        expect(badge(step.id)).toBe('Not available yet');
        continue;
      }
      expect(badge(step.id)).toBe('Not run');
      expect(row).toHaveClass('run-step--not-run', 'run-step--tone-inert');
      expect(row.querySelector('.run-step__disc')).toHaveClass('run-step__disc--dash');
      expect(row).toHaveTextContent('Run ended before this Step');
      expect(row.querySelector('.run-step__size')?.textContent).toBe('');
    }
    expect(
      stepRows().map((row) => row.querySelector('.run-step__badge')?.textContent),
    ).not.toContain('Queued');
  });
});

describe('RunView failed and in-use details', () => {
  it('shows a failed Step’s exit code and every stderr line in a pre', () => {
    startRun(undefined, statesPlan);

    finish(2, {
      outcome: 'failed',
      exitCode: 1,
      signal: null,
      stderrTail: ['rm: cannot remove ‘a’: Permission denied', 'rm: cannot remove ‘b’: Busy'],
    });

    const row = stepRow(2);
    expect(row).toHaveTextContent('exit 1');
    const pre = row.querySelector('pre');
    expect(pre).not.toBeNull();
    expect(pre?.textContent?.split('\n')).toEqual([
      'rm: cannot remove ‘a’: Permission denied',
      'rm: cannot remove ‘b’: Busy',
    ]);
  });

  it('shows the signal when a failed Step has no exit code', () => {
    startRun(undefined, statesPlan);

    finish(2, { outcome: 'failed', exitCode: null, signal: 9, stderrTail: ['killed'] });

    const row = stepRow(2);
    expect(row).toHaveTextContent('signal 9');
    expect(row).not.toHaveTextContent('exit');
    expect(row.querySelector('pre')).toHaveTextContent('killed');
  });

  it('shows the holding process of an in-use Step with no Skip', () => {
    startRun(undefined, statesPlan);

    finish(5, { outcome: 'in-use', pid: 48211, comm: 'cargo', cwd: '/home/ana/docs/.cache/x' });

    const row = stepRow(5);
    expect(row).toHaveTextContent('cargo');
    expect(row).toHaveTextContent('PID 48211');
    expect(row).toHaveTextContent('/home/ana/docs/.cache/x');
    expect(within(row).queryByRole('button', { name: /skip/i })).not.toBeInTheDocument();
  });

  it('describes a failed Step row by its command, exit code and stderr tail', () => {
    startRun(undefined, statesPlan);

    finish(2, {
      outcome: 'failed',
      exitCode: 1,
      signal: null,
      stderrTail: ['rm: cannot remove ‘a’: Permission denied', 'rm: cannot remove ‘b’: Busy'],
    });

    const row = stepRow(2);
    expect(row).toHaveAccessibleName('Step 2: Old logs, Failed');
    expect(row).toHaveAccessibleDescription(/rm -rf -- \/home\/ana\/logs/);
    expect(row).toHaveAccessibleDescription(/exit 1/);
    expect(row).toHaveAccessibleDescription(/rm: cannot remove ‘a’: Permission denied/);
    expect(row).toHaveAccessibleDescription(/rm: cannot remove ‘b’: Busy/);
  });

  it('describes an in-use Step row by the holding process, not the Retry hint', () => {
    const pending = mockRun(async () => true);
    act(() => beginRun(selection, statesPlan));
    render(<RunView onRetry={() => {}} />);
    expect(pending).toHaveLength(1);

    finish(5, { outcome: 'in-use', pid: 48211, comm: 'cargo', cwd: '/home/ana/docs/.cache/x' });

    const row = stepRow(5);
    expect(row).toHaveAccessibleDescription(/cargo \(PID 48211\)/);
    expect(row).not.toHaveAccessibleDescription(/Retry is available/);
  });

  it('describes a queued Step row by its command alone, pointing at no missing element', () => {
    startRun(undefined, statesPlan);

    for (const row of stepRows()) {
      const ids = row.getAttribute('aria-describedby')?.split(' ') ?? [];
      expect(ids.length).toBeGreaterThan(0);
      for (const id of ids) expect(document.getElementById(id)).not.toBeNull();
    }
    expect(stepRow(1)).toHaveAccessibleDescription('rm -rf -- /home/ana/project/target');
  });

  it('disables Retry with a reason while the Run is running', () => {
    const onRetry = vi.fn<(paths: readonly string[]) => void>();
    const pending = mockRun(async () => true);
    act(() => beginRun(selection, statesPlan));
    render(<RunView onRetry={onRetry} />);
    expect(pending).toHaveLength(1);

    finish(5, { outcome: 'in-use', pid: 42, comm: 'vim', cwd: '/home/ana/docs/.cache' });

    const retry = within(stepRow(5)).getByRole('button', { name: 'Retry' });
    expect(retry).toBeDisabled();
    expect(retry).toHaveAccessibleDescription('Retry is available once the Run has ended.');
    fireEvent.click(retry);
    expect(onRetry).not.toHaveBeenCalled();
  });

  it('calls onRetry once with the Step’s paths after the Run ends, starting nothing', async () => {
    const onRetry = vi.fn<(paths: readonly string[]) => void>();
    const plan: Plan = {
      ...statesPlan,
      steps: [
        statesPlan.steps[0] as Step,
        {
          ...userStep(2, 'Docs cache', '/home/ana/docs/.cache'),
          itemIds: [2, 3],
          itemPaths: ['/home/ana/docs/.cache', '/home/ana/docs/.tmp'],
        },
      ],
    };
    const pending = mockRun(async () => true);
    act(() => beginRun(selection, plan));
    render(<RunView onRetry={onRetry} />);
    const run = pending[0];
    if (!run) throw new Error('start_run was not called');

    const inUse: StepOutcome = {
      outcome: 'in-use',
      pid: 42,
      comm: 'vim',
      cwd: '/home/ana/docs/.cache',
    };
    finish(1, { outcome: 'done' }, 1_000_000);
    finish(2, inUse);
    await act(async () =>
      run.resolve(
        finalReport([
          { step: 1, outcome: { outcome: 'done' }, deletedBytes: 1_000_000 },
          { step: 2, outcome: inUse, deletedBytes: 0 },
        ]),
      ),
    );
    vi.mocked(invoke).mockClear();

    const retry = within(stepRow(2)).getByRole('button', { name: 'Retry' });
    expect(retry).toBeEnabled();
    expect(screen.queryByText('Retry is available once the Run has ended.')).toBeNull();
    fireEvent.click(retry);

    expect(onRetry).toHaveBeenCalledTimes(1);
    expect(onRetry).toHaveBeenCalledWith(['/home/ana/docs/.cache', '/home/ana/docs/.tmp']);
    expect(within(stepRow(1)).queryByRole('button', { name: 'Retry' })).toBeNull();
    const commands = vi.mocked(invoke).mock.calls.map(([cmd]) => cmd);
    expect(commands).not.toContain('build_plan');
    expect(commands).not.toContain('start_run');
  });
});

function reconciled(reconciliation: Partial<RunReport['reconciliation']>): RunReport {
  const base = report();
  return { ...base, reconciliation: { ...base.reconciliation, ...reconciliation } };
}

function figure(label: string): string | null | undefined {
  const region = screen.getByRole('region', { name: 'Reconciliation' });
  return within(region).getByText(label, { selector: 'dt' }).parentElement?.querySelector('dd')
    ?.textContent;
}

describe('RunView Reconciliation', () => {
  it('says the result arrives when the Run ends while it is running', () => {
    startRun();

    const region = screen.getByRole('region', { name: 'Reconciliation' });
    expect(region).toHaveTextContent(/when the Run ends/);
    expect(within(region).queryByRole('img')).toBeNull();
  });

  it('shows the three figures and one bar naming all of them once the Run ends', async () => {
    const run = startRun();

    await act(async () =>
      run.resolve(
        reconciled({
          deletedBytes: 40_000_000,
          gainedBytes: 10_000_000,
          notYetReturnedBytes: 30_000_000,
        }),
      ),
    );

    expect(figure('Deleted')).toBe(formatBytes(40_000_000));
    expect(figure('Free space gained')).toBe(`+${formatBytes(10_000_000)}`);
    expect(figure('Not yet returned')).toBe(formatBytes(30_000_000));
    const region = screen.getByRole('region', { name: 'Reconciliation' });
    expect(region).not.toHaveTextContent(/when the Run ends/);
    const bars = within(region).getAllByRole('img');
    expect(bars).toHaveLength(1);
    const label = bars[0]?.getAttribute('aria-label');
    expect(label).toContain(formatBytes(40_000_000));
    expect(label).toContain(`+${formatBytes(10_000_000)}`);
    expect(label).toContain(formatBytes(30_000_000));
    const shares = Array.from(bars[0]?.children ?? []).map((segment) =>
      (segment as HTMLElement).style.getPropertyValue('--share'),
    );
    expect(shares).toEqual(['0.25', '0.75']);
    expect(bars[0]?.hasAttribute('style')).toBe(false);
  });

  it('reads not measured for null readings, never 0 B', async () => {
    const run = startRun();

    await act(async () =>
      run.resolve(
        reconciled({
          availBeforeBytes: null,
          availAfterBytes: null,
          gainedBytes: null,
          notYetReturnedBytes: null,
        }),
      ),
    );

    expect(figure('Free space gained')).toBe('not measured');
    expect(figure('Not yet returned')).toBe('not measured');
    const region = screen.getByRole('region', { name: 'Reconciliation' });
    const label = within(region).getByRole('img').getAttribute('aria-label') ?? '';
    expect(label).toMatch(/free space gained not measured.*not yet returned not measured/);
    expect(label).not.toContain('0 B');
    expect(region).not.toHaveTextContent('0 B');
  });

  it('shows a negative gain with a minus, unclamped', async () => {
    const run = startRun();

    await act(async () =>
      run.resolve(reconciled({ gainedBytes: -5_000_000, notYetReturnedBytes: 45_000_000 })),
    );

    expect(figure('Free space gained')).toBe(`−${formatBytes(5_000_000)}`);
    expect(
      screen.getByRole('img', { name: /free space gained −/ }).getAttribute('aria-label'),
    ).toContain(`−${formatBytes(5_000_000)}`);
  });

  it('says the space may still be settling only when flagged', async () => {
    const run = startRun();
    await act(async () => run.resolve(report(true)));
    const region = screen.getByRole('region', { name: 'Reconciliation' });
    expect(within(region).getByText(/may still be settling/)).toBeInTheDocument();

    act(() => resetRun());
    const next = startRun();
    await act(async () => next.resolve(report(false)));
    for (const panel of screen.getAllByRole('region', { name: 'Reconciliation' })) {
      expect(within(panel).queryByText(/may still be settling/)).toBeNull();
    }
  });
});

function outputWell(): HTMLElement {
  return screen.getByRole('region', { name: 'Output' });
}

function outputLines(): (string | null)[] {
  return Array.from(outputWell().querySelectorAll('.run-output__line'), (line) => line.textContent);
}

function announcer(): HTMLElement {
  const element = document.querySelector<HTMLElement>('[aria-live="polite"]');
  if (!element) throw new Error('no polite announcer');
  return element;
}

const LINE_HEIGHT = 20;

/** Lays out the well's lines `LINE_HEIGHT` apart and stubs its scroll box; returns scrollTop. */
function stubWellLayout(well: HTMLElement): { get: () => number; set: (value: number) => void } {
  const lineIndex = (element: HTMLElement) =>
    element.classList.contains('run-output__line') && element.parentElement === well
      ? Array.prototype.indexOf.call(well.children, element)
      : -1;
  vi.spyOn(HTMLElement.prototype, 'offsetTop', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return Math.max(lineIndex(this), 0) * LINE_HEIGHT;
  });
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return lineIndex(this) >= 0 ? LINE_HEIGHT : 0;
  });
  let scrollTop = 0;
  Object.defineProperty(well, 'clientHeight', { configurable: true, get: () => 100 });
  Object.defineProperty(well, 'scrollHeight', {
    configurable: true,
    get: () => well.children.length * LINE_HEIGHT,
  });
  Object.defineProperty(well, 'scrollTop', {
    configurable: true,
    get: () => scrollTop,
    set: (value: number) => {
      scrollTop = value;
    },
  });
  return {
    get: () => scrollTop,
    set: (value) => {
      scrollTop = value;
    },
  };
}

function sendLines(from: number, count: number): void {
  for (let index = from; index < from + count; index += 1) {
    act(() => sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: `line ${index}` }));
  }
}

describe('RunView output well', () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('shows the window hint only once an event has been evicted', () => {
    startRun();
    const hint = `Showing the latest ${RUN_OUTPUT_LIMIT} Step output events.`;

    act(() => {
      for (let index = 0; index < RUN_OUTPUT_LIMIT; index += 1) {
        sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: `line ${index}` });
      }
    });
    expect(outputLines()).toHaveLength(RUN_OUTPUT_LIMIT);
    expect(screen.queryByText(hint)).not.toBeInTheDocument();

    act(() => sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: 'one more' }));
    expect(screen.getByText(hint)).toBeInTheDocument();
  });

  it('holds the reader’s line in place while the full window evicts above it', () => {
    startRun();
    const well = outputWell();
    const scroll = stubWellLayout(well);
    sendLines(0, RUN_OUTPUT_LIMIT + 10);
    expect(scroll.get()).toBe(RUN_OUTPUT_LIMIT * LINE_HEIGHT);

    // Line 60 of the window is `line 70`; the reader scrolls up to it.
    scroll.set(60 * LINE_HEIGHT);
    fireEvent.scroll(well);
    const reading = well.children[60];
    expect(reading).toHaveTextContent('line 70');

    sendLines(RUN_OUTPUT_LIMIT + 10, 10);

    expect(well.children[50]).toBe(reading);
    expect(reading).toHaveTextContent('line 70');
    expect(scroll.get()).toBe(50 * LINE_HEIGHT);
    expect(outputLines()[0]).toBe('line 20');

    // When the reader's line itself is evicted, the well pins to its top.
    scroll.set(LINE_HEIGHT / 2);
    fireEvent.scroll(well);
    sendLines(RUN_OUTPUT_LIMIT + 20, 1);
    expect(scroll.get()).toBe(0);

    // Back at the bottom, the well follows new lines again.
    scroll.set(well.scrollHeight - well.clientHeight);
    fireEvent.scroll(well);
    sendLines(RUN_OUTPUT_LIMIT + 21, 3);
    expect(scroll.get()).toBe(well.scrollHeight);
  });

  it('streams one Step’s lines under its $ command, in the order sent', () => {
    startRun();

    act(() => {
      sendEvent({ kind: 'step-started', step: 1 });
      sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: 'removed a' });
      sendEvent({ kind: 'line', step: 1, stream: 'stderr', line: 'warning: b' });
      sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: 'removed c' });
    });

    expect(outputLines()).toEqual([
      '$ rm -rf -- /home/ana/project/target',
      'removed a',
      'stderr: warning: b',
      'removed c',
    ]);
    const stderr = within(outputWell()).getByText('stderr:', { exact: false });
    expect(stderr).toHaveClass('visually-hidden');
  });

  it('opens each Step’s output with its own $ line across several Steps', () => {
    startRun(undefined, statesPlan);

    act(() => {
      sendEvent({ kind: 'step-started', step: 1 });
      sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: 'one' });
      sendEvent({ kind: 'step-finished', step: 1, outcome: { outcome: 'done' }, deletedBytes: 1 });
      sendEvent({ kind: 'step-started', step: 2 });
      sendEvent({ kind: 'line', step: 2, stream: 'stdout', line: 'two' });
      sendEvent({ kind: 'line', step: 2, stream: 'stdout', line: 'three' });
    });

    expect(outputLines()).toEqual([
      '$ rm -rf -- /home/ana/project/target',
      'one',
      '$ rm -rf -- /home/ana/logs',
      'two',
      'three',
    ]);
  });

  it('notes how many lines a Step omitted', () => {
    startRun();

    act(() => {
      sendEvent({ kind: 'step-started', step: 1 });
      sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: 'first' });
      sendEvent({ kind: 'lines-omitted', step: 1, count: 37 });
      sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: 'last' });
    });

    expect(outputLines()).toEqual([
      '$ rm -rf -- /home/ana/project/target',
      'first',
      '37 output lines omitted',
      'last',
    ]);
    expect(within(outputWell()).getByText('37 output lines omitted')).toHaveClass(
      'run-output__note',
    );
  });

  it('draws a cyan mono well that is focusable and not itself a live region', () => {
    startRun();

    const well = outputWell();
    expect(well).toHaveClass('mono', 'run-output--live');
    expect(well).not.toHaveAttribute('aria-live');
    expect(well.querySelector('[aria-live]')).toBeNull();
    expect(well.tabIndex).toBe(0);
    expect(announcer()).toHaveClass('visually-hidden');
    expect(well.contains(announcer())).toBe(false);
  });

  it('announces output politely at most once per interval, ending on the latest line', () => {
    vi.useFakeTimers();
    startRun();
    act(() => sendEvent({ kind: 'step-started', step: 1 }));
    const texts = new Set([announcer().textContent]);

    for (let index = 0; index < 20; index += 1) {
      act(() => {
        sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: `removed ${index}` });
        vi.advanceTimersByTime((RUN_ANNOUNCE_INTERVAL_MS - 1) / 20);
      });
      texts.add(announcer().textContent);
    }
    expect(texts.size).toBeLessThanOrEqual(2);

    act(() => vi.advanceTimersByTime(RUN_ANNOUNCE_INTERVAL_MS));
    expect(announcer()).toHaveTextContent('Step 1: removed 19');

    // A second burst after the first fire must be announced too: the timer re-arms.
    act(() => {
      sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: 'second burst a' });
      sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: 'second burst b' });
    });
    expect(announcer()).toHaveTextContent('Step 1: removed 19');
    act(() => vi.advanceTimersByTime(RUN_ANNOUNCE_INTERVAL_MS));
    expect(announcer()).toHaveTextContent('Step 1: second burst b');
  });

  it('follows new lines at the bottom and pauses once the user scrolls up', () => {
    startRun();
    const well = outputWell();
    let scrollTop = 0;
    let scrollHeight = 1000;
    Object.defineProperty(well, 'clientHeight', { configurable: true, get: () => 100 });
    Object.defineProperty(well, 'scrollHeight', { configurable: true, get: () => scrollHeight });
    Object.defineProperty(well, 'scrollTop', {
      configurable: true,
      get: () => scrollTop,
      set: (value: number) => {
        scrollTop = value;
      },
    });
    scrollTop = 900;
    fireEvent.scroll(well);

    scrollHeight = 1100;
    act(() => sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: 'at the bottom' }));
    expect(scrollTop).toBe(1100);

    scrollTop = 300;
    fireEvent.scroll(well);
    scrollHeight = 1200;
    act(() => sendEvent({ kind: 'line', step: 1, stream: 'stdout', line: 'while reading' }));
    expect(scrollTop).toBe(300);
  });
});
