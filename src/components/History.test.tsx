import { invoke } from '@tauri-apps/api/core';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { RunRecord } from '../lib/history';
import type { Reconciliation, StepOutcome, StepResult } from '../lib/run';
import { History } from './History';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();

/* Unix seconds for a local wall-clock time, so the expected date holds in any time zone. */
function localSecs(year: number, month: number, day: number, hour: number, minute: number) {
  return new Date(year, month - 1, day, hour, minute).getTime() / 1000;
}

function reconciliation(overrides: Partial<Reconciliation> = {}): Reconciliation {
  return {
    deletedBytes: 92_000_000_000,
    availBeforeBytes: 600_000_000_000,
    availAfterBytes: 688_000_000_000,
    gainedBytes: 88_000_000_000,
    notYetReturnedBytes: 4_000_000_000,
    measuredAt: 0,
    mayStillBeSettling: false,
    ...overrides,
  };
}

/* A Run of `planned` Steps, the first `ran` of them done and the rest skipped. */
function record(
  startedAt: number,
  {
    planned = 3,
    ran = 2,
    mountPoint = '/',
    uuid = '8c5e2f41-9a7b-4d3c-b1e0-6f2a3d4c5b6a',
    fsType = 'btrfs',
    rec = {},
  }: {
    planned?: number;
    ran?: number;
    mountPoint?: string | null;
    uuid?: string;
    fsType?: string;
    rec?: Partial<Reconciliation>;
  } = {},
): RunRecord {
  const steps: StepResult[] = Array.from({ length: planned }, (_, i) =>
    i < ran
      ? { step: i + 1, outcome: { outcome: 'done' }, deletedBytes: 1_000 }
      : {
          step: i + 1,
          outcome: { outcome: 'skipped', preflight: { kind: 'ok' } },
          deletedBytes: 0,
        },
  );
  return {
    schemaVersion: 1,
    id: `${startedAt}-4242-0`,
    startedAt,
    endedAt: startedAt + 30,
    volume: { uuid, fsType, mountPoint },
    fingerprint: '0123456789abcdef',
    plannedSteps: steps.map(({ step }) => ({
      step,
      title: `Step ${step}`,
      display: `clean ${step}`,
      expectedBytes: 1_000,
      gated: false,
    })),
    steps,
    reconciliation: reconciliation(rec),
  };
}

function mockRuns(runs: RunRecord[]) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) =>
    cmd === 'list_runs' ? runs : defaultInvoke?.(cmd, args),
  );
}

/* The body rows of the Runs table, each as its cells' text. */
async function bodyRows(): Promise<string[][]> {
  const table = await screen.findByRole('table');
  const [, ...rows] = within(table).getAllByRole('row');
  return rows.map((row) =>
    within(row)
      .getAllByRole('cell')
      .map((cell) => cell.textContent ?? ''),
  );
}

/* A Run whose Steps, in Plan order, have these titles, displays and outcomes. */
function runOf(
  startedAt: number,
  steps: { title: string; display: string; outcome: StepOutcome; deletedBytes?: number }[],
  rec: Partial<Reconciliation> = {},
): RunRecord {
  return {
    ...record(startedAt, { rec }),
    plannedSteps: steps.map(({ title, display }, i) => ({
      step: i + 1,
      title,
      display,
      expectedBytes: 1_000,
      gated: false,
    })),
    steps: steps.map(({ outcome, deletedBytes = 0 }, i) => ({
      step: i + 1,
      outcome,
      deletedBytes,
    })),
  };
}

/* The expanded Steps of a Run, each as its title, display and result text. */
function stepItems(toggle: HTMLElement): string[][] {
  const id = toggle.getAttribute('aria-controls') ?? '';
  const list = document.getElementById(id);
  if (list === null) throw new Error(`no element #${id}`);
  return within(list)
    .getAllByRole('listitem')
    .map((li) =>
      [
        ...li.querySelectorAll(
          '.history__step-title, .history__step-display, .history__step-result',
        ),
      ].map((el) => el.textContent ?? ''),
    );
}

afterEach(() => {
  vi.mocked(invoke).mockImplementation(defaultInvoke ?? (async () => undefined));
});

