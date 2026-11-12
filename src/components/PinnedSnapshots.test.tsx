import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { formatBytes } from '../lib/format';
import type { Plan, RunReport, Step } from '../lib/run';
import type { CategoryResult, ScanItem, SnapshotMeta } from '../lib/scan';
import type { QuotaState, SnapshotsOutcome } from '../lib/snapshots';
import type { Volume } from '../lib/volumes';
import { PINNED_NEEDS_QUOTAS } from '../state/pinned';
import { getSelection, resetSelection } from '../state/selection';
import {
  authenticateListing,
  QUOTAS_INCONSISTENT,
  QUOTAS_UNREAD,
  resetSnapshots,
} from '../state/snapshots';
import { PinnedSnapshots } from './PinnedSnapshots';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();

// Local wall-clock dates, so every case holds in any time zone.
const startedAt = new Date(2026, 9, 14, 18, 3, 10).getTime();
const NOT_YET_RETURNED = 3_000_000_000;

const volume: Volume = {
  uuid: 'volume-uuid',
  fsType: 'btrfs',
  encrypted: false,
  sizeBytes: 500_000_000_000,
  usedBytes: 200_000_000_000,
  availBytes: 275_000_000_000,
  mounts: [
    { target: '/', fsroot: '/@', subvolume: '/@', options: ['rw'] },
    { target: '/home', fsroot: '/@home', subvolume: '/@home', options: ['rw'] },
  ],
  containsHome: true,
};

function step(id: number, paths: string[]): Step {
  return {
    id,
    title: paths.join(', '),
    category: 'system-apps',
    itemIds: [id],
    itemPaths: paths,
    display: `rm -rf -- ${paths.join(' ')}`,
    kind: { kind: 'user-command', argv: ['rm', '-rf', '--', ...paths] },
    needsRoot: false,
    expectedBytes: 1024,
    dependsOn: [],
  };
}

const plan: Plan = {
  fingerprint: 'a1b2c3d4e5f60718',
  steps: [step(1, ['/var/log/journal/x']), step(2, ['/home/ana/.cache/uv'])],
};

function runReport(notYetReturnedBytes: number | null): RunReport {
  return {
    steps: plan.steps.map((s) => ({
      step: s.id,
      outcome: { outcome: 'done' },
      deletedBytes: 1024,
    })),
    reconciliation: {
      deletedBytes: 2048,
      movedBytes: 0,
      availBeforeBytes: 1000,
      availAfterBytes: null,
      gainedBytes: null,
      notYetReturnedBytes,
      measuredAt: Math.floor(startedAt / 1000) + 5,
      mayStillBeSettling: false,
      mayBeCompressed: false,
    },
  };
}

function snapshotItem(
  meta: Omit<SnapshotMeta, 'preNumber'>,
  sizeBytes: number | null,
  unavailable: string | null = null,
): ScanItem {
  const path = `snapper:${meta.config}/${meta.number}`;
  return {
    path,
    category: 'snapshots',
    safety: 'your-call',
    clean: {
      kind: 'privileged',
      op: { op: 'snapper-delete', config: meta.config, ids: [meta.number] },
    },
    sizeBytes: sizeBytes ?? 0,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'snapper',
    label: 'Snapper snapshot',
    recurrenceTip: null,
    note: null,
    unavailable,
    preselected: false,
    protected: false,
    sizeComplete: sizeBytes !== null,
    command: `/usr/bin/snapper --config ${meta.config} delete ${meta.number}`,
    snapshot: { ...meta, preNumber: null },
  };
}

const ROOT_412: Omit<SnapshotMeta, 'preNumber'> = {
  config: 'root',
  number: 412,
  kind: 'pre',
  date: '2026-09-12 08:41:07',
  description: 'pacman -Syu',
  cleanup: 'number',
};
const ROOT_416: Omit<SnapshotMeta, 'preNumber'> = {
  config: 'root',
  number: 416,
  kind: 'single',
  date: '2026-09-28 00:00:01',
  description: 'nightly',
  cleanup: 'timeline',
};
const HOME_7: Omit<SnapshotMeta, 'preNumber'> = {
  config: 'home',
  number: 7,
  kind: 'single',
  date: '2026-10-01 12:30:00',
  description: 'before cleanup',
  cleanup: 'manual',
};
// Taken after the Run started, so it may not pin what the Run deleted.
const ROOT_430: Omit<SnapshotMeta, 'preNumber'> = {
  config: 'root',
  number: 430,
  kind: 'single',
  date: '2026-10-14 18:03:11',
  description: 'after the Run',
  cleanup: 'timeline',
};

