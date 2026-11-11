import { fireEvent, render, screen, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import type { AuditEntry } from '../lib/audit';
import { formatDate } from '../lib/format';
import type { RunRecord } from '../lib/history';
import { PrivilegedActions } from './PrivilegedActions';

/* Unix seconds for a local wall-clock time, so the expected date holds in any time zone. */
function localSecs(year: number, month: number, day: number, hour: number, minute: number) {
  return new Date(year, month - 1, day, hour, minute).getTime() / 1000;
}

/** A Run between `startedAt` and `endedAt`; only its window matters to the link. */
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
      gainedBytes: 0,
      notYetReturnedBytes: 0,
      measuredAt: endedAt,
      mayStillBeSettling: false,
      mayBeCompressed: false,
    },
  };
}

function entry(overrides: Partial<AuditEntry> = {}): AuditEntry {
  return {
    timestamp: localSecs(2026, 10, 5, 18, 44),
    pkexecUid: 1000,
    op: 'paccache-trim',
    args: '{"keep":1,"keepUninstalled":0}',
    argv: [
      ['/usr/bin/paccache', '-r', '-k', '1'],
      ['/usr/bin/paccache', '-r', '-u', '-k', '0'],
    ],
    statuses: [0, 0],
    result: 'ok',
    exit: 0,
    durationMs: 1840,
    reason: null,
    ...overrides,
  };
}

const START = localSecs(2026, 10, 5, 18, 40);
const RUN = run(START, START + 600);

/* The helper's run line, a failure killed by a signal, a refusal and unparsed input. */
const ENTRIES: AuditEntry[] = [
  entry(),
  entry({
    timestamp: localSecs(2026, 9, 30, 20, 38),
    op: 'journal-vacuum',
    args: '{"maxSize":"500M"}',
    argv: [['/usr/bin/journalctl', '--vacuum-size=500M']],
    statuses: [null],
    result: 'failed',
    exit: 5,
    reason: 'journalctl was killed by signal 9',
  }),
  entry({
    timestamp: localSecs(2026, 9, 7, 19, 15),
    op: 'remove-orphans',
    args: '{"packages":["qt5-tools","python-pyqt5"]}',
    argv: null,
    statuses: [],
    result: 'refused',
    exit: 3,
    reason: 'python-pyqt5 is no longer an orphan',
  }),
  entry({
    timestamp: localSecs(2026, 8, 17, 22, 2),
    op: null,
    args: null,
    argv: null,
    statuses: [],
    result: 'refused',
    exit: 2,
    reason: 'input is not valid JSON',
  }),
];

function show(
  props: Partial<{
    entries: AuditEntry[] | null;
    failure: string | null;
    runs: RunRecord[];
  }> = {},
) {
  const onRetry = vi.fn();
  const onShowRun = vi.fn();
  render(
    <PrivilegedActions
      entries={props.entries === undefined ? ENTRIES : props.entries}
      failure={props.failure ?? null}
      onRetry={onRetry}
      runs={props.runs ?? [RUN]}
      onShowRun={onShowRun}
    />,
  );
  const aside = screen.getByRole('complementary', { name: 'Privileged actions' });
  return { aside, onRetry, onShowRun };
}

function items(aside: HTMLElement) {
  return within(within(aside).getByRole('list')).getAllByRole('listitem');
}

