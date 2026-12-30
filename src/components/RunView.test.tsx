import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { formatBytes } from '../lib/format';
import type { GateSkipReason, Plan, RunEvent, RunReport, Step, StepOutcome } from '../lib/run';
import type { ScanReport } from '../lib/scan';
import type { SnapshotsOutcome } from '../lib/snapshots';
import { toVolumeOption, type Volume } from '../lib/volumes';
import { resetPinCheck } from '../state/pinCheck';
import { PIN_CHECK_TITLE } from '../state/pinned';
import { beginRun, RUN_OUTPUT_LIMIT, resetRun } from '../state/run';
import { RUN_ANNOUNCE_INTERVAL_MS } from '../state/runSteps';
import { beginScan, getScan, resetScan } from '../state/scan';
import { resetSelection } from '../state/selection';
import { authenticateListing, resetSnapshots } from '../state/snapshots';
import { ReviewProvider } from './ReviewHost';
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

function report(mayStillBeSettling = false, mayBeCompressed = false): RunReport {
  return {
    steps: [{ step: 1, outcome: { outcome: 'done' }, deletedBytes: 40_000_000 }],
    reconciliation: {
      deletedBytes: 40_000_000,
      movedBytes: 0,
      availBeforeBytes: 100_000_000,
      availAfterBytes: 140_000_000,
      gainedBytes: 40_000_000,
      notYetReturnedBytes: 0,
      measuredAt: 0,
      mayStillBeSettling,
      mayBeCompressed,
    },
  };
}

interface Deferred<T> {
  resolve: (value: T) => void;
  reject: (reason: unknown) => void;
}

let sendEvent: (event: RunEvent) => void = () => {};

/**
 * Holds `start_run` open and answers `stop_run` with `stop`; any command in `serve` is answered
 * by its handler.
 */
function mockRun(
  stop: () => Promise<boolean>,
  serve: Partial<Record<string, () => Promise<unknown>>> = {},
): Deferred<RunReport>[] {
  const pending: Deferred<RunReport>[] = [];
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    const handler = serve[cmd];
    if (handler) return handler();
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
  act(() => beginRun(selection, [], plan));
  render(<RunView />);
  const run = pending[0];
  if (!run) throw new Error('start_run was not called');
  return run;
}

beforeEach(() => {
  vi.mocked(invoke).mockClear();
});

afterEach(() => {
  act(() => {
    resetRun();
    resetPinCheck();
    resetSnapshots();
  });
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

  it('reads Finished, not Settling, when the finished Run may still be settling', async () => {
    const run = startRun();

    await act(async () => run.resolve(report(true)));

    expect(screen.getByText('Finished', { selector: '.run-view__status' })).toBeInTheDocument();
    expect(screen.queryByText('Settling', { selector: '.run-view__status' })).toBeNull();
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
    expect(
      within(region).getByText(/stopped before btrfs settled; free space may still change/),
    ).toBeInTheDocument();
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
    {
      ...userStep(7, 'mise tool', '/home/ana/.local/share/mise/installs/node/18.20.4'),
      display:
        '/usr/bin/mise uninstall node@18.20.4  # /home/ana/.local/share/mise/installs/node/18.20.4',
    },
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
      expect(badge(step.id)).toBe('Queued');
      if (step.needsRoot) {
        expect(row).toHaveTextContent('needs admin rights');
        expect(row.querySelector('.run-step__disc')).toHaveClass('run-step__disc--lock');
      }
    });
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
    expect(record(8)).toBe('Queued');
    expect(stepRow(8)).toHaveClass('run-step--queued', 'run-step--tone-inert');
    // Only a Run from before Gates could run reports this; its outcome still renders.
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
      expect(row.closest('[inert], [disabled], [aria-disabled="true"]')).toBeNull();
      row.focus();
      expect(document.activeElement).toBe(row);
      expect(row).toHaveAccessibleName(new RegExp(`Step ${step.id}\\b.*${step.title}.*${label}`));
    }
  });

  it('makes the Step list one tab stop, moved by the arrow keys, Home and End', () => {
    startRun(undefined, statesPlan);
    const stops = () => stepRows().filter((row) => row.tabIndex === 0);
    expect(stops()).toEqual([stepRow(1)]);
    expect(
      stepRows()
        .slice(1)
        .every((row) => row.tabIndex === -1),
    ).toBe(true);

    stepRow(1).focus();
    fireEvent.keyDown(stepRow(1), { key: 'ArrowDown' });
    expect(stepRow(2)).toHaveFocus();
    expect(stops()).toEqual([stepRow(2)]);

    fireEvent.keyDown(stepRow(2), { key: 'End' });
    const last = statesPlan.steps.length;
    expect(stepRow(last)).toHaveFocus();
    fireEvent.keyDown(stepRow(last), { key: 'ArrowDown' });
    expect(stepRow(1)).toHaveFocus();
    fireEvent.keyDown(stepRow(1), { key: 'ArrowUp' });
    expect(stepRow(last)).toHaveFocus();
    fireEvent.keyDown(stepRow(last), { key: 'Home' });
    expect(stepRow(1)).toHaveFocus();
    expect(stops()).toEqual([stepRow(1)]);

    // The chosen stop survives the Run moving on.
    fireEvent.keyDown(stepRow(1), { key: 'ArrowDown' });
    act(() => sendEvent({ kind: 'step-started', step: 1 }));
    finish(1, { outcome: 'done' });
    expect(stops()).toEqual([stepRow(2)]);
  });

  it('leaves keys inside a row alone', () => {
    startRun(undefined, statesPlan);
    const row = stepRow(1);
    const inner = document.createElement('button');
    row.appendChild(inner);
    inner.focus();
    fireEvent.keyDown(inner, { key: 'ArrowDown' });
    expect(inner).toHaveFocus();
    inner.remove();
  });

  it('puts the tab stop on the running Step until the user picks a row', () => {
    startRun(undefined, statesPlan);
    act(() => sendEvent({ kind: 'step-started', step: 1 }));
    finish(1, { outcome: 'done' });
    act(() => sendEvent({ kind: 'step-started', step: 2 }));
    expect(stepRows().filter((row) => row.tabIndex === 0)).toEqual([stepRow(2)]);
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
    expect(stepRow(1).querySelector('.run-step__size')?.textContent).toBe('');
  });

  it('sizes a stopped Step by what it was measured to have removed', () => {
    const plan: Plan = { ...statesPlan, steps: statesPlan.steps.slice(0, 1) };
    startRun(undefined, plan);
    act(() => sendEvent({ kind: 'step-started', step: 1 }));
    finish(1, { outcome: 'stopped' }, 4_000);
    expect(stepRow(1).querySelector('.run-step__size')?.textContent).toBe(formatBytes(4_000));
  });

  it('reads Not run, with no size, for every Step of a Run that failed to start', async () => {
    const run = startRun(undefined, statesPlan);

    await act(async () => run.reject('the reviewed Plan no longer matches'));

    expect(screen.getByRole('alert')).toHaveTextContent('Run failed');
    for (const step of statesPlan.steps) {
      const row = stepRow(step.id);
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

const LAUNCH = ['/usr/bin/pkexec', '--disable-internal-agent', '/usr/lib/leteo/leteo-helper'];
const COMMANDS = [
  ['paccache', '-rk2'],
  ['paccache', '-ruk1'],
];

function waitAtGate(): void {
  act(() =>
    sendEvent({
      kind: 'gate-waiting',
      step: 8,
      launch: LAUNCH,
      commands: COMMANDS,
      timeoutSecs: 600,
    }),
  );
}

function gateCard(): HTMLElement {
  return within(stepRow(8)).getByRole('region', { name: 'Gate: Pacman cache' });
}

function answerCalls(): unknown[] {
  return vi
    .mocked(invoke)
    .mock.calls.filter(([cmd]) => cmd === 'answer_gate')
    .map(([, args]) => args);
}

/** Holds every `answer_gate` call open until the returned function answers it. */
function holdAnswers(): (accepted: boolean) => void {
  let answer: (accepted: boolean) => void = () => {};
  const runMock = vi.mocked(invoke).getMockImplementation();
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'answer_gate') return new Promise((resolve) => (answer = resolve));
    return runMock?.(cmd, args);
  });
  return (accepted) => answer(accepted);
}

