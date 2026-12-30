import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { AuditEntry } from '../lib/audit';
import { formatBytes } from '../lib/format';
import type { RunRecord } from '../lib/history';
import type { Reconciliation, StepOutcome, StepResult } from '../lib/run';
import type { ScanItem, ScanReport } from '../lib/scan';
import type { SnapshotsOutcome } from '../lib/snapshots';
import { toVolumeOption, type Volume } from '../lib/volumes';
import { resetPinCheck } from '../state/pinCheck';
import { PIN_CHECK_TITLE, PIN_CHECK_UNRECORDED } from '../state/pinned';
import { loadCached, resetScan } from '../state/scan';
import { resetSelection } from '../state/selection';
import { resetSnapshots } from '../state/snapshots';
import { History } from './History';
import { ReviewProvider } from './ReviewHost';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();

/* Unix seconds for a local wall-clock time, so the expected date holds in any time zone. */
function localSecs(year: number, month: number, day: number, hour: number, minute: number) {
  return new Date(year, month - 1, day, hour, minute).getTime() / 1000;
}

function reconciliation(overrides: Partial<Reconciliation> = {}): Reconciliation {
  return {
    deletedBytes: 92_000_000_000,
    movedBytes: 0,
    availBeforeBytes: 600_000_000_000,
    availAfterBytes: 688_000_000_000,
    gainedBytes: 88_000_000_000,
    notYetReturnedBytes: 4_000_000_000,
    measuredAt: 0,
    mayStillBeSettling: false,
    mayBeCompressed: false,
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

/* One helper run at `timestamp`, as the audit log records it. */
function auditEntry(timestamp: number): AuditEntry {
  return {
    timestamp,
    pkexecUid: 1000,
    op: 'pacman-clean-cache',
    args: '{"keep":2}',
    argv: [['paccache', '-rk2']],
    statuses: [0],
    result: 'ok',
    exit: 0,
    durationMs: 1_200,
    reason: null,
  };
}

/* `list_runs` answers `runs`; `list_privileged_actions` answers `audit` when given. */
function mockRuns(runs: RunRecord[], audit?: () => Promise<AuditEntry[]>) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'list_runs') return runs;
    if (cmd === 'list_privileged_actions' && audit !== undefined) return audit();
    return defaultInvoke?.(cmd, args);
  });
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
    expect(screen.getByText('Loading Runs…')).toHaveAttribute('role', 'status');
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
    const table = within(await screen.findByRole('table'));
    expect(table.getByText('+88 GB')).toHaveClass('history__freed');
    expect(table.getByText('4.0 GB')).toHaveClass('history__not-yet');
    expect(table.getByText('0 B')).not.toHaveClass('history__not-yet');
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
    /* The trend draws its own `0 B` tick and `not measured` label; these are the table's cells. */
    const table = within(screen.getByRole('table'));
    expect(table.queryByText('+0 B')).not.toBeInTheDocument();
    expect(table.queryByText('0 B')).not.toBeInTheDocument();
    for (const cell of table.getAllByText('not measured')) {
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

  it('says Deleted may be the uncompressed size under the Steps of a compressed Run only', async () => {
    mockRuns([
      record(localSecs(2026, 10, 5, 18, 40), {
        rec: {
          deletedBytes: 162_000_000_000,
          gainedBytes: 46_000_000_000,
          notYetReturnedBytes: 116_000_000_000,
          mayBeCompressed: true,
        },
      }),
      record(localSecs(2026, 8, 3, 9, 5)),
    ]);
    render(<History />);
    const [compressed, plain] = await screen.findAllByRole('button', { name: /^Steps of the Run/ });
    /* The figures stay as measured: the hint explains them, it does not change them. */
    expect((await bodyRows())[0]).toEqual([
      '2026-10-05 18:40',
      '/ · btrfs',
      '3 / 2',
      '162 GB',
      '+46 GB',
      '116 GB',
    ]);
    expect(screen.queryByText(/uncompressed size/)).not.toBeInTheDocument();

    if (plain === undefined || compressed === undefined) throw new Error('two Runs expected');
    fireEvent.click(plain);
    expect(screen.queryByText(/uncompressed size/)).not.toBeInTheDocument();

    fireEvent.click(compressed);
    const hint = screen.getByText(
      'Deleted is the uncompressed size on this compressed btrfs Volume, so part of Not yet returned may be compression, not space still to come.',
    );
    expect(hint).toHaveClass('history__hint');
    expect(screen.getAllByText(/uncompressed size/)).toHaveLength(1);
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
            title: 'Go build cache',
            display: '/usr/bin/go clean -cache  # /home/ana/.cache/go-build',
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
      ['Go build cache', '/usr/bin/go clean -cache  # /home/ana/.cache/go-build', 'skipped'],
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

  it('says what a failed or stopped removal took with it before it ended', async () => {
    mockRuns([
      runOf(localSecs(2026, 10, 5, 18, 40), [
        {
          title: 'a',
          display: 'rm -rf -- /x',
          outcome: { outcome: 'failed', exitCode: 1, signal: null, stderrTail: ['boom'] },
          deletedBytes: 900,
        },
        { title: 'b', display: 'rm -rf -- /y', outcome: { outcome: 'stopped' }, deletedBytes: 40 },
        { title: 'c', display: 'rm -rf -- /z', outcome: { outcome: 'stopped' } },
      ]),
    ]);
    render(<History />);
    const toggle = await screen.findByRole('button', { name: /^Steps of the Run on/ });
    fireEvent.click(toggle);
    expect(stepItems(toggle).map((item) => item[2])).toEqual([
      `failed · exit 1 · ${formatBytes(900)} removed`,
      `stopped · ${formatBytes(40)} removed`,
      'stopped',
    ]);
  });

  it('names the stage a failed or stopped move Step ended at', async () => {
    const destination = '/mnt/big/vms/win.qcow2';
    mockRuns([
      runOf(localSecs(2026, 10, 5, 18, 40), [
        {
          title: 'a',
          display: 'cmp',
          outcome: {
            outcome: 'move-failed',
            stage: 'verify',
            exitCode: 1,
            signal: null,
            stderrTail: [],
            destination,
          },
        },
        {
          title: 'b',
          display: 'cp',
          outcome: { outcome: 'move-stopped', stage: 'copy', destination },
        },
      ]),
    ]);
    render(<History />);
    const toggle = await screen.findByRole('button', { name: /^Steps of the Run on/ });
    fireEvent.click(toggle);
    expect(stepItems(toggle).map((item) => item[2])).toEqual(['failed · verify', 'stopped · copy']);
  });

  it('heads the screen with the Runs since the oldest and the signed total freed', async () => {
    mockRuns([
      record(localSecs(2026, 9, 30, 20, 31), { rec: { gainedBytes: -2_000_000_000 } }),
      record(localSecs(2026, 8, 3, 9, 15), { rec: { gainedBytes: 12_000_000_000 } }),
      record(localSecs(2026, 10, 5, 18, 40), { rec: { gainedBytes: 88_000_000_000 } }),
      record(localSecs(2026, 9, 14, 7, 5), { rec: { gainedBytes: null } }),
    ]);
    const { container } = render(<History />);
    expect(await screen.findByText('4 Runs since 3 Aug 2026 · +98 GB freed')).toHaveClass(
      'page-header__meta',
    );
    expect(container.querySelectorAll('.page-header__meta')).toHaveLength(1);
  });

  it('signs a total that lost space with a minus', async () => {
    mockRuns([
      record(localSecs(2026, 10, 5, 18, 40), { rec: { gainedBytes: -1_200_000_000 } }),
      record(localSecs(2026, 10, 6, 8, 0), { rec: { gainedBytes: null } }),
    ]);
    render(<History />);
    expect(await screen.findByText('2 Runs since 5 Oct 2026 · −1.2 GB freed')).toBeInTheDocument();
  });

  it('draws the trend in its own panel above the Runs table', async () => {
    mockRuns([
      record(localSecs(2026, 10, 5, 18, 40)),
      record(localSecs(2026, 9, 30, 20, 31), { rec: { gainedBytes: null } }),
    ]);
    render(<History />);
    const chart = await screen.findByRole('img', { name: /Space freed per Run/ });
    const panel = screen.getByRole('region', { name: 'Space freed over time' });
    expect(panel).toContainElement(chart);
    expect(within(panel).getByText('Freed')).toBeInTheDocument();
    expect(within(panel).getByText('Not yet returned')).toBeInTheDocument();
    const runs = screen.getByRole('region', { name: 'Runs' });
    expect(panel.compareDocumentPosition(runs) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('draws no trend and no total while loading, on failure or with no Runs', async () => {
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
    const { container } = render(<History />);
    /* With nothing to say, the header keeps only its blank, hidden placeholder. */
    const meta = () => container.querySelector('.page-header__meta');
    const chart = () => screen.queryByRole('img', { name: /Space freed per Run/ });

    expect(screen.getByText('Loading Runs…')).toHaveAttribute('role', 'status');
    expect(meta()).toHaveAttribute('aria-hidden', 'true');
    expect(chart()).not.toBeInTheDocument();

    refuse('history file unreadable');
    await screen.findByRole('alert');
    expect(meta()).toHaveAttribute('aria-hidden', 'true');
    expect(chart()).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
    answer([]);
    await screen.findByText('No Runs yet');
    expect(meta()).toHaveAttribute('aria-hidden', 'true');
    expect(chart()).not.toBeInTheDocument();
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
    expect(screen.getByText('Loading Runs…')).toHaveAttribute('role', 'status');
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(await bodyRows()).toHaveLength(1);
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('shows the audit failure with Retry beside a working Runs table', async () => {
    let fail = true;
    mockRuns([record(localSecs(2026, 10, 5, 18, 40))], async () => {
      if (fail) throw 'audit log unreadable: permission denied';
      return [];
    });
    render(<History />);
    const aside = screen.getByRole('complementary', { name: 'Privileged actions' });
    expect(await within(aside).findByRole('alert')).toHaveTextContent(
      'Audit log unreadable: permission denied',
    );
    expect(await bodyRows()).toHaveLength(1);
    expect(screen.getAllByRole('alert')).toHaveLength(1);
    const calls = () =>
      vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'list_privileged_actions').length;
    const before = calls();

    fail = false;
    fireEvent.click(within(aside).getByRole('button', { name: 'Retry' }));
    expect(calls()).toBe(before + 1);
    expect(await within(aside).findByText('No privileged actions logged')).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(await bodyRows()).toHaveLength(1);
  });

  it('shows the Privileged actions when the history cannot be read', async () => {
    const startedAt = localSecs(2026, 10, 5, 18, 40);
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'list_runs') throw 'history file unreadable';
      if (cmd === 'list_privileged_actions') return [auditEntry(startedAt + 10)];
      return defaultInvoke?.(cmd, args);
    });
    render(<History />);
    const aside = screen.getByRole('complementary', { name: 'Privileged actions' });
    expect(await screen.findByRole('alert')).toHaveTextContent('History file unreadable');
    expect(await within(aside).findAllByRole('listitem')).toHaveLength(1);
    /* With no Runs read, no entry can link to one. */
    expect(within(aside).getByText('No matching Run')).toBeInTheDocument();
    expect(within(aside).queryByRole('alert')).not.toBeInTheDocument();
  });

  it("opens and focuses an entry's Run, and a second click keeps it open", async () => {
    const recent = localSecs(2026, 10, 5, 18, 40);
    const older = localSecs(2026, 9, 30, 14, 2);
    mockRuns([record(older), record(recent)], async () => [
      auditEntry(recent + 10),
      auditEntry(localSecs(2026, 10, 1, 9, 0)),
    ]);
    render(<History />);
    const aside = screen.getByRole('complementary', { name: 'Privileged actions' });
    const link = await within(aside).findByRole('button', {
      name: 'Show the Run of 2026-10-05 18:40',
    });
    expect(within(aside).getAllByText('No matching Run')).toHaveLength(1);
    const toggle = screen.getByRole('button', { name: 'Steps of the Run on 2026-10-05 18:40' });
    const other = screen.getByRole('button', { name: 'Steps of the Run on 2026-09-30 14:02' });
    expect(toggle).toHaveAttribute('aria-expanded', 'false');

    fireEvent.click(link);
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(toggle).toHaveFocus();
    expect(stepItems(toggle)).toHaveLength(3);

    fireEvent.click(link);
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(other).toHaveAttribute('aria-expanded', 'false');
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
        expect(screen.getByText('Loading Runs…')).toHaveAttribute('role', 'status');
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

describe('History pin check', () => {
  const VOLUME_ID = '8c5e2f41-9a7b-4d3c-b1e0-6f2a3d4c5b6a';
  const shownVolume: Volume = {
    uuid: VOLUME_ID,
    fsType: 'btrfs',
    encrypted: false,
    sizeBytes: 500_000_000_000,
    usedBytes: 200_000_000_000,
    availBytes: 275_000_000_000,
    mounts: [{ target: '/', fsroot: '/@', subvolume: '/@', options: ['rw'] }],
    containsHome: true,
  };
  const held: ScanReport = {
    volume: shownVolume,
    categories: [],
    denied: [],
    unclaimedBytes: 0,
    durationMs: 1,
    scannedAt: 1_700_000_000,
    snapperConfigured: true,
    pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
  };
  const startedAt = localSecs(2026, 10, 5, 18, 40);

  /* A Run recorded with what the check needs: it deleted `/var/log/journal/x` from `/`. */
  function checkable(overrides: Partial<RunRecord> = {}): RunRecord {
    const base = record(startedAt, { planned: 1, ran: 1 });
    return {
      ...base,
      volume: { ...base.volume, mounts: [{ target: '/', subvolume: '/@' }] },
      plannedSteps: base.plannedSteps.map((step) => ({
        ...step,
        deletedPaths: ['/var/log/journal/x'],
      })),
      snapperConfigured: true,
      ...overrides,
    };
  }

  const snapshot: ScanItem = {
    path: 'snapper:root/412',
    category: 'snapshots',
    safety: 'your-call',
    clean: { kind: 'privileged', op: { op: 'snapper-delete', config: 'root', ids: [412] } },
    sizeBytes: 0,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'snapper',
    label: 'Snapper snapshot',
    recurrenceTip: null,
    note: null,
    unavailable: null,
    preselected: false,
    protected: false,
    sizeComplete: false,
    command: '/usr/bin/snapper --config root delete 412',
    snapshot: {
      config: 'root',
      number: 412,
      kind: 'single',
      date: '2026-09-12 08:41:07',
      description: 'nightly',
      cleanup: 'timeline',
      preNumber: null,
    },
  };
  const listed: SnapshotsOutcome = {
    state: 'listed',
    view: {
      source: 'snapper',
      category: {
        id: 'snapper',
        category: 'snapshots',
        label: 'Snapper snapshots',
        items: [snapshot],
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

  /* Serves `runs`, a cached Scan of the shown Volume and the listing; loads the Scan. */
  async function serve(runs: RunRecord[]): Promise<void> {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'list_runs') return runs;
      if (cmd === 'load_cached_scan')
        return { report: held, staleAfterSecs: 86_400, staleAfterDays: 14 };
      if (cmd === 'list_snapshots') return listed;
      return defaultInvoke?.(cmd, args);
    });
    await act(async () => loadCached(VOLUME_ID));
  }

  function renderHistory(shown: Volume = shownVolume) {
    render(
      <ReviewProvider volume={toVolumeOption(shown)}>
        <History />
      </ReviewProvider>,
    );
  }

  async function expand(): Promise<void> {
    fireEvent.click(await screen.findByRole('button', { name: /^Steps of the Run on / }));
  }

  afterEach(() => {
    act(() => {
      resetScan();
      resetSnapshots();
      resetPinCheck();
      resetSelection();
    });
    vi.mocked(invoke).mockClear();
  });

  it('says so, visibly, for a Run recorded before the check could be offered', async () => {
    await serve([record(startedAt)]);
    renderHistory();
    await expand();
    expect(screen.getByText(PIN_CHECK_UNRECORDED)).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Check pinned snapshots' })).toBeNull();
  });

  it('offers nothing on a Run that returned all its space', async () => {
    await serve([checkable({ reconciliation: reconciliation({ notYetReturnedBytes: 0 }) })]);
    renderHistory();
    await expand();
    expect(screen.queryByRole('button', { name: 'Check pinned snapshots' })).toBeNull();
    expect(screen.queryByText(PIN_CHECK_UNRECORDED)).toBeNull();
  });

  it('lists through the Gate, then prunes in place through the review sheet', async () => {
    await serve([checkable()]);
    renderHistory();
    await expand();
    const calls = (name: string) => vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === name);
    fireEvent.click(screen.getByRole('button', { name: 'Check pinned snapshots' }));
    const card = await screen.findByRole('region', { name: `Gate: ${PIN_CHECK_TITLE}` });
    expect(calls('list_snapshots')).toHaveLength(0);
    await act(async () =>
      fireEvent.click(within(card).getByRole('button', { name: 'Authenticate' })),
    );
    expect(calls('list_snapshots')).toEqual([['list_snapshots', { volumeId: VOLUME_ID }]]);

    const panel = await screen.findByRole('region', { name: 'Pinned by snapshots' });
    expect(panel).toHaveTextContent(formatBytes(4_000_000_000));
    fireEvent.click(within(panel).getByRole('button', { name: 'Include snapper:root/412' }));
    await act(async () =>
      fireEvent.click(within(panel).getByRole('button', { name: 'Prune selected' })),
    );
    expect(calls('build_plan')[0]?.[1]).toEqual({ selection: ['snapper:root/412'], moves: [] });
    expect(screen.getByRole('dialog')).toBeInTheDocument();
  });

  it('goes back to the button after Skip, listing nothing', async () => {
    await serve([checkable()]);
    renderHistory();
    await expand();
    fireEvent.click(screen.getByRole('button', { name: 'Check pinned snapshots' }));
    const card = await screen.findByRole('region', { name: `Gate: ${PIN_CHECK_TITLE}` });
    fireEvent.click(within(card).getByRole('button', { name: 'Skip' }));
    expect(screen.getByText('Skipped')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Check pinned snapshots' })).toBeEnabled();
    expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === 'list_snapshots')).toBe(false);
  });

  it("asks for the Run's Volume to be shown before checking another", async () => {
    await serve([checkable()]);
    renderHistory({ ...shownVolume, uuid: 'another-volume' });
    await expand();
    expect(
      screen.getByText(
        "Choose / in the Volume picker to check this Run's snapshots: Leteo reviews the Volume it shows.",
      ),
    ).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Check pinned snapshots' })).toBeNull();
  });
});
