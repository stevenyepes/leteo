import { invoke } from '@tauri-apps/api/core';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { formatBytes } from '../lib/format';
import type { CategoryResult, ScanItem, ScanReport, SnapshotMeta } from '../lib/scan';
import type { QuotaState, SnapshotsOutcome } from '../lib/snapshots';
import { toVolumeOption, type Volume } from '../lib/volumes';
import { PINNED_NEEDS_QUOTAS, type PinSubject } from '../state/pinned';
import { loadCached, resetScan } from '../state/scan';
import { getSelection, resetSelection } from '../state/selection';
import {
  authenticateListing,
  QUOTAS_INCONSISTENT,
  QUOTAS_UNREAD,
  resetSnapshots,
} from '../state/snapshots';
import { AT_MOST_NOTE, PinnedSnapshots } from './PinnedSnapshots';
import { ReviewProvider } from './ReviewHost';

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

// The Run deleted one path under `/` and one under `/home`.
function subjectOf(
  notYetReturnedBytes: number = NOT_YET_RETURNED,
  atMostBytes: number | null = null,
): PinSubject {
  return {
    key: startedAt,
    volumeId: volume.uuid,
    mountPoint: '/',
    mounts: volume.mounts,
    startedAtMs: startedAt,
    deleted: ['/var/log/journal/x', '/home/ana/.cache/uv'],
    notYetReturnedBytes,
    atMostBytes,
  };
}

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

/** Holds a cached report of `report.volume`, so the Volume shown is that one. */
async function showVolume(report: ScanReport = held): Promise<void> {
  vi.mocked(invoke).mockImplementation(async (cmd, args) =>
    cmd === 'load_cached_scan'
      ? { report, staleAfterSecs: 86_400, staleAfterDays: 30 }
      : defaultInvoke?.(cmd, args),
  );
  await act(async () => {
    loadCached(report.volume.uuid);
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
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

/**
 * Shows the Run's Volume, then serves `outcome` for `list_snapshots` and lists the snapshots of
 * `volumeId` through the store.
 */
async function listed(outcome: SnapshotsOutcome, volumeId: string = volume.uuid): Promise<void> {
  await showVolume();
  vi.mocked(invoke).mockImplementation(async (cmd, args) =>
    cmd === 'list_snapshots' ? outcome : defaultInvoke?.(cmd, args),
  );
  await act(async () => authenticateListing(volumeId));
}

const onPrune = vi.fn();

/** The panel under a review host whose Volume shown is `shown`, the Run's by default. */
function renderPanel(
  notYetReturnedBytes: number = NOT_YET_RETURNED,
  shown: Volume = volume,
  atMostBytes: number | null = null,
): HTMLElement {
  render(
    <ReviewProvider volume={toVolumeOption(shown)}>
      <PinnedSnapshots subject={subjectOf(notYetReturnedBytes, atMostBytes)} onPrune={onPrune} />
    </ReviewProvider>,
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
      resetScan();
    });
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
    onPrune.mockClear();
  });

  it('shows nothing before the snapshots are listed', () => {
    render(<PinnedSnapshots subject={subjectOf()} onPrune={onPrune} />);
    expect(screen.queryByRole('region', { name: 'Pinned by snapshots' })).toBeNull();
  });

  it("shows nothing for a listing placed on another Volume than the Run's", async () => {
    await listed(snapperOutcome([snapshotItem(ROOT_412, null)], { state: 'off' }), 'elsewhere');
    render(<PinnedSnapshots subject={subjectOf()} onPrune={onPrune} />);
    expect(screen.queryByRole('region', { name: 'Pinned by snapshots' })).toBeNull();
  });

  it("holds Prune and says why while another Volume than the Run's is shown", async () => {
    await listed(snapperOutcome([snapshotItem(ROOT_412, null)], { state: 'off' }));
    // Another Volume is picked, with no cached Scan to replace the held report.
    const panel = renderPanel(NOT_YET_RETURNED, { ...volume, uuid: 'other-uuid' });
    fireEvent.click(within(panel).getByRole('button', { name: 'Include snapper:root/412' }));
    expect(panel).toHaveTextContent(
      'Choose / in the Volume picker to prune these snapshots: Leteo reviews the Volume it shows.',
    );
    expect(within(panel).getByRole('button', { name: 'Prune selected' })).toBeDisabled();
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

  it('shows the most snapshots can hold, and why, only when the Run measured it', async () => {
    await listed(snapperOutcome([snapshotItem(ROOT_412, null)], { state: 'off' }));
    const panel = renderPanel(NOT_YET_RETURNED, volume, 660_000_000);
    expect(panel).toHaveTextContent('Snapshots can hold at most');
    expect(panel).toHaveTextContent(formatBytes(660_000_000));
    expect(panel).toHaveTextContent(AT_MOST_NOTE);
    cleanup();
    const unknown = renderPanel();
    expect(unknown).not.toHaveTextContent('Snapshots can hold at most');
    expect(unknown).not.toHaveTextContent(AT_MOST_NOTE);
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