const REASSURANCE = 'The system will ask for your password; Leteo never sees it.';

describe('RunView Gate card', () => {
  it('shows no Gate card or Gate buttons before the Run reaches the Gate', () => {
    startRun(undefined, statesPlan);

    expect(screen.queryByRole('button', { name: /authenticate|skip/i })).not.toBeInTheDocument();
    expect(screen.queryByText(/root will run/i)).not.toBeInTheDocument();
  });

  it('shows what root will run, verbatim from the event, with the polkit hint', () => {
    startRun(undefined, statesPlan);
    waitAtGate();

    const card = gateCard();
    expect(card.querySelector('.run-gate__title')?.textContent).toBe('Needs admin rights');
    expect(within(card).getByText('Root will run')).toBeInTheDocument();
    const lines = [...card.querySelectorAll('.run-gate__line')].map((line) => line.textContent);
    expect(lines).toEqual([
      '$ /usr/bin/pkexec --disable-internal-agent /usr/lib/leteo/leteo-helper',
      'op {"op":"paccache-trim","keep":2,"keepUninstalled":1}',
      '→ paccache -rk2',
      '→ paccache -ruk1',
    ]);
    expect(card).toHaveTextContent(
      `${REASSURANCE} Authenticate opens the polkit dialog for com.stvcloud.leteo.helper. Dismissing or denying it skips this Step; it is not a failure. Left unanswered for 10 minutes, this Step is skipped and nothing runs.`,
    );
    expect(within(card).getByRole('button', { name: 'Skip' })).toHaveClass(
      'button',
      'button--secondary',
    );
    expect(within(card).getByRole('button', { name: 'Authenticate' })).toBeEnabled();
  });

  it.each([
    ['Skip', 'skip'],
    ['Authenticate', 'authenticate'],
  ])('sends %s for this Step through answer_gate', async (name, decision) => {
    startRun(undefined, statesPlan);
    waitAtGate();

    await act(async () => fireEvent.click(screen.getByRole('button', { name })));

    expect(answerCalls()).toEqual([{ step: 8, decision }]);
  });

  it('disables Skip and Authenticate while an answer is pending', async () => {
    startRun(undefined, statesPlan);
    waitAtGate();
    const answer = holdAnswers();

    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Authenticate' })));

    expect(screen.getByRole('button', { name: 'Skip' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Authenticate' })).toBeDisabled();
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Skip' })));
    expect(answerCalls()).toEqual([{ step: 8, decision: 'authenticate' }]);

    await act(async () => answer(false));
    expect(screen.getByRole('button', { name: 'Skip' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Authenticate' })).toBeEnabled();
    expect(within(gateCard()).getByRole('alert')).toHaveTextContent(
      'The Run is no longer waiting on this Gate.',
    );
  });

  it('heads the card without the title, so a plural title reads right', () => {
    const steps = statesPlan.steps.map((step) =>
      step.id === 8 ? { ...step, title: 'Journal logs' } : step,
    );
    startRun(undefined, { ...statesPlan, steps });
    waitAtGate();

    const card = within(stepRow(8)).getByRole('region', { name: 'Gate: Journal logs' });
    expect(card.querySelector('.run-gate__title')?.textContent).toBe('Needs admin rights');
    expect(card).not.toHaveTextContent(/journal logs needs/i);
  });

  it('says Leteo never sees the password beside the launch line, before Authenticate', () => {
    startRun(undefined, statesPlan);
    waitAtGate();

    const card = gateCard();
    const hint = card.querySelector('.run-gate__hint');
    if (!hint) throw new Error('no hint on the card');
    expect(hint.textContent?.startsWith(REASSURANCE)).toBe(true);
    expect(card.querySelector('.run-gate__line')?.textContent).toBe(`$ ${LAUNCH.join(' ')}`);
    expect(answerCalls()).toEqual([]);
    // The hint comes before Authenticate in reading order.
    const authenticate = within(card).getByRole('button', { name: 'Authenticate' });
    expect(hint.compareDocumentPosition(authenticate) & Node.DOCUMENT_POSITION_FOLLOWING).toBe(
      Node.DOCUMENT_POSITION_FOLLOWING,
    );
  });

  it('holds both buttons once the answer is accepted, before the Gate starts', async () => {
    startRun(undefined, statesPlan);
    waitAtGate();

    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Authenticate' })));

    const card = gateCard();
    expect(within(card).getByRole('button', { name: 'Skip' })).toBeDisabled();
    expect(within(card).getByRole('button', { name: 'Authenticate' })).toBeDisabled();
    await act(async () => fireEvent.click(within(card).getByRole('button', { name: 'Skip' })));
    await act(async () =>
      fireEvent.click(within(card).getByRole('button', { name: 'Authenticate' })),
    );
    expect(answerCalls()).toEqual([{ step: 8, decision: 'authenticate' }]);
    expect(within(card).queryByRole('alert')).not.toBeInTheDocument();
  });

  it('ends a Gate whose helper is missing Skipped without a card or a wait', () => {
    startRun(undefined, statesPlan);

    // The backend sends no gate-waiting for it: only its step-finished.
    finish(8, { outcome: 'gate-skipped', reason: 'helper-missing' });

    const row = stepRow(8);
    expect(within(row).queryByRole('region')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /authenticate|skip/i })).not.toBeInTheDocument();
    expect(badge(8)).toBe('Skipped');
    expect(row.querySelector('.run-step__detail')?.textContent).toBe(
      'needs the installed package: leteo-bin from the AUR, or the .deb or .rpm',
    );
    expect(screen.getByRole('status')).not.toHaveTextContent('Waiting on you');
    expect(document.querySelector('[aria-live="polite"]')).not.toHaveTextContent('waiting on you');
  });

  it.each([
    ['timed-out', 'timed out waiting for your answer; nothing ran'],
    ['stopped', 'Run stopped while waiting for your answer; nothing ran'],
  ] as const)(
    'ends a waiting Gate %s as Skipped, never as an error, and removes its card',
    (reason, detail) => {
      startRun(undefined, statesPlan);
      waitAtGate();

      finish(8, { outcome: 'gate-skipped', reason });

      const row = stepRow(8);
      expect(within(row).queryByRole('region')).not.toBeInTheDocument();
      expect(screen.queryByRole('button', { name: /authenticate|skip/i })).not.toBeInTheDocument();
      expect(badge(8)).toBe('Skipped');
      expect(row.querySelector('.run-step__detail')?.textContent).toBe(detail);
      expect(row).toHaveClass('run-step--tone-inert');
      expect(screen.getByRole('status')).not.toHaveTextContent('Waiting on you');
    },
  );

  it('removes the Gate card once the Gate Step starts', () => {
    startRun(undefined, statesPlan);
    waitAtGate();

    act(() => sendEvent({ kind: 'step-started', step: 8 }));

    expect(within(stepRow(8)).queryByRole('region')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /authenticate|skip/i })).not.toBeInTheDocument();
  });

  it('moves focus to the Gate’s Step row when the user skips, not to the body', async () => {
    startRun(undefined, statesPlan);
    waitAtGate();
    const skip = within(gateCard()).getByRole('button', { name: 'Skip' });
    skip.focus();

    await act(async () => fireEvent.click(skip));
    finish(8, { outcome: 'gate-skipped', reason: 'by-you' });

    expect(within(stepRow(8)).queryByRole('region')).not.toBeInTheDocument();
    expect(document.activeElement).toBe(stepRow(8));
    expect(document.activeElement).not.toBe(document.body);
  });

  it('moves focus to the Gate’s Step row once Authenticate is accepted and the Gate starts', async () => {
    startRun(undefined, statesPlan);
    waitAtGate();
    const answer = holdAnswers();
    const authenticate = within(gateCard()).getByRole('button', { name: 'Authenticate' });
    authenticate.focus();

    await act(async () => fireEvent.click(authenticate));
    await act(async () => answer(true));
    act(() => sendEvent({ kind: 'step-started', step: 8 }));

    expect(within(stepRow(8)).queryByRole('region')).not.toBeInTheDocument();
    expect(document.activeElement).toBe(stepRow(8));
  });

  it('leaves focus where it is when a Gate starts waiting', () => {
    startRun(undefined, statesPlan);
    const pill = screen.getByRole('status');
    expect(document.activeElement).toBe(pill);

    waitAtGate();

    expect(document.activeElement).toBe(pill);
  });

  it('announces a waiting Gate politely', () => {
    const text = 'Pacman cache: waiting on you. Skip or Authenticate.';
    startRun(undefined, statesPlan);
    const live = document.querySelector('[aria-live="polite"]');
    expect(live).not.toHaveTextContent(text);

    waitAtGate();

    expect(live).toHaveTextContent(text);
  });

  it('reads Waiting on you in the amber pill only while a Step waits', () => {
    startRun(undefined, statesPlan);
    const pill = screen.getByRole('status');
    expect(pill).toHaveTextContent('Running');

    waitAtGate();
    expect(pill).toHaveTextContent('Waiting on you');
    expect(pill).toHaveClass('run-view__status', 'run-view__status--waiting-on-you');

    act(() => sendEvent({ kind: 'step-started', step: 8 }));
    expect(pill).toHaveTextContent('Running');
    expect(pill).not.toHaveClass('run-view__status--waiting-on-you');
  });

  it.each<[GateSkipReason, string]>([
    ['by-you', 'by you'],
    ['polkit-dismissed', 'you dismissed the polkit dialog'],
    ['polkit-denied', 'polkit denied or could not ask'],
    ['helper-missing', 'needs the installed package: leteo-bin from the AUR, or the .deb or .rpm'],
  ])('draws a %s gate skip slate with its copy once the Run ends', async (reason, copy) => {
    const plan: Plan = { ...statesPlan, steps: statesPlan.steps.slice(7) };
    const run = startRun(undefined, plan);
    const outcome: StepOutcome = { outcome: 'gate-skipped', reason };
    // A Gate whose helper is missing never waits.
    if (reason !== 'helper-missing') waitAtGate();
    finish(8, outcome);
    await act(async () => run.resolve(finalReport([{ step: 8, outcome, deletedBytes: 0 }])));

    expect(screen.getByRole('status')).toHaveTextContent('Incomplete');
    const row = stepRows()[0];
    expect(row?.querySelector('.run-step__badge')?.textContent).toBe('Skipped');
    expect(row?.querySelector('.run-step__detail')?.textContent).toBe(copy);
    expect(row).toHaveClass('run-step--skipped', 'run-step--tone-inert');
    expect(row).not.toHaveClass('run-step--tone-error');
    expect(row?.querySelector('.run-step__disc')).toHaveClass('run-step__disc--skip');
  });
});

const STOP_REQUESTED = 'Stop requested. Waiting for the current Step to finish.';
const STOP_REQUESTED_GATE =
  'Stop requested. If the polkit dialog is still open, dismiss it to cancel this Step. Once you authenticate, it runs as root and the Run stops after it.';
const GATE_RUNNING_NOTE =
  'Complete or dismiss the polkit dialog if it is open. A Stop does not cancel this Step.';

async function pressStop(): Promise<void> {
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Stop run' })));
}

describe('RunView Stop during a Gate', () => {
  it('says to dismiss the polkit dialog when the running Step is a Gate', async () => {
    startRun(undefined, statesPlan);
    waitAtGate();
    act(() => sendEvent({ kind: 'step-started', step: 8 }));

    await pressStop();

    const panel = screen.getByRole('region', { name: 'Run status' });
    expect(within(panel).getByRole('status')).toHaveTextContent(STOP_REQUESTED_GATE);
    expect(screen.queryByText(STOP_REQUESTED)).not.toBeInTheDocument();
    expect(panel).not.toHaveTextContent(/password/i);
  });

  it('keeps the existing message when the running Step is a user Step', async () => {
    startRun(undefined, statesPlan);
    act(() => sendEvent({ kind: 'step-started', step: 1 }));

    await pressStop();

    expect(screen.getByText(STOP_REQUESTED)).toBeInTheDocument();
    expect(screen.queryByText(STOP_REQUESTED_GATE)).not.toBeInTheDocument();
  });

  it('keeps the existing message while the Gate still waits for its answer', async () => {
    startRun(undefined, statesPlan);
    waitAtGate();

    await pressStop();

    expect(screen.getByText(STOP_REQUESTED)).toBeInTheDocument();
    expect(screen.queryByText(STOP_REQUESTED_GATE)).not.toBeInTheDocument();
  });

  it('switches to the Gate message when the Gate starts after the Stop was accepted', async () => {
    startRun(undefined, statesPlan);
    waitAtGate();
    await pressStop();

    act(() => sendEvent({ kind: 'step-started', step: 8 }));

    expect(screen.getByText(STOP_REQUESTED_GATE)).toBeInTheDocument();
    expect(screen.queryByText(STOP_REQUESTED)).not.toBeInTheDocument();
  });

  it('notes the polkit dialog on a running Gate row only, as a hint in its description', () => {
    startRun(undefined, statesPlan);
    act(() => sendEvent({ kind: 'step-started', step: 1 }));
    waitAtGate();
    expect(screen.queryByText(GATE_RUNNING_NOTE)).not.toBeInTheDocument();

    act(() => sendEvent({ kind: 'step-started', step: 8 }));

    const note = within(stepRow(8)).getByText(GATE_RUNNING_NOTE);
    expect(note).toHaveClass('run-step__note');
    expect(stepRow(8)).toHaveAccessibleDescription(new RegExp(GATE_RUNNING_NOTE));
    expect(badge(1)).toBe('Running');
    expect(stepRow(1).querySelector('.run-step__note')).toBeNull();
    expect(screen.getAllByText(GATE_RUNNING_NOTE)).toHaveLength(1);
    expect(note).not.toHaveTextContent(/password/i);

    finish(8, { outcome: 'done' }, 8_000_000);
    expect(screen.queryByText(GATE_RUNNING_NOTE)).not.toBeInTheDocument();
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
    act(() => beginRun(selection, [], statesPlan));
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
    act(() => beginRun(selection, [], statesPlan));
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
    act(() => beginRun(selection, [], plan));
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

const MOVE_SOURCE = '/home/ana/vms/win.qcow2';
const MOVE_DESTINATION = '/mnt/big/vms/win.qcow2';
const MOVE_LINES = [
  `cp --no-dereference --no-target-directory --no-clobber --sparse=auto --preserve=timestamps -- ${MOVE_SOURCE} ${MOVE_DESTINATION}`,
  `sync --data -- ${MOVE_DESTINATION}`,
  `cmp --silent -- ${MOVE_SOURCE} ${MOVE_DESTINATION}`,
  `rm -- ${MOVE_SOURCE}`,
];

const movePlan: Plan = {
  fingerprint: 'a1b2c3d4e5f60718',
  steps: [
    {
      id: 1,
      title: 'win.qcow2',
      category: 'large-files',
      itemIds: [1],
      itemPaths: [MOVE_SOURCE],
      display: MOVE_LINES.join('\n'),
      kind: {
        kind: 'move',
        source: MOVE_SOURCE,
        destination: MOVE_DESTINATION,
        argvs: MOVE_LINES.map((line) => line.split(' ')),
      },
      needsRoot: false,
      expectedBytes: 30_000_000_000,
      dependsOn: [],
    },
  ],
};

/** The element showing the left-behind copy's path inside Step 1's detail. */
function moveDestination(): HTMLElement {
  const detail = stepRow(1).querySelector('.run-step__detail');
  if (!(detail instanceof HTMLElement)) throw new Error('Step 1 has no detail');
  return within(detail).getByText(MOVE_DESTINATION);
}

describe('RunView Move Step', () => {
  it('shows a queued Move as the file and target folder with its four command lines', () => {
    startRun(undefined, movePlan);

    const row = stepRow(1);
    expect(row).toHaveTextContent('Move win.qcow2 to /mnt/big/vms');
    expect(row.querySelector('.run-step__command')?.textContent?.split('\n')).toEqual(MOVE_LINES);
    expect(row.querySelector('.run-step__disc--lock')).toBeNull();
    expect(document.body).not.toHaveTextContent(/polkit|admin/i);
  });

  it.each([
    ['copy', 'Copy failed (exit 1)'],
    ['verify', 'Verify failed (exit 1)'],
  ] as const)(
    'shows a Move that failed at %s, the kept source and the copy left behind',
    (stage, text) => {
      startRun(undefined, movePlan);

      finish(1, {
        outcome: 'move-failed',
        stage,
        exitCode: 1,
        signal: null,
        stderrTail: ['cmp: EOF on /mnt/big/vms/win.qcow2'],
        destination: MOVE_DESTINATION,
      });

      const row = stepRow(1);
      expect(badge(1)).toBe('Failed');
      expect(row).toHaveClass('run-step--failed', 'run-step--tone-error');
      expect(row).toHaveTextContent(`${text} — source kept; copy left at ${MOVE_DESTINATION}`);
      expect(moveDestination()).toHaveClass('mono');
      expect(row).toHaveAccessibleDescription(expect.stringContaining(text));
      expect(row.querySelector('pre')).toHaveTextContent('cmp: EOF on /mnt/big/vms/win.qcow2');
      expect(document.body).not.toHaveTextContent(/polkit|admin/i);
    },
  );

  it('shows a stopped Move with its stage, the kept source and the copy left behind', () => {
    startRun(undefined, movePlan);

    finish(1, { outcome: 'move-stopped', stage: 'sync', destination: MOVE_DESTINATION });

    const row = stepRow(1);
    expect(badge(1)).toBe('Stopped');
    expect(row).toHaveClass('run-step--stopped', 'run-step--tone-error');
    expect(row).toHaveTextContent(
      `Stopped by you during sync — source kept; copy left at ${MOVE_DESTINATION}`,
    );
    expect(moveDestination()).toHaveClass('mono');
    expect(document.body).not.toHaveTextContent(/polkit|admin/i);
  });

  it('never mentions polkit or admin rights while a Move runs or is stopped', async () => {
    startRun(undefined, movePlan);
    act(() => sendEvent({ kind: 'step-started', step: 1 }));

    expect(badge(1)).toBe('Running');
    expect(stepRow(1).querySelector('.run-step__note')).toBeNull();
    await pressStop();

    expect(screen.getByText(STOP_REQUESTED)).toBeInTheDocument();
    expect(document.body).not.toHaveTextContent(/polkit|admin/i);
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

  it('says the Run was stopped before btrfs settled only when flagged', async () => {
    const run = startRun();
    await act(async () => run.resolve(report(true)));
    const region = screen.getByRole('region', { name: 'Reconciliation' });
    expect(
      within(region).getByText(/stopped before btrfs settled; free space may still change/),
    ).toBeInTheDocument();

    act(() => resetRun());
    const next = startRun();
    await act(async () => next.resolve(report(false)));
    for (const panel of screen.getAllByRole('region', { name: 'Reconciliation' })) {
      expect(within(panel).queryByText(/stopped before btrfs settled/)).toBeNull();
    }
  });

  it('says Deleted is the uncompressed size only when the Volume compresses', async () => {
    const run = startRun();
    await act(async () => run.resolve(report(true, true)));
    const region = screen.getByRole('region', { name: 'Reconciliation' });
    const note = within(region).getByText(
      'This btrfs Volume compresses what it writes. Deleted is the uncompressed size and Free space gained is what the disk got back, so part of Not yet returned may be compression, not space still to come.',
    );
    expect(note).toHaveClass('run-reconciliation__note', 'run-reconciliation__note--hint');
    /* The settling line stays: both can hold on btrfs. */
    expect(
      within(region).getByText(/stopped before btrfs settled; free space may still change/),
    ).toBeInTheDocument();
    expect(within(region).getByRole('img').getAttribute('aria-label')).toMatch(
      /; Deleted is the uncompressed size, so part of not yet returned may be compression$/,
    );

    act(() => resetRun());
    const next = startRun();
    await act(async () => next.resolve(report(true, false)));
    for (const panel of screen.getAllByRole('region', { name: 'Reconciliation' })) {
      expect(within(panel).queryByText(/uncompressed size/)).toBeNull();
      const bar = within(panel).queryByRole('img');
      if (bar !== null) expect(bar.getAttribute('aria-label')).not.toContain('uncompressed');
    }
  });
});

describe('RunView gap causes', () => {
  function region(): HTMLElement {
    return screen.getByRole('region', { name: 'Reconciliation' });
  }

  it('lists each cause under a folded summary, only returning causes amber', async () => {
    const run = startRun();
    await act(async () =>
      run.resolve(
        reconciled({
          gainedBytes: 10_000_000,
          notYetReturnedBytes: 30_000_000,
          mayBeCompressed: true,
          gapCauses: [
            {
              cause: 'open-files',
              processes: [{ pid: 41, process: 'firefox', bytes: 20_000_000 }],
              uninspectedProcesses: 3,
              bytes: 20_000_000,
              returnsOnItsOwn: true,
            },
            { cause: 'compression', bytes: null, returnsOnItsOwn: false },
            { cause: 'unexplained', bytes: 10_000_000, returnsOnItsOwn: false },
          ],
        }),
      ),
    );

    const summary = within(region()).getByText('Why hasn’t all of it come back?');
    expect(summary.tagName).toBe('SUMMARY');
    expect(summary.closest('details')).not.toHaveAttribute('open');
    const rows = within(region()).getAllByRole('listitem');
    expect(rows.map((row) => row.querySelector('.run-gap__title')?.textContent)).toEqual([
      'Held open by running programs',
      'Compression',
      'Not accounted for',
    ]);
    const sizes = rows.map((row) => row.querySelector('.run-gap__bytes'));
    expect(sizes.map((size) => size?.textContent)).toEqual([
      formatBytes(20_000_000),
      'unknown',
      formatBytes(10_000_000),
    ]);
    expect(sizes[0]).toHaveClass('mono', 'run-gap__bytes--pending');
    expect(sizes[1]).not.toHaveClass('run-gap__bytes--pending');
    expect(sizes[2]).not.toHaveClass('run-gap__bytes--pending');
    const holder = (rows[0] as HTMLElement).querySelector('.run-gap__action');
    expect(holder).toHaveTextContent(
      `Closing firefox (pid 41) frees about ${formatBytes(20_000_000)}.`,
    );
    // Machine values are set in mono (DESIGN.md: paths, sizes, statuses).
    expect(
      Array.from(holder?.querySelectorAll('.mono') ?? []).map((node) => node.textContent),
    ).toEqual(['firefox', '41', formatBytes(20_000_000)]);
    expect(rows[0]).toHaveTextContent('3 processes could not be inspected, e.g. system services.');
    // The listed compression cause replaces the older one-line note.
    expect(within(region()).queryByText(/Free space gained is what the disk got back/)).toBeNull();
    expect(region().querySelector('.run-gap [style]')).toBeNull();
  });

  it('shows no panel for a Reconciliation without causes, as older records have', async () => {
    const run = startRun();
    await act(async () =>
      run.resolve(reconciled({ gainedBytes: 10_000_000, notYetReturnedBytes: 30_000_000 })),
    );

    expect(within(region()).queryByText('Why hasn’t all of it come back?')).toBeNull();
  });
});

describe('RunView snapshot check', () => {
  const btrfs: Volume = {
    uuid: '0f3c2a1e-7b4d-4e8a-9c21-5d6e7f809a1b',
    fsType: 'btrfs',
    encrypted: false,
    sizeBytes: 500_000_000_000,
    usedBytes: 200_000_000_000,
    availBytes: 275_000_000_000,
    mounts: [{ target: '/', fsroot: '/@', subvolume: '/@', options: ['rw'] }],
    containsHome: true,
  };
  const listingGate = {
    launch: ['/usr/bin/pkexec', '/usr/lib/leteo/leteo-helper'],
    ops: [{ op: 'snapshot-list' }, { op: 'qgroup-show' }],
  };
  const listed: SnapshotsOutcome = {
    state: 'listed',
    view: {
      source: 'snapper',
      category: {
        id: 'snapper',
        category: 'snapshots',
        label: 'Snapper snapshots',
        items: [],
        readings: [],
        totalBytes: 0,
        error: null,
        denied: null,
      },
      failed: [],
      quotas: { state: 'off' },
      configs: [{ config: 'root', subvolume: '/' }],
    },
  };
  const pinned = reconciled({ gainedBytes: 10_000_000, notYetReturnedBytes: 30_000_000 });
  const onPrune = vi.fn();

  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
    });
  });

  function heldScan(fsType: string): ScanReport {
    return {
      volume: { ...btrfs, fsType },
      categories: [],
      denied: [],
      unclaimedBytes: 0,
      durationMs: 1,
      scannedAt: 1_700_000_000,
      snapperConfigured: true,
      pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
    };
  }

  function listCalls(): number {
    return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'list_snapshots').length;
  }

  /**
   * Holds a Scan of a `fsType` Volume with snapper configured, then starts a Run from it; a
   * held listing is taken before the Run when `listBefore` is set.
   */
  async function scannedRun(
    fsType: string,
    listSnapshots: () => Promise<unknown> = async () => listed,
    listBefore = false,
  ): Promise<Deferred<RunReport>> {
    const scan = heldScan(fsType);
    const pending = mockRun(async () => true, {
      start_scan: async () => ({ outcome: 'completed', report: scan }),
      snapshot_listing_gate: async () => listingGate,
      list_snapshots: listSnapshots,
    });
    act(() => beginScan(scan.volume.uuid));
    await vi.waitFor(() => expect(getScan().report).toBe(scan));
    if (listBefore) await act(async () => authenticateListing(scan.volume.uuid));
    act(() => beginRun(selection, [], planFixture));
    render(
      <ReviewProvider volume={toVolumeOption(scan.volume)}>
        <RunView onPrune={onPrune} />
      </ReviewProvider>,
    );
    const run = pending[0];
    if (!run) throw new Error('start_run was not called');
    return run;
  }

  async function finishedRun(
    fsType = 'btrfs',
    listSnapshots?: () => Promise<unknown>,
    listBefore = false,
  ): Promise<void> {
    const run = await scannedRun(fsType, listSnapshots, listBefore);
    await act(async () => run.resolve(pinned));
  }

  function checkRow(): HTMLElement {
    const rows = stepRows();
    const row = rows[rows.length - 1];
    if (!row) throw new Error('no Step rows');
    return row;
  }

  function checkCard(): Promise<HTMLElement> {
    return screen.findByRole('region', { name: `Gate: ${PIN_CHECK_TITLE}` });
  }

  function panel(): HTMLElement | null {
    return screen.queryByRole('region', { name: 'Pinned by snapshots' });
  }

  it('appends a gated check row with the listing Gate to a finished btrfs Run', async () => {
    await finishedRun();

    const rows = stepRows();
    expect(rows).toHaveLength(planFixture.steps.length + 1);
    const row = checkRow();
    expect(row.querySelector('.run-step__title')?.textContent).toBe(PIN_CHECK_TITLE);
    expect(row).toHaveClass('run-step--waiting', 'run-step--tone-decision');
    expect(row.querySelector('.run-step__disc')).toHaveClass('run-step__disc--lock');
    expect(row.querySelector('.run-step__badge')?.textContent).toBe('Waiting on you');
    const card = await checkCard();
    expect(row).toContainElement(card);
    const lines = [...card.querySelectorAll('.run-gate__line')].map((line) => line.textContent);
    expect(lines).toEqual([
      '$ /usr/bin/pkexec /usr/lib/leteo/leteo-helper',
      'op {"op":"snapshot-list"}',
      'op {"op":"qgroup-show"}',
    ]);
    expect(listCalls()).toBe(0);
    expect(panel()).toBeNull();
  });

  it('adds no check row while the Run is running', async () => {
    await scannedRun('btrfs');

    expect(stepRows()).toHaveLength(planFixture.steps.length);
    expect(screen.queryByText(PIN_CHECK_TITLE)).toBeNull();
  });

  it('adds no check row to a finished ext4 Run with the same figures', async () => {
    await finishedRun('ext4');

    expect(stepRows()).toHaveLength(planFixture.steps.length);
    expect(screen.queryByText(PIN_CHECK_TITLE)).toBeNull();
    expect(listCalls()).toBe(0);
  });

  it('lists the snapshots exactly once on Authenticate, then shows the panel', async () => {
    await finishedRun();
    const card = await checkCard();

    await act(async () =>
      fireEvent.click(within(card).getByRole('button', { name: 'Authenticate' })),
    );

    expect(listCalls()).toBe(1);
    const row = checkRow();
    expect(row.querySelector('.run-step__badge')?.textContent).toBe('Done');
    expect(row).toHaveClass('run-step--tone-safe');
    expect(row).toHaveFocus();
    expect(screen.queryByRole('region', { name: `Gate: ${PIN_CHECK_TITLE}` })).toBeNull();
    expect(panel()).toBeInTheDocument();
  });

  it('shows the row running while the listing is in flight', async () => {
    let answer: (outcome: SnapshotsOutcome) => void = () => {};
    await finishedRun('btrfs', () => new Promise((resolve) => (answer = resolve)));
    const card = await checkCard();

    await act(async () =>
      fireEvent.click(within(card).getByRole('button', { name: 'Authenticate' })),
    );

    const row = checkRow();
    expect(row).toHaveClass('run-step--running', 'run-step--tone-live');
    expect(row.querySelector('.run-step__badge')?.textContent).toBe('Running');
    expect(panel()).toBeNull();

    await act(async () => answer(listed));
    expect(checkRow().querySelector('.run-step__badge')?.textContent).toBe('Done');
    expect(panel()).toBeInTheDocument();
  });

  it('invokes nothing on Skip and shows the row skipped, not failed', async () => {
    await finishedRun();
    const card = await checkCard();
    const calls = vi.mocked(invoke).mock.calls.length;

    await act(async () => fireEvent.click(within(card).getByRole('button', { name: 'Skip' })));

    expect(vi.mocked(invoke).mock.calls.length).toBe(calls);
    const row = checkRow();
    expect(row).toHaveClass('run-step--skipped', 'run-step--tone-inert');
    expect(row).not.toHaveClass('run-step--failed');
    expect(row.querySelector('.run-step__badge')?.textContent).toBe('Skipped');
    expect(row).toHaveTextContent('by you');
    expect(screen.queryByRole('region', { name: `Gate: ${PIN_CHECK_TITLE}` })).toBeNull();
    expect(panel()).toBeNull();
  });

  it('shows a failed listing on the row and no panel', async () => {
    await finishedRun('btrfs', async () => {
      throw 'snapper: config root is broken';
    });
    const card = await checkCard();

    await act(async () =>
      fireEvent.click(within(card).getByRole('button', { name: 'Authenticate' })),
    );

    const row = checkRow();
    expect(row).toHaveClass('run-step--failed', 'run-step--tone-error');
    expect(row).toHaveTextContent('snapper: config root is broken');
    expect(panel()).toBeNull();
  });

  it('shows no panel from a listing taken before this Run until Authenticate', async () => {
    await finishedRun('btrfs', async () => listed, true);

    expect(listCalls()).toBe(1);
    expect(panel()).toBeNull();
    const card = await checkCard();

    await act(async () =>
      fireEvent.click(within(card).getByRole('button', { name: 'Authenticate' })),
    );

    expect(listCalls()).toBe(2);
    expect(panel()).toBeInTheDocument();
  });
});

describe('RunView settling countdown', () => {
  const START_MS = 1_800_000_000_000;
  const START_SECS = START_MS / 1000;

  function settlingEvent(settleBy = START_SECS + 24): RunEvent {
    return {
      kind: 'settling',
      reconciliation: {
        ...report().reconciliation,
        availAfterBytes: 115_000_000,
        gainedBytes: 15_000_000,
        notYetReturnedBytes: 25_000_000,
        mayStillBeSettling: true,
      },
      settleBy,
      commitSecs: 30,
      deadlineSecs: 40,
    };
  }

  function pill(): HTMLElement {
    return screen.getByRole('status');
  }

  function reconciliationRegion(): HTMLElement {
    return screen.getByRole('region', { name: 'Reconciliation' });
  }

  function progressbar(): HTMLElement {
    return within(reconciliationRegion()).getByRole('progressbar', {
      name: 'Waiting for btrfs to commit',
    });
  }

  function subLine(label: string): string | null | undefined {
    return within(reconciliationRegion())
      .getByText(label, { selector: 'dt' })
      .parentElement?.querySelector('.run-reconciliation__sub')?.textContent;
  }

  /** Starts a Run on the fake clock and sends one `settling` event. */
  function startSettling(): Deferred<RunReport> {
    const run = startRun();
    act(() => sendEvent(settlingEvent()));
    return run;
  }

  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(START_MS);
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it('counts down to the final reading in the pill, the bar and the copy', () => {
    startSettling();

    expect(pill()).toHaveTextContent('Settling · 24 s');
    expect(pill()).toHaveClass('run-view__status--settling');
    const bar = progressbar();
    expect(bar).toHaveAttribute('aria-valuemin', '0');
    expect(bar).toHaveAttribute('aria-valuemax', '40');
    expect(bar).toHaveAttribute('aria-valuenow', '16');
    expect(reconciliationRegion()).toHaveTextContent(
      'btrfs returns freed space at its next commit, every 30 s on this Volume. Final df reading in 24 s.',
    );
    expect(within(reconciliationRegion()).getByText('df')).toHaveClass('mono');
    expect(reconciliationRegion()).not.toHaveTextContent(/when the Run ends/);
  });

  it('ticks down with the clock and stops at the final reading, never below 0', () => {
    startSettling();

    act(() => vi.advanceTimersByTime(10_000));
    expect(pill()).toHaveTextContent('Settling · 14 s');
    expect(reconciliationRegion()).toHaveTextContent('Final df reading in 14 s.');
    expect(progressbar()).toHaveAttribute('aria-valuenow', '26');

    act(() => vi.advanceTimersByTime(20_000));
    expect(pill()).toHaveTextContent('Settling · 0 s');
    expect(reconciliationRegion()).toHaveTextContent('Taking the final df reading…');
    expect(reconciliationRegion()).not.toHaveTextContent(/reading in/);
    expect(progressbar()).toHaveAttribute('aria-valuenow', '40');
    expect(document.body).not.toHaveTextContent(/-\d+ s/);
  });

  it('labels the gain as interim and leaves Not yet returned for the final reading', () => {
    startSettling();

    expect(figure('Deleted')).toBe(formatBytes(40_000_000));
    expect(figure('Free space gained')).toBe('…');
    expect(subLine('Free space gained')).toMatch(/interim/i);
    expect(subLine('Free space gained')).toBe(`interim reading +${formatBytes(15_000_000)}`);
    expect(figure('Not yet returned')).toBe('—');
    expect(subLine('Not yet returned')).toBe('after the final reading');
    expect(within(reconciliationRegion()).queryByRole('img')).toBeNull();
  });

  it('does not announce the countdown every second', () => {
    startSettling();

    const countdown = pill().querySelector('[aria-hidden="true"]');
    expect(countdown).toHaveTextContent('· 24 s');
    const live = Array.from(document.querySelectorAll('[aria-live]'));
    for (const region of live) expect(region).not.toHaveTextContent(/\d+ s/);
  });

  it('replaces the interim figures with the final ones once the Run resolves', async () => {
    const run = startSettling();

    await act(async () =>
      run.resolve(reconciled({ gainedBytes: 38_000_000, notYetReturnedBytes: 2_000_000 })),
    );

    const region = reconciliationRegion();
    expect(within(region).queryByRole('progressbar')).toBeNull();
    expect(region).not.toHaveTextContent(/interim/i);
    expect(region).not.toHaveTextContent(/reading in|final df reading/);
    expect(figure('Free space gained')).toBe(`+${formatBytes(38_000_000)}`);
    expect(figure('Not yet returned')).toBe(formatBytes(2_000_000));
    expect(pill()).toHaveTextContent('Finished');
    expect(pill()).not.toHaveTextContent(/Settling/);
  });

  it('never shows Settling or a progressbar for an ext4 Run that did not wait', async () => {
    const run = startRun();

    expect(pill()).not.toHaveTextContent(/Settling/);
    expect(screen.queryByRole('progressbar')).toBeNull();
    await act(async () => run.resolve(report()));

    expect(screen.queryByRole('progressbar')).toBeNull();
    expect(pill()).toHaveTextContent('Finished');
    expect(pill()).not.toHaveTextContent(/Settling/);
    expect(figure('Free space gained')).toBe(`+${formatBytes(40_000_000)}`);
  });

  it('sizes the progress fill from a custom property, never an inline style on the bar', () => {
    startSettling();

    const bar = progressbar();
    expect(bar.hasAttribute('style')).toBe(false);
    const fill = bar.querySelector<HTMLElement>('.run-reconciliation__progress-fill');
    expect(fill?.style.getPropertyValue('--progress')).toBe('0.4');
    act(() => vi.advanceTimersByTime(10_000));
    expect(fill?.style.getPropertyValue('--progress')).toBe('0.65');
    expect(bar.hasAttribute('style')).toBe(false);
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

describe('RunView Rescan now', () => {
  const ext4: Volume = {
    uuid: '6a1d0c3b-2f4e-4b5a-8c7d-9e0f1a2b3c4d',
    fsType: 'ext4',
    encrypted: false,
    sizeBytes: 500_000_000_000,
    usedBytes: 200_000_000_000,
    availBytes: 275_000_000_000,
    mounts: [{ target: '/', fsroot: '/', subvolume: null, options: ['rw'] }],
    containsHome: true,
  };
  const scan: ScanReport = {
    volume: ext4,
    categories: [],
    denied: [],
    unclaimedBytes: 0,
    durationMs: 1,
    scannedAt: 1_700_000_000,
    snapperConfigured: false,
    pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
  };

  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
    });
  });

  function scanCalls(): number {
    return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'start_scan').length;
  }

  async function scannedRun(onRescan?: (volumeId: string) => void) {
    // The first Scan completes and is held; the Rescan stays open, so a Scan is running.
    let scans = 0;
    const pending = mockRun(async () => true, {
      start_scan: () => {
        scans += 1;
        return scans === 1
          ? Promise.resolve({ outcome: 'completed', report: scan })
          : new Promise(() => {});
      },
    });
    act(() => beginScan(ext4.uuid));
    await vi.waitFor(() => expect(getScan().report).toBe(scan));
    act(() => beginRun(selection, [], planFixture));
    render(<RunView onRescan={onRescan} />);
    const run = pending[0];
    if (!run) throw new Error('start_run was not called');
    return run;
  }

  it('is not offered while the Run is running', async () => {
    await scannedRun();
    expect(screen.queryByRole('button', { name: 'Rescan now' })).not.toBeInTheDocument();
  });

  it("rescans the Run's Volume once the Run is done, and reports it", async () => {
    const onRescan = vi.fn();
    const run = await scannedRun(onRescan);
    await act(async () => run.resolve(report()));
    const before = scanCalls();

    fireEvent.click(screen.getByRole('button', { name: 'Rescan now' }));

    expect(scanCalls()).toBe(before + 1);
    expect(invoke).toHaveBeenLastCalledWith(
      'start_scan',
      expect.objectContaining({ volumeId: ext4.uuid }),
    );
    expect(onRescan).toHaveBeenCalledWith(ext4.uuid);
    expect(screen.getByRole('button', { name: 'Rescan now' })).toBeDisabled();
  });

  it('is offered after a Run that failed too', async () => {
    const run = await scannedRun();
    await act(async () => run.reject('Run failed'));
    expect(screen.getByRole('button', { name: 'Rescan now' })).toBeEnabled();
  });

  it('is not offered when the Run held no Volume', async () => {
    const run = startRun();
    await act(async () => run.resolve(report()));
    expect(screen.queryByRole('button', { name: 'Rescan now' })).not.toBeInTheDocument();
  });
});