describe('PrivilegedActions', () => {
  it('lists one item per entry, each with its time, op, argv, statuses, exit, uid and result', () => {
    const { aside } = show();
    const rows = items(aside);
    expect(rows).toHaveLength(ENTRIES.length);

    const [ok, failed, refused, unparsed] = rows;
    expect(ok).toHaveTextContent(formatDate(ENTRIES[0].timestamp));
    expect(ok).toHaveTextContent('paccache-trim');
    expect(within(ok).getByText('{"keep":1,"keepUninstalled":0}').tagName).toBe('CODE');
    expect(within(ok).getByText('/usr/bin/paccache -r -k 1').tagName).toBe('CODE');
    expect(within(ok).getByText('/usr/bin/paccache -r -u -k 0').tagName).toBe('CODE');
    expect(within(ok).getByText('ok')).toBeInTheDocument();
    expect(ok).toHaveTextContent('statuses 0, 0');
    expect(ok).toHaveTextContent('exit 0');
    expect(ok).toHaveTextContent('uid 1000');

    expect(within(failed).getByText('failed')).toBeInTheDocument();
    expect(failed).toHaveTextContent('status signal');
    expect(failed).toHaveTextContent('exit 5');
    expect(failed).toHaveTextContent('journalctl was killed by signal 9');

    expect(within(refused).getByText('refused')).toBeInTheDocument();
    expect(refused).toHaveTextContent('remove-orphans');
    expect(refused).toHaveTextContent('exit 3');
    expect(refused).toHaveTextContent('python-pyqt5 is no longer an orphan');
    expect(refused).not.toHaveTextContent('status');
    // Only the args are code: a refusal built no argv.
    expect(within(refused).getAllByText((_, el) => el?.tagName === 'CODE')).toHaveLength(1);

    expect(unparsed).toHaveTextContent('unparsed input');
    expect(within(unparsed).queryAllByText((_, el) => el?.tagName === 'CODE')).toHaveLength(0);
    expect(unparsed).toHaveTextContent('input is not valid JSON');
  });

  it('renders log text as text, never as markup', () => {
    const { aside } = show({
      entries: [entry({ reason: '<img src=x onerror=alert(1)>', args: '<b>bold</b>' })],
    });
    expect(aside.querySelector('img')).toBeNull();
    expect(aside.querySelector('b')).toBeNull();
    expect(aside).toHaveTextContent('<img src=x onerror=alert(1)>');
    expect(aside).toHaveTextContent('<b>bold</b>');
  });

  it('says why the log can be empty', () => {
    const { aside } = show({ entries: [] });
    expect(within(aside).queryByRole('list')).not.toBeInTheDocument();
    expect(aside).toHaveTextContent('No privileged actions logged');
    expect(aside).toHaveTextContent('A dismissed polkit dialog never starts the helper');
    expect(aside).toHaveTextContent('AppImage');
    expect(aside).toHaveTextContent('before any gated Step has run');
  });

  it('shows a status while the log is read', () => {
    const { aside } = show({ entries: null });
    expect(within(aside).getByRole('status')).toHaveTextContent('Reading the audit log…');
    expect(within(aside).queryByRole('list')).not.toBeInTheDocument();
  });

  it('shows the failure with a Retry that asks again', () => {
    const { aside, onRetry } = show({ entries: null, failure: 'Permission denied (os error 13)' });
    const alert = within(aside).getByRole('alert');
    expect(alert).toHaveTextContent('Permission denied (os error 13)');
    expect(within(aside).queryByRole('status')).not.toBeInTheDocument();
    fireEvent.click(within(alert).getByRole('button', { name: 'Retry' }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it('links an entry to the Run whose window holds it, and says when there is none', () => {
    const other = run(localSecs(2026, 9, 1, 9, 0), localSecs(2026, 9, 1, 9, 10));
    const { aside, onShowRun } = show({
      entries: [
        entry({ timestamp: START + 60 }),
        entry({ timestamp: START + 120, pkexecUid: 1001 }),
        entry({ timestamp: START - 1 }),
      ],
      runs: [other, RUN],
    });
    const [inside, otherUid, outside] = items(aside);
    const name = `Show the Run of ${formatDate(RUN.startedAt)}`;

    fireEvent.click(within(inside).getByRole('button', { name }));
    expect(onShowRun).toHaveBeenCalledTimes(1);
    expect(onShowRun).toHaveBeenCalledWith(RUN);
    expect(onShowRun.mock.calls[0][0]).toBe(RUN);

    // The log is system-wide: another uid's helper run still links, and shows its uid.
    expect(within(otherUid).getByRole('button', { name })).toBeInTheDocument();
    expect(otherUid).toHaveTextContent('uid 1001');

    expect(within(outside).queryByRole('button')).not.toBeInTheDocument();
    expect(outside).toHaveTextContent('No matching Run');
  });
});