describe('History', () => {
  it('heads the Runs table with its six columns', async () => {
    mockRuns([record(localSecs(2026, 10, 5, 18, 40))]);
    render(<History />);
    const table = await screen.findByRole('table');
    expect(
      within(table)
        .getAllByRole('columnheader')
        .map((th) => th.textContent),
    ).toEqual(['Date', 'Volume', 'Steps planned / ran', 'Deleted', 'Freed', 'Not yet returned']);
    expect(screen.getByRole('heading', { name: 'History' })).toBeInTheDocument();
  });

  it('shows a loading status until the Runs arrive', async () => {
    mockRuns([record(localSecs(2026, 10, 5, 18, 40))]);
    render(<History />);
    expect(screen.getByRole('status')).toHaveTextContent('Loading Runs…');
    await screen.findByRole('table');
    expect(screen.queryByText('Loading Runs…')).not.toBeInTheDocument();
  });

  it('lists Runs newest first', async () => {
    mockRuns([
      record(localSecs(2026, 8, 3, 9, 5), {
        planned: 5,
        ran: 4,
        mountPoint: '/home',
        fsType: 'ext4',
        rec: { deletedBytes: 12_000_000_000, gainedBytes: 12_000_000_000, notYetReturnedBytes: 0 },
      }),
      record(localSecs(2026, 9, 30, 14, 2), {
        planned: 7,
        ran: 6,
        rec: {
          deletedBytes: 104_000_000_000,
          gainedBytes: 58_000_000_000,
          notYetReturnedBytes: 46_000_000_000,
        },
      }),
      record(localSecs(2026, 10, 5, 18, 40), { planned: 10, ran: 6 }),
    ]);
    render(<History />);
    expect(await bodyRows()).toEqual([
      ['2026-10-05 18:40', '/ · btrfs', '10 / 6', '92 GB', '+88 GB', '4.0 GB'],
      ['2026-09-30 14:02', '/ · btrfs', '7 / 6', '104 GB', '+58 GB', '46 GB'],
      ['2026-08-03 09:05', '/home · ext4', '5 / 4', '12 GB', '+12 GB', '0 B'],
    ]);
  });

  it('colours freed space emerald and space not yet returned amber only when there is some', async () => {
    mockRuns([
      record(localSecs(2026, 10, 5, 18, 40)),
      record(localSecs(2026, 8, 3, 9, 5), {
        rec: { gainedBytes: 12_000_000_000, notYetReturnedBytes: 0 },
      }),
    ]);
    render(<History />);
    await screen.findByRole('table');
    expect(screen.getByText('+88 GB')).toHaveClass('history__freed');
    expect(screen.getByText('4.0 GB')).toHaveClass('history__not-yet');
    expect(screen.getByText('0 B')).not.toHaveClass('history__not-yet');
  });

  it('shows not measured instead of zero when a reading is missing', async () => {
    mockRuns([
      record(localSecs(2026, 10, 5, 18, 40), {
        rec: { availAfterBytes: null, gainedBytes: null, notYetReturnedBytes: null },
      }),
    ]);
    render(<History />);
    const [row] = await bodyRows();
    expect(row?.slice(4)).toEqual(['not measured', 'not measured']);
    expect(screen.queryByText('+0 B')).not.toBeInTheDocument();
    expect(screen.queryByText('0 B')).not.toBeInTheDocument();
    for (const cell of screen.getAllByText('not measured')) {
      expect(cell).toHaveClass('history__not-measured');
      expect(cell).not.toHaveClass('history__freed');
      expect(cell).not.toHaveClass('history__not-yet');
    }
  });

  it('shows space the Volume lost during the Run with a minus sign, unclamped', async () => {
    mockRuns([
      record(localSecs(2026, 10, 5, 18, 40), {
        rec: { gainedBytes: -3_000_000_000, notYetReturnedBytes: 95_000_000_000 },
      }),
    ]);
    render(<History />);
    const [row] = await bodyRows();
    expect(row?.[4]).toBe('−3.0 GB');
  });

  it('names a Volume without a mount point by its short UUID', async () => {
    mockRuns([record(localSecs(2026, 10, 5, 18, 40), { mountPoint: null })]);
    render(<History />);
    const [row] = await bodyRows();
    expect(row?.[1]).toBe('8c5e2f41');
  });

  it('expands a Run to its Steps and collapses it', async () => {
    mockRuns([
      runOf(
        localSecs(2026, 10, 5, 18, 40),
        [
          {
            title: 'uv cache',
            display: 'uv cache clean',
            outcome: { outcome: 'done' },
            deletedBytes: 10_900_000_000,
          },
          {
            title: 'pip cache',
            display: 'pip cache purge',
            outcome: { outcome: 'skipped', preflight: { kind: 'missing', path: '/x' } },
          },
          {
            title: 'Orphaned cargo target',
            display: 'rm -rf ~/.cache/stratos-bar-arch-target',
            outcome: { outcome: 'in-use', pid: 48211, comm: 'cargo', cwd: '/x' },
          },
          {
            title: 'npx cache',
            display: 'rm -rf ~/.npm/_npx',
            outcome: { outcome: 'not-run', reason: { kind: 'depends-on', step: 1 } },
          },
          {
            title: 'Pacman package cache',
            display: 'leteo-helper paccache-trim {"keep": 1, "keep_uninstalled": 0}',
            outcome: { outcome: 'not-run', reason: { kind: 'gate-not-available-yet' } },
          },
          {
            title: 'node_modules · old-site',
            display: 'rm -rf ~/code/old-site/node_modules',
            outcome: { outcome: 'stopped' },
          },
        ],
        { mayStillBeSettling: true },
      ),
    ]);
    render(<History />);
    const toggle = await screen.findByRole('button', {
      name: 'Steps of the Run on 2026-10-05 18:40',
    });
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(toggle).not.toHaveAttribute('aria-controls');
    expect(screen.queryByText('uv cache clean')).not.toBeInTheDocument();
    expect(screen.queryByText(/may still have been settling/)).not.toBeInTheDocument();

    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByRole('button', { name: 'Steps of the Run on 2026-10-05 18:40' })).toBe(
      toggle,
    );
    const list = screen.getByRole('list', { name: 'Steps of the Run on 2026-10-05 18:40' });
    expect(list.id).not.toBe('');
    expect(toggle).toHaveAttribute('aria-controls', list.id);
    expect(stepItems(toggle)).toEqual([
      ['uv cache', 'uv cache clean', '11 GB'],
      ['pip cache', 'pip cache purge', 'skipped'],
      ['Orphaned cargo target', 'rm -rf ~/.cache/stratos-bar-arch-target', 'in use · cargo'],
      ['npx cache', 'rm -rf ~/.npm/_npx', 'not run'],
      [
        'Pacman package cache',
        'leteo-helper paccache-trim {"keep": 1, "keep_uninstalled": 0}',
        'not run · gate',
      ],
      ['node_modules · old-site', 'rm -rf ~/code/old-site/node_modules', 'stopped'],
    ]);
    expect(screen.getByText('rm -rf ~/.npm/_npx').tagName).toBe('CODE');
    expect(screen.getByText(/may still have been settling on btrfs/)).toHaveClass('history__hint');

    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(screen.getByRole('button', { name: 'Steps of the Run on 2026-10-05 18:40' })).toBe(
      toggle,
    );
    expect(screen.queryByText('uv cache')).not.toBeInTheDocument();
    expect(screen.queryByText('uv cache clean')).not.toBeInTheDocument();
    expect(screen.queryByText(/may still have been settling/)).not.toBeInTheDocument();
    expect(toggle).not.toHaveAttribute('aria-controls');
  });

  it('labels a gate-skipped Step slate, never as an error, and does not count it as ran', async () => {
    mockRuns([
      runOf(localSecs(2026, 10, 5, 18, 40), [
        {
          title: 'uv cache',
          display: 'uv cache clean',
          outcome: { outcome: 'done' },
          deletedBytes: 10_900_000_000,
        },
        {
          title: 'Pacman package cache',
          display: 'leteo-helper paccache-trim {"keep": 1, "keep_uninstalled": 0}',
          outcome: { outcome: 'gate-skipped', reason: 'polkit-dismissed' },
        },
      ]),
    ]);
    render(<History />);
    const [row] = await bodyRows();
    expect(row?.[2]).toBe('2 / 1');
    const toggle = screen.getByRole('button', { name: /^Steps of the Run on/ });
    fireEvent.click(toggle);
    expect(stepItems(toggle)[1]).toEqual([
      'Pacman package cache',
      'leteo-helper paccache-trim {"keep": 1, "keep_uninstalled": 0}',
      'skipped · gate',
    ]);
    const result = screen.getByText('skipped · gate');
    expect(result).toHaveClass('history__step-result--inert');
    expect(result).not.toHaveClass('history__step-result--failed');
    expect(result.parentElement?.querySelector('.history__glyph')).toHaveClass(
      'history__glyph--inert',
    );
  });

  it("shows a failed Step's exit code or signal", async () => {
    const failed = (exitCode: number | null, signal: number | null): StepOutcome => ({
      outcome: 'failed',
      exitCode,
      signal,
      stderrTail: ['boom'],
    });
    mockRuns([
      runOf(localSecs(2026, 10, 5, 18, 40), [
        { title: 'a', display: 'false', outcome: failed(2, null) },
        { title: 'b', display: 'sleep 9', outcome: failed(null, 9) },
        { title: 'c', display: 'nope', outcome: failed(null, null) },
      ]),
    ]);
    render(<History />);
    const toggle = await screen.findByRole('button', { name: /^Steps of the Run on/ });
    fireEvent.click(toggle);
    expect(stepItems(toggle).map((item) => item[2])).toEqual([
      'failed · exit 2',
      'failed · signal 9',
      'failed',
    ]);
    expect(screen.queryByText(/may still have been settling/)).not.toBeInTheDocument();
  });

  it('shows the empty state when there are no Runs', async () => {
    mockRuns([]);
    const { container } = render(<History />);
    expect(await screen.findByText('No Runs yet')).toHaveClass('empty-state__title');
    expect(container.querySelector('.empty-state')).toHaveTextContent('No Runs yet');
    expect(container.querySelector('.empty-state__hint')).toHaveTextContent(
      'A Run is recorded here when it finishes.',
    );
    expect(screen.queryByRole('table')).not.toBeInTheDocument();
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
  });

  it('shows an error with Retry when the history cannot be read', async () => {
    let fail = true;
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd !== 'list_runs') return defaultInvoke?.(cmd, args);
      if (fail) throw 'history file unreadable: permission denied';
      return [record(localSecs(2026, 10, 5, 18, 40))];
    });
    render(<History />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'History file unreadable: permission denied',
    );
    expect(screen.queryByRole('table')).not.toBeInTheDocument();
    const calls = () => vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'list_runs').length;
    const before = calls();

    fail = false;
    fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    expect(calls()).toBe(before + 1);
    expect(screen.getByRole('status')).toHaveTextContent('Loading Runs…');
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(await bodyRows()).toHaveLength(1);
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('keeps several Runs open at once', async () => {
    mockRuns([record(localSecs(2026, 10, 5, 18, 40)), record(localSecs(2026, 9, 30, 14, 2))]);
    render(<History />);
    const first = await screen.findByRole('button', {
      name: 'Steps of the Run on 2026-10-05 18:40',
    });
    const second = screen.getByRole('button', {
      name: 'Steps of the Run on 2026-09-30 14:02',
    });
    fireEvent.click(first);
    fireEvent.click(second);
    expect(first).toHaveAttribute('aria-expanded', 'true');
    expect(second).toHaveAttribute('aria-expanded', 'true');
    expect(stepItems(first)).toHaveLength(3);
    expect(stepItems(second)).toHaveLength(3);
    expect(first.getAttribute('aria-controls')).not.toBe(second.getAttribute('aria-controls'));
  });

  it('expands two Runs that share an id independently', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const older = record(localSecs(2026, 9, 30, 14, 2));
      mockRuns([older, { ...record(localSecs(2026, 10, 5, 18, 40)), id: older.id }]);
      render(<History />);
      const first = await screen.findByRole('button', {
        name: 'Steps of the Run on 2026-10-05 18:40',
      });
      const second = screen.getByRole('button', {
        name: 'Steps of the Run on 2026-09-30 14:02',
      });
      fireEvent.click(first);
      expect(first).toHaveAttribute('aria-expanded', 'true');
      expect(second).toHaveAttribute('aria-expanded', 'false');
      expect(screen.getAllByRole('list')).toHaveLength(1);
      expect(stepItems(first)).toHaveLength(3);
      expect(error).not.toHaveBeenCalled();
    } finally {
      error.mockRestore();
    }
  });

  it('updates nothing when unmounted before the history arrives', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      for (const settle of ['resolve', 'reject'] as const) {
        let answer: (runs: RunRecord[]) => void = () => {};
        let refuse: (reason: unknown) => void = () => {};
        vi.mocked(invoke).mockImplementation((cmd, args) =>
          cmd === 'list_runs'
            ? new Promise((resolve, reject) => {
                answer = resolve;
                refuse = reject;
              })
            : (defaultInvoke?.(cmd, args) ?? Promise.resolve(undefined)),
        );
        const { unmount } = render(<History />);
        expect(screen.getByRole('status')).toHaveTextContent('Loading Runs…');
        unmount();
        if (settle === 'resolve') answer([record(localSecs(2026, 10, 5, 18, 40))]);
        else refuse('history file unreadable');
        await new Promise((done) => setTimeout(done, 0));
      }
      expect(error).not.toHaveBeenCalled();
    } finally {
      error.mockRestore();
    }
  });
});