function snapperOutcome(items: ScanItem[], quotas: QuotaState): SnapshotsOutcome {
  const category: CategoryResult = {
    id: 'snapper',
    category: 'snapshots',
    label: 'Snapper snapshots',
    items,
    readings: [],
    totalBytes: items.reduce((total, item) => total + item.sizeBytes, 0),
    error: null,
    denied: null,
  };
  return {
    state: 'listed',
    view: {
      source: 'snapper',
      category,
      failed: [],
      quotas,
      configs: [
        { config: 'home', subvolume: '/home' },
        { config: 'root', subvolume: '/' },
      ],
    },
  };
}

/** Serves `outcome` for `list_snapshots` and lists the snapshots through the store. */
async function listed(outcome: SnapshotsOutcome): Promise<void> {
  vi.mocked(invoke).mockImplementation(async (cmd, args) =>
    cmd === 'list_snapshots' ? outcome : defaultInvoke?.(cmd, args),
  );
  await act(async () => authenticateListing());
}

const onPrune = vi.fn();

function renderPanel(notYetReturnedBytes: number | null = NOT_YET_RETURNED) {
  render(
    <PinnedSnapshots
      plan={plan}
      report={runReport(notYetReturnedBytes)}
      startedAt={startedAt}
      volume={volume}
      onPrune={onPrune}
    />,
  );
  return screen.getByRole('region', { name: 'Pinned by snapshots' });
}

function rows(panel: HTMLElement): HTMLElement[] {
  return within(panel).getAllByRole('listitem');
}

function holds(row: HTMLElement): string {
  return row.querySelector('.pinned-snapshots__holds')?.textContent ?? '';
}

describe('PinnedSnapshots', () => {
  afterEach(() => {
    act(() => {
      resetSnapshots();
      resetSelection();
    });
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
    onPrune.mockClear();
  });

  it('shows nothing before the snapshots are listed', () => {
    render(
      <PinnedSnapshots
        plan={plan}
        report={runReport(NOT_YET_RETURNED)}
        startedAt={startedAt}
        volume={volume}
        onPrune={onPrune}
      />,
    );
    expect(screen.queryByRole('region', { name: 'Pinned by snapshots' })).toBeNull();
  });

  it('lists the covering snapshots taken before the Run, by config then number', async () => {
    await listed(
      snapperOutcome(
        [ROOT_416, ROOT_430, HOME_7, ROOT_412].map((meta) => snapshotItem(meta, 1_000_000)),
        { state: 'on', inconsistent: false },
      ),
    );
    const panel = renderPanel();
    expect(
      rows(panel).map((row) => row.querySelector('.pinned-snapshots__path')?.textContent),
    ).toEqual(['snapper:home/7', 'snapper:root/412', 'snapper:root/416']);
    const first = rows(panel)[0];
    if (!first) throw new Error('no row');
    expect(within(first).getByText('2026-10-01 12:30:00')).toHaveClass('mono');
    expect(first).toHaveTextContent('before cleanup');
  });

  it('shows each exclusive size with quotas on, and may pin this when a size is incomplete', async () => {
    await listed(
      snapperOutcome([snapshotItem(ROOT_412, 1_500_000_000), snapshotItem(ROOT_416, null)], {
        state: 'on',
        inconsistent: false,
      }),
    );
    const panel = renderPanel();
    const [complete, partial] = rows(panel);
    if (!complete || !partial) throw new Error('missing rows');
    expect(holds(complete)).toBe(formatBytes(1_500_000_000));
    expect(within(complete).queryByText('may pin this')).toBeNull();
    expect(holds(partial)).toBe('may pin this');
    expect(panel).not.toHaveTextContent(PINNED_NEEDS_QUOTAS);
    expect(panel).not.toHaveTextContent(QUOTAS_UNREAD);
    expect(panel).not.toHaveTextContent(QUOTAS_INCONSISTENT);
  });

  it('says the sizes may be stale when quotas are inconsistent', async () => {
    await listed(
      snapperOutcome([snapshotItem(ROOT_412, 1_500_000_000)], { state: 'on', inconsistent: true }),
    );
    const panel = renderPanel();
    expect(panel).toHaveTextContent(QUOTAS_INCONSISTENT);
    expect(holds(rows(panel)[0] as HTMLElement)).toBe(formatBytes(1_500_000_000));
  });

  it('shows no size, the total and why with quotas off', async () => {
    await listed(
      snapperOutcome([snapshotItem(ROOT_412, null), snapshotItem(HOME_7, null)], { state: 'off' }),
    );
    const panel = renderPanel();
    for (const row of rows(panel)) {
      expect(holds(row)).toBe('may pin this');
      expect(row).not.toHaveTextContent(/\d+(\.\d+)? (B|kB|MB|GB|TB)\b/);
    }
    expect(panel).toHaveTextContent(formatBytes(NOT_YET_RETURNED));
    expect(panel).toHaveTextContent(PINNED_NEEDS_QUOTAS);
  });

  it.each<QuotaState>([
    { state: 'unread' },
    { state: 'failed', stderr: '/: ERROR: can not list qgroups' },
  ])('shows no size, the total and that quotas were not read when $state', async (quotas) => {
    await listed(snapperOutcome([snapshotItem(ROOT_412, null)], quotas));
    const panel = renderPanel();
    for (const row of rows(panel)) expect(holds(row)).toBe('may pin this');
    expect(panel).toHaveTextContent(formatBytes(NOT_YET_RETURNED));
    expect(panel).toHaveTextContent(QUOTAS_UNREAD);
    expect(panel).not.toHaveTextContent(PINNED_NEEDS_QUOTAS);
  });

  it('reads a missing total as not measured, never 0', async () => {
    await listed(snapperOutcome([snapshotItem(ROOT_412, null)], { state: 'off' }));
    const panel = renderPanel(null);
    expect(panel).toHaveTextContent('not measured');
    expect(panel).not.toHaveTextContent(formatBytes(0));
  });

  it('pre-selects nothing and keeps Prune selected disabled', async () => {
    await listed(
      snapperOutcome(
        [ROOT_412, ROOT_416, HOME_7].map((meta) => snapshotItem(meta, null)),
        { state: 'off' },
      ),
    );
    const panel = renderPanel();
    const toggles = rows(panel).map((row) => within(row).getByRole('button'));
    expect(toggles).toHaveLength(3);
    for (const toggle of toggles) {
      expect(toggle).toHaveAttribute('aria-pressed', 'false');
      expect(toggle.getAttribute('aria-label')).toMatch(/^Include snapper:/);
    }
    expect(within(panel).getByText('0 selected')).toBeInTheDocument();
    expect(within(panel).getByRole('button', { name: 'Prune selected' })).toBeDisabled();
  });

  it('disables an unavailable row and describes it by its reason', async () => {
    const reason = 'Snapper marks this snapshot as in use, so it cannot be removed.';
    await listed(
      snapperOutcome([snapshotItem(ROOT_412, null), snapshotItem(ROOT_416, null, reason)], {
        state: 'off',
      }),
    );
    const panel = renderPanel();
    const toggle = within(panel).getByRole('button', { name: 'Include snapper:root/416' });
    expect(toggle).toBeDisabled();
    expect(toggle).toHaveAccessibleDescription(reason);
    expect(within(panel).getByRole('button', { name: 'Include snapper:root/412' })).toBeEnabled();
  });

  it('prunes exactly the selected snapshots, in row order, without the shared selection', async () => {
    await listed(
      snapperOutcome(
        [ROOT_412, ROOT_416, HOME_7].map((meta) => snapshotItem(meta, null)),
        { state: 'off' },
      ),
    );
    const panel = renderPanel();
    fireEvent.click(within(panel).getByRole('button', { name: 'Include snapper:root/416' }));
    fireEvent.click(within(panel).getByRole('button', { name: 'Include snapper:home/7' }));
    expect(within(panel).getByRole('button', { name: 'Exclude snapper:root/416' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(within(panel).getByText('2 selected')).toBeInTheDocument();
    expect(getSelection().size).toBe(0);

    const prune = within(panel).getByRole('button', { name: 'Prune selected' });
    expect(prune).toBeEnabled();
    fireEvent.click(prune);
    expect(onPrune).toHaveBeenCalledTimes(1);
    expect(onPrune).toHaveBeenCalledWith(['snapper:home/7', 'snapper:root/416']);
  });

  it('takes a snapshot back out of the selection', async () => {
    await listed(snapperOutcome([snapshotItem(ROOT_412, null)], { state: 'off' }));
    const panel = renderPanel();
    fireEvent.click(within(panel).getByRole('button', { name: 'Include snapper:root/412' }));
    fireEvent.click(within(panel).getByRole('button', { name: 'Exclude snapper:root/412' }));
    expect(within(panel).getByRole('button', { name: 'Prune selected' })).toBeDisabled();
  });

  it('says snapper did not list, and offers no Prune, for a btrfs listing', async () => {
    await listed({
      state: 'listed',
      view: {
        source: 'btrfs',
        filesystems: [
          {
            mount: '/',
            uuid: 'volume-uuid',
            listing: { state: 'listed', subvolumes: [{ id: 256, path: '.snapshots/1/snapshot' }] },
          },
        ],
      },
    });
    const panel = renderPanel();
    expect(panel).toHaveTextContent(/snapper did not list/i);
    expect(within(panel).queryByRole('button', { name: 'Prune selected' })).toBeNull();
    expect(within(panel).queryAllByRole('listitem')).toHaveLength(0);
  });

  it('says no snapshot was taken before this Run when none covers it', async () => {
    await listed(snapperOutcome([snapshotItem(ROOT_430, null)], { state: 'off' }));
    const panel = renderPanel();
    expect(panel).toHaveTextContent(/no snapper snapshot was taken before this Run/i);
    expect(within(panel).queryByRole('button', { name: 'Prune selected' })).toBeNull();
    expect(within(panel).queryAllByRole('listitem')).toHaveLength(0);
  });
});
