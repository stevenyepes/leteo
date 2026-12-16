import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { formatBytes } from '../lib/format';
import type { RunRecord } from '../lib/history';
import type { Plan } from '../lib/run';
import type { CategoryResult, ScanItem, ScanReport, SnapshotMeta } from '../lib/scan';
import type { ListingGate, QuotaState, SnapshotsOutcome } from '../lib/snapshots';
import { resetRun } from '../state/run';
import { beginScan, getScan, loadCached, mergeCategory, resetScan } from '../state/scan';
import { getSelection, resetSelection } from '../state/selection';
import { authenticateListing, resetSnapshots } from '../state/snapshots';
import appCss from '../styles/app.css?raw';
import { ReviewProvider } from './ReviewHost';
import { ReviewSheet } from './ReviewSheet';
import { CACHED_REST, Snapshots } from './Snapshots';
import type { VolumeOption } from './VolumePicker';

const volume: VolumeOption = {
  id: 'volume-uuid',
  mountPoint: '/',
  fsType: 'btrfs',
  encrypted: false,
  used: '200 GB',
  free: '275 GB',
};
const navigate = vi.fn();
const defaultInvoke = vi.mocked(invoke).getMockImplementation();

const HOUR_SECS = 3_600;
const QUOTAS_OFF_NOTE = 'Sizes need btrfs quotas, which Leteo does not enable.';
const QUOTAS_UNREAD_NOTE = 'Leteo could not read the btrfs quotas, so sizes are not shown.';
const QUOTAS_INCONSISTENT_NOTE =
  'btrfs marks its quota numbers inconsistent, so sizes may be stale.';

function snapshotItem(meta: Omit<SnapshotMeta, 'preNumber'>, sizeBytes: number | null): ScanItem {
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
    unavailable: null,
    preselected: false,
    protected: false,
    sizeComplete: sizeBytes !== null,
    command: `/usr/bin/snapper --config ${meta.config} delete ${meta.number}`,
    snapshot: { ...meta, preNumber: null },
  };
}

const ROWS: readonly Omit<SnapshotMeta, 'preNumber'>[] = [
  {
    config: 'root',
    number: 412,
    kind: 'pre',
    date: '2026-09-12 08:41:07',
    description: 'pacman -Syu',
    cleanup: 'number',
  },
  {
    config: 'root',
    number: 416,
    kind: 'single',
    date: '2026-09-28 00:00:01',
    description: 'nightly',
    cleanup: 'timeline',
  },
  {
    config: 'home',
    number: 7,
    kind: 'single',
    date: '2026-10-01 12:30:00',
    description: 'before cleanup',
    cleanup: 'manual',
  },
];

const SIZES = [1_500_000_000, 250_000_000, 42_000_000];

function snapperOutcome(quotas: QuotaState): SnapshotsOutcome {
  return listedOutcome(
    ROWS.map((meta, index) =>
      snapshotItem(meta, quotas.state === 'on' ? (SIZES[index] ?? 0) : null),
    ),
    quotas,
  );
}

function listedOutcome(items: ScanItem[], quotas: QuotaState): SnapshotsOutcome {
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
      configs: [{ config: 'root', subvolume: '/' }],
    },
  };
}

const scan: ScanReport = {
  volume: {
    uuid: volume.id,
    fsType: 'btrfs',
    encrypted: false,
    sizeBytes: 500_000_000_000,
    usedBytes: 200_000_000_000,
    availBytes: 275_000_000_000,
    mounts: [{ target: '/', fsroot: '/@', subvolume: '@', options: ['rw'] }],
    containsHome: true,
  },
  categories: [],
  denied: [],
  unclaimedBytes: 0,
  durationMs: 900,
  scannedAt: Math.floor(Date.now() / 1000),
  snapperConfigured: true,
  pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
};

/**
 * Completes a Scan of the Volume with `report` through `start_scan`, and serves `listing` for
 * `list_snapshots`: Rust lists snapshots only into a Scan it ran since it started.
 */
async function completeScan(
  listing: () => Promise<SnapshotsOutcome>,
  report: ScanReport = scan,
): Promise<void> {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'start_scan') return { outcome: 'completed', report };
    if (cmd === 'list_snapshots') return listing();
    return defaultInvoke?.(cmd, args);
  });
  await act(async () => beginScan(volume.id));
}

/**
 * Serves the cached Scan of the Volume and loads it; no Scan runs. `listing` answers
 * `list_snapshots`, which Rust places on a Volume it reads fresh, not on the cache.
 */
async function loadCachedScan(
  listing: () => Promise<SnapshotsOutcome> = async () => snapperOutcome({ state: 'off' }),
): Promise<void> {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'load_cached_scan')
      return { report: scan, staleAfterSecs: 24 * HOUR_SECS, staleAfterDays: 14 };
    if (cmd === 'list_snapshots') return listing();
    return defaultInvoke?.(cmd, args);
  });
  await act(async () => loadCached(volume.id));
}

/** A recorded Run on the Volume, started `startedAt` (local time), that left space not yet returned. */
function pinningRecord(startedAt: Date, overrides: Partial<RunRecord> = {}): RunRecord {
  const secs = Math.floor(startedAt.getTime() / 1000);
  return {
    schemaVersion: 1,
    id: `${secs}-1-0`,
    startedAt: secs,
    endedAt: secs + 40,
    volume: {
      uuid: volume.id,
      fsType: 'btrfs',
      mountPoint: '/',
      mounts: [{ target: '/', subvolume: '@' }],
    },
    fingerprint: '00000000000000ff',
    plannedSteps: [
      {
        step: 1,
        title: 'Journal',
        display: 'rm -rf -- /var/log/journal/x',
        expectedBytes: 1024,
        gated: false,
        destination: null,
        deletedPaths: ['/var/log/journal/x'],
      },
    ],
    steps: [{ step: 1, outcome: { outcome: 'done' }, deletedBytes: 1024 }],
    reconciliation: {
      deletedBytes: 3_000_000_000,
      movedBytes: 0,
      availBeforeBytes: 1000,
      availAfterBytes: 1000,
      gainedBytes: 0,
      notYetReturnedBytes: 3_000_000_000,
      measuredAt: secs + 40,
      mayStillBeSettling: false,
      mayBeCompressed: false,
    },
    snapperConfigured: true,
    ...overrides,
  };
}

/** Serves `records` for `list_runs` on top of whatever is served now. */
function serveRuns(records: RunRecord[]): void {
  const serve = vi.mocked(invoke).getMockImplementation();
  vi.mocked(invoke).mockImplementation(async (cmd, args) =>
    cmd === 'list_runs' ? records : serve?.(cmd, args),
  );
}

function listCalls(): number {
  return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'list_snapshots').length;
}

/** The List snapshots Gate card, once Rust's description of it has arrived. */
function gateCard(): Promise<HTMLElement> {
  return screen.findByRole('region', { name: 'Gate: List snapshots' });
}

async function authenticate() {
  const gate = await gateCard();
  await act(async () => {
    fireEvent.click(within(gate).getByRole('button', { name: 'Authenticate' }));
  });
}

// The body of the app.css rule whose selector list names `selector`.
function cssBody(selector: string): string {
  const css = appCss.replace(/\/\*[\s\S]*?\*\//g, '');
  for (const [, selectors, body] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (selectors.split(',').some((part) => part.trim() === selector)) return body;
  }
  throw new Error(`app.css has no rule for ${selector}`);
}

function head(): string[] {
  const table = screen.getByRole('region', { name: 'Snapshots' });
  const row = table.querySelector('.category-table__head');
  return [...(row?.children ?? [])].map((cell) => cell.textContent ?? '');
}

function row(path: string): HTMLElement {
  const toggle = screen.getByRole('button', { name: `Include ${path}` });
  const item = toggle.closest('li');
  if (!item) throw new Error(`no row for ${path}`);
  return item;
}

describe('Snapshots', () => {
  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
      resetRun();
      resetSnapshots();
    });
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
    navigate.mockClear();
  });

  it('shows the no-Scan state, and no List snapshots, without a stored Scan', () => {
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('heading', { level: 1, name: 'Snapshots' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'No Scan yet' })).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Gate: List snapshots' })).toBeNull();
    expect(listCalls()).toBe(0);
  });

  it('shows the List snapshots Gate and lists nothing before Authenticate', async () => {
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    const gate = await gateCard();
    const lines = [...gate.querySelectorAll('.run-gate__line')].map((line) => line.textContent);
    expect(lines).toEqual([
      '$ /usr/bin/pkexec --disable-internal-agent /usr/lib/leteo/leteo-helper',
      'op {"op":"snapshot-list"}',
      'op {"op":"qgroup-show"}',
    ]);
    expect(gate).toHaveTextContent('skips this listing;');
    expect(gate).not.toHaveTextContent(/\bStep\b/);
    expect(within(gate).getByRole('button', { name: 'Skip' })).toBeEnabled();
    expect(within(gate).getByRole('button', { name: 'Authenticate' })).toBeEnabled();
    expect(screen.queryByRole('heading', { name: 'No snapshots found' })).toBeNull();
    expect(listCalls()).toBe(0);
  });

  it('shows the launch and ops Rust describes, not a copy of them', async () => {
    const described: ListingGate = {
      launch: ['/opt/leteo/bin/pkexec', '--disable-internal-agent', '/opt/leteo/helper'],
      ops: [{ op: 'qgroup-show' }],
    };
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    const serve = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd, args) =>
      cmd === 'snapshot_listing_gate' ? described : serve?.(cmd, args),
    );
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    const gate = await gateCard();
    const lines = [...gate.querySelectorAll('.run-gate__line')].map((line) => line.textContent);
    expect(lines).toEqual([
      '$ /opt/leteo/bin/pkexec --disable-internal-agent /opt/leteo/helper',
      'op {"op":"qgroup-show"}',
    ]);
    expect(gate).not.toHaveTextContent('/usr/lib/leteo/leteo-helper');
  });

  it('holds Authenticate until the Gate is described', async () => {
    let answer: (gate: ListingGate) => void = () => {};
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    const serve = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation((cmd, args) =>
      cmd === 'snapshot_listing_gate'
        ? new Promise((resolve) => {
            answer = resolve;
          })
        : (serve?.(cmd, args) ?? Promise.resolve()),
    );
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    expect(screen.getByText('Reading what root will run…')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Authenticate' })).toBeNull();
    await act(async () =>
      answer({
        launch: ['/usr/bin/pkexec', '--disable-internal-agent', '/usr/lib/leteo/leteo-helper'],
        ops: [{ op: 'snapshot-list' }, { op: 'qgroup-show' }],
      }),
    );
    expect(screen.getByRole('button', { name: 'Authenticate' })).toBeEnabled();
    expect(listCalls()).toBe(0);
  });

  it('shows a Gate that cannot be described as an alert, with no Authenticate', async () => {
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    const serve = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'snapshot_listing_gate') throw 'the helper path is unknown';
      return serve?.(cmd, args);
    });
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('The helper path is unknown');
    expect(screen.queryByRole('region', { name: 'Gate: List snapshots' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Authenticate' })).toBeNull();
    expect(listCalls()).toBe(0);
  });

  it('offers the Gate on a cached report and lists onto the Volume shown', async () => {
    await loadCachedScan();
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    expect(listCalls()).toBe(0);
    await authenticate();
    expect(invoke).toHaveBeenCalledWith('list_snapshots', { volumeId: volume.id });
    expect(screen.getAllByRole('button', { name: /^Include / })).toHaveLength(3);
    // Only the snapshots just listed may enter a Plan: one line says so, with a Scan beside it.
    expect(screen.getByText(CACHED_REST)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Go to Overview' })).toBeNull();
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Scan' }));
    });
    expect(invoke).toHaveBeenCalledWith(
      'start_scan',
      expect.objectContaining({ volumeId: volume.id }),
    );
  });

  it('reviews only the selected snapshots after a listing on a cached report', async () => {
    await loadCachedScan();
    render(
      <ReviewProvider volume={volume}>
        <Snapshots volume={volume} onNavigate={navigate} />
      </ReviewProvider>,
    );
    await authenticate();
    const review = screen.getByRole('button', { name: 'Review 0 snapshots' });
    expect(review).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: 'Include snapper:root/412' }));
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Review 1 snapshot' }));
    });
    const builds = vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'build_plan');
    expect(builds).toEqual([['build_plan', { selection: ['snapper:root/412'], moves: [] }]]);
  });

  it('draws no cached-Scan line after a Scan run this session', async () => {
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    expect(screen.queryByText(CACHED_REST)).toBeNull();
  });

  it('offers the Gate again for a listing placed on another Volume', async () => {
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    await act(async () => authenticateListing('another-volume'));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    expect(await gateCard()).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /^Include / })).toBeNull();
  });

  it("marks the snapshots that may pin a recorded Run's space and shows its total", async () => {
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    serveRuns([pinningRecord(new Date(2026, 8, 20, 10, 0, 0))]);
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    expect(head()).toContain('Pins');
    // root/412 was taken before the Run, of `/`; root/416 after it; home/7 covers no deleted path.
    expect(within(row('snapper:root/412')).getByText('may pin this')).toBeInTheDocument();
    expect(within(row('snapper:root/416')).queryByText('may pin this')).toBeNull();
    expect(within(row('snapper:home/7')).queryByText('may pin this')).toBeNull();
    const note = screen.getByText(/not yet returned on this Volume when it ended/);
    expect(note).toHaveTextContent(formatBytes(3_000_000_000));
    expect(note).toHaveTextContent('had');
    expect(note).toHaveTextContent('Snapshots marked may pin this were taken before it');
  });

  it('marks nothing for a Run recorded before History kept what the check needs', async () => {
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    const record = pinningRecord(new Date(2026, 8, 20, 10, 0, 0), { snapperConfigured: undefined });
    serveRuns([record]);
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    expect(head()).not.toContain('Pins');
    expect(screen.queryByText('may pin this')).toBeNull();
  });

  it('lists one row per snapshot, with its config, number, type, date, description and cleanup', async () => {
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    expect(listCalls()).toBe(1);
    expect(screen.queryByRole('region', { name: 'Gate: List snapshots' })).toBeNull();
    const table = screen.getByRole('region', { name: 'Snapshots' });
    expect(within(table).getAllByRole('button', { name: /^Include / })).toHaveLength(3);
    for (const meta of ROWS) {
      const cells = [...row(`snapper:${meta.config}/${meta.number}`).children].map(
        (cell) => cell.textContent,
      );
      for (const value of [
        meta.config,
        String(meta.number),
        meta.kind,
        meta.date,
        meta.description,
        meta.cleanup,
      ]) {
        expect(cells).toContain(value);
      }
    }
    for (const toggle of within(table).getAllByRole('button', { name: /^Include / })) {
      expect(toggle).toHaveAttribute('aria-pressed', 'false');
    }
  });

  it('groups the rows by config', async () => {
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    fireEvent.click(
      within(screen.getByRole('group', { name: 'Group by' })).getByRole('button', {
        name: 'Config',
      }),
    );
    const root = screen.getByRole('list', { name: 'root' });
    const home = screen.getByRole('list', { name: 'home' });
    expect(within(root).getAllByRole('listitem')).toHaveLength(2);
    expect(within(home).getAllByRole('listitem')).toHaveLength(1);
  });

  it('shows each snapshot’s exclusive size with quotas on', async () => {
    await completeScan(async () => snapperOutcome({ state: 'on', inconsistent: false }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    expect(head()).toEqual([
      '',
      'Path',
      'Config',
      'Number',
      'Type',
      'Date',
      'Description',
      'Cleanup',
      'Kind',
      'Share of total',
      'Exclusive',
    ]);
    expect(row('snapper:root/412').querySelector('.category-table__size')).toHaveTextContent(
      '1.5 GB',
    );
    expect(row('snapper:root/416').querySelector('.category-table__size')).toHaveTextContent(
      '250 MB',
    );
    expect(row('snapper:home/7').querySelector('.category-table__size')).toHaveTextContent('42 MB');
    expect(screen.queryByText(QUOTAS_OFF_NOTE)).toBeNull();
  });

  it('shows no size column, and says why, with quotas off', async () => {
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    expect(head()).toEqual([
      '',
      'Path',
      'Config',
      'Number',
      'Type',
      'Date',
      'Description',
      'Cleanup',
      'Kind',
    ]);
    const table = screen.getByRole('region', { name: 'Snapshots' });
    expect(table.querySelector('.category-table__size')).toBeNull();
    expect(table.querySelector('.category-table__share')).toBeNull();
    expect(screen.getByText(QUOTAS_OFF_NOTE)).toBeInTheDocument();
  });

  it('hides the sizes when the quotas could not be read', async () => {
    await completeScan(async () => snapperOutcome({ state: 'unread' }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    const table = screen.getByRole('region', { name: 'Snapshots' });
    expect(table.querySelector('.category-table__size')).toBeNull();
    expect(screen.getByText(/could not read the btrfs quotas/)).toBeInTheDocument();
  });

  it('keeps the sizes but says they may be stale when the quotas are inconsistent', async () => {
    await completeScan(async () => snapperOutcome({ state: 'on', inconsistent: true }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    expect(head()).toContain('Exclusive');
    expect(row('snapper:root/412').querySelector('.category-table__size')).toHaveTextContent(
      '1.5 GB',
    );
    expect(screen.getByText(QUOTAS_INCONSISTENT_NOTE)).toBeInTheDocument();
  });

  it('hides the sizes and shows the stderr when reading the quotas failed', async () => {
    const stderr = 'ERROR: cannot find the qgroup tree';
    await completeScan(async () => snapperOutcome({ state: 'failed', stderr }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    expect(head()).not.toContain('Exclusive');
    const table = screen.getByRole('region', { name: 'Snapshots' });
    expect(table.querySelector('.category-table__size')).toBeNull();
    expect(screen.getByText(QUOTAS_UNREAD_NOTE)).toBeInTheDocument();
    expect(screen.getByText(stderr)).toHaveClass('snapshots__stderr', 'mono');
  });

  it('counts the selected snapshots and says their size is unknown with quotas off', async () => {
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    fireEvent.click(screen.getByRole('button', { name: 'Include snapper:root/412' }));
    fireEvent.click(screen.getByRole('button', { name: 'Include snapper:home/7' }));
    const panel = screen.getByRole('region', { name: 'Selected' });
    expect(panel).toHaveTextContent('2 of 3 Items selected, size unknown');
    expect(panel).not.toHaveTextContent('0 B');
  });

  it('sorts snapshot numbers by value', async () => {
    const numbers = [100, 2, 10];
    await completeScan(async () =>
      listedOutcome(
        numbers.map((number) =>
          snapshotItem(
            { ...(ROWS[0] as Omit<SnapshotMeta, 'preNumber'>), config: 'root', number },
            null,
          ),
        ),
        { state: 'off' },
      ),
    );
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    const table = screen.getByRole('region', { name: 'Snapshots' });
    expect(
      within(table)
        .getAllByRole('button', { name: /^Include / })
        .map((toggle) => toggle.getAttribute('aria-label')),
    ).toEqual(['Include snapper:root/2', 'Include snapper:root/10', 'Include snapper:root/100']);
  });

  it('offers no Age sort or grouping and draws no taken line', async () => {
    await completeScan(async () =>
      listedOutcome(
        ROWS.map((meta) => ({
          ...snapshotItem(meta, null),
          staleness: { kind: 'explicit' as const, at: scan.scannedAt - 3 * 86_400 },
        })),
        { state: 'off' },
      ),
    );
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    for (const group of ['Sort by', 'Group by']) {
      expect(
        within(screen.getByRole('group', { name: group })).queryByRole('button', { name: 'Age' }),
      ).toBeNull();
    }
    const table = screen.getByRole('region', { name: 'Snapshots' });
    expect(table).not.toHaveTextContent(/taken|ago/);
  });

  it('offers no control to enable quotas, rescan or sync', async () => {
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    expect(screen.queryByRole('button', { name: /quota|rescan|sync/i })).toBeNull();
    expect(screen.queryByRole('link', { name: /quota|rescan|sync/i })).toBeNull();
  });

  it('invokes nothing on Skip, and shows the by-you copy in slate', async () => {
    await completeScan(async () => snapperOutcome({ state: 'off' }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await gateCard();
    vi.mocked(invoke).mockClear();
    fireEvent.click(screen.getByRole('button', { name: 'Skip' }));
    expect(vi.mocked(invoke)).not.toHaveBeenCalled();
    expect(screen.queryByRole('region', { name: 'Gate: List snapshots' })).toBeNull();
    const skipped = screen.getByText('Skipped — by you');
    expect(skipped).toHaveClass('snapshots-skipped__text');
    expect(cssBody('.snapshots-skipped__text')).toMatch(/color:\s*var\(--tone-inert\)/);
    expect(screen.queryByRole('alert')).toBeNull();
    // Listing again shows the Gate first, described again; still nothing is listed.
    fireEvent.click(screen.getByRole('button', { name: 'List snapshots' }));
    expect(await gateCard()).toBeInTheDocument();
    expect(vi.mocked(invoke).mock.calls.map(([cmd]) => cmd)).toEqual(['snapshot_listing_gate']);
  });

  it('shows a dismissed polkit dialog as skipped, not as an error', async () => {
    await completeScan(async () => ({ state: 'skipped', reason: 'polkit-dismissed' }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    expect(screen.getByText('Skipped — you dismissed the polkit dialog')).toBeInTheDocument();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('shows a missing helper as skipped, not as an error', async () => {
    await completeScan(async () => ({ state: 'skipped', reason: 'helper-missing' }));
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    expect(
      screen.getByText(
        'Skipped — needs the installed package: leteo-bin from the AUR, or the .deb or .rpm',
      ),
    ).toBeInTheDocument();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('shows a refused listing as an alert, whose Try again goes back to the Gate', async () => {
    let fail = true;
    await completeScan(async () => {
      if (fail) throw 'a Run is in progress';
      return snapperOutcome({ state: 'off' });
    });
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent('a Run is in progress');
    fail = false;
    await act(async () => {
      fireEvent.click(within(alert).getByRole('button', { name: 'Try again' }));
    });
    expect(listCalls()).toBe(1);
    expect(screen.queryByRole('alert')).toBeNull();
    expect(await gateCard()).toBeInTheDocument();
    await authenticate();
    expect(listCalls()).toBe(2);
    expect(screen.getAllByRole('button', { name: /^Include / })).toHaveLength(3);
  });

  it('shows no snapshot row under the Gate, skipped or failed, even with snapshots in the report', async () => {
    const listed = snapperOutcome({ state: 'off' });
    if (listed.state !== 'listed' || listed.view.source !== 'snapper') throw new Error('unlisted');
    const snapshots = listed.view.category;
    await completeScan(
      async () => {
        throw 'a Run is in progress';
      },
      { ...scan, categories: [snapshots] },
    );
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    expect(await gateCard()).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /^Include / })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Skip' }));
    expect(screen.getByText('Skipped — by you')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /^Include / })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'List snapshots' }));
    await authenticate();
    expect(screen.getByRole('alert')).toHaveTextContent('a Run is in progress');
    act(() => mergeCategory(snapshots));
    expect(screen.queryByRole('button', { name: /^Include / })).toBeNull();
  });

  it.each<[string, () => Promise<SnapshotsOutcome>]>([
    ['skipped', async () => ({ state: 'skipped', reason: 'polkit-dismissed' })],
    [
      'failed',
      async () => {
        throw 'the query exited 5';
      },
    ],
    ['btrfs', async () => btrfsOutcome],
  ])('removes the earlier rows and their selection on a re-list that is %s', async (_, relist) => {
    let answer = async (): Promise<SnapshotsOutcome> => snapperOutcome({ state: 'off' });
    await completeScan(() => answer());
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    fireEvent.click(screen.getByRole('button', { name: 'Include snapper:root/412' }));
    expect([...getSelection()]).toEqual(['snapper:root/412']);
    answer = relist;
    await act(async () => authenticateListing(volume.id));
    expect(listCalls()).toBe(2);
    expect(screen.queryByRole('button', { name: /^(Include|Exclude) / })).toBeNull();
    expect(getSelection().size).toBe(0);
    expect(getScan().report?.categories.some((result) => result.id === 'snapper')).toBe(false);
  });

  it('shows a busy state while the listing is in flight', async () => {
    let settle: (outcome: SnapshotsOutcome) => void = () => {};
    await completeScan(
      () =>
        new Promise((resolve) => {
          settle = resolve;
        }),
    );
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    expect(screen.getByRole('status')).toHaveTextContent('Listing snapshots');
    expect(screen.getByRole('status')).toHaveTextContent(
      'No Scan or Run can start until the dialog is answered or dismissed.',
    );
    await act(async () => settle(snapperOutcome({ state: 'off' })));
    expect(screen.getAllByRole('button', { name: /^Include / })).toHaveLength(3);
  });
});

const LIVE = 'Snapshot 0 is the live filesystem.';
const RUNNING = 'This is the snapshot you are running.';
const DEFAULT = 'This is the default subvolume.';

function rootSnapshot(number: number, unavailable: string | null): ScanItem {
  const meta = {
    config: 'root',
    number,
    kind: 'single',
    date: '2026-10-01 12:00:00',
    description: number === 0 ? 'current' : `snapshot ${number}`,
    cleanup: number === 0 ? '' : 'number',
  };
  return { ...snapshotItem(meta, null), unavailable };
}

// 0, the running and the default snapshot cannot be selected; 412 and 413 can.
const PROTECTED: readonly (readonly [string, string])[] = [
  ['snapper:root/0', LIVE],
  ['snapper:root/418', RUNNING],
  ['snapper:root/420', DEFAULT],
];
const protectedOutcome = listedOutcome(
  [
    rootSnapshot(0, LIVE),
    rootSnapshot(412, null),
    rootSnapshot(413, null),
    rootSnapshot(418, RUNNING),
    rootSnapshot(420, DEFAULT),
  ],
  { state: 'off' },
);

// The Plan core builds for 412 and 413: one Step, its command carrying both ids.
const mergedPlan: Plan = {
  fingerprint: '0f1e2d3c4b5a6978',
  steps: [
    {
      id: 1,
      title: 'Snapper snapshot',
      category: 'snapshots',
      itemIds: [1, 2],
      itemPaths: ['snapper:root/412', 'snapper:root/413'],
      display: '/usr/bin/snapper --config root delete 412 413',
      kind: { kind: 'privileged', op: { op: 'snapper-delete', config: 'root', ids: [412, 413] } },
      needsRoot: true,
      expectedBytes: 0,
      dependsOn: [],
    },
  ],
};

describe('Snapshots selection', () => {
  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
      resetRun();
      resetSnapshots();
    });
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
  });

  async function listProtected() {
    await completeScan(async () => protectedOutcome);
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
  }

  it('pre-selects no snapshot, and Select all stays disabled', async () => {
    await listProtected();
    const toggles = screen.getAllByRole('button', { name: /^Include / });
    expect(toggles).toHaveLength(5);
    for (const toggle of toggles) expect(toggle).toHaveAttribute('aria-pressed', 'false');
    expect(getSelection().size).toBe(0);
    expect(screen.getByRole('button', { name: 'Select all' })).toBeDisabled();
  });

  it('shows 0, the running and the default snapshot with a disabled toggle and its reason', async () => {
    await listProtected();
    for (const [path, reason] of PROTECTED) {
      const toggle = screen.getByRole('button', { name: `Include ${path}` });
      expect(toggle).toBeDisabled();
      const describedBy = toggle.getAttribute('aria-describedby');
      expect(describedBy).not.toBeNull();
      expect(document.getElementById(describedBy ?? '')).toHaveTextContent(reason);
      expect(toggle).toHaveAccessibleDescription(reason);
      fireEvent.click(toggle);
    }
    expect(getSelection().size).toBe(0);
    for (const path of ['snapper:root/412', 'snapper:root/413']) {
      const toggle = screen.getByRole('button', { name: `Include ${path}` });
      expect(toggle).toBeEnabled();
      expect(toggle).not.toHaveAttribute('aria-describedby');
    }
  });

  it('adds exactly the toggled snapshot to the selection', async () => {
    await listProtected();
    fireEvent.click(screen.getByRole('button', { name: 'Include snapper:root/412' }));
    expect([...getSelection()]).toEqual(['snapper:root/412']);
    expect(screen.getByRole('button', { name: 'Exclude snapper:root/412' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(screen.getByRole('button', { name: 'Include snapper:root/413' })).toHaveAttribute(
      'aria-pressed',
      'false',
    );
  });

  it('reviews two selected snapshots as one Step whose command holds both ids', async () => {
    await listProtected();
    fireEvent.click(screen.getByRole('button', { name: 'Include snapper:root/412' }));
    fireEvent.click(screen.getByRole('button', { name: 'Include snapper:root/413' }));
    const serveList = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'build_plan') return mergedPlan;
      return serveList?.(cmd, args);
    });
    // The Overview's Review plan opens the sheet on the selected paths.
    render(
      <ReviewSheet
        paths={[...getSelection()]}
        moves={[]}
        mountPoint={volume.mountPoint}
        onClose={vi.fn()}
        onStartRun={vi.fn()}
      />,
    );
    const steps = within(
      await screen.findByRole('list', { name: 'Steps, in Run order' }),
    ).getAllByRole('listitem');
    const builds = vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'build_plan');
    expect(builds).toEqual([
      ['build_plan', { selection: ['snapper:root/412', 'snapper:root/413'], moves: [] }],
    ]);
    expect(steps).toHaveLength(1);
    expect(steps[0]).toHaveTextContent('snapper --config root delete 412 413');
  });
});

// No snapper: `/` lists two snapshot subvolumes, `/data` could not be listed.
const btrfsOutcome: SnapshotsOutcome = {
  state: 'listed',
  view: {
    source: 'btrfs',
    filesystems: [
      {
        mount: '/',
        uuid: 'volume-uuid',
        listing: {
          state: 'listed',
          subvolumes: [
            { id: 257, path: '@snapshots/1/snapshot' },
            { id: 263, path: '@snapshots/2/snapshot' },
          ],
        },
      },
      {
        mount: '/data',
        uuid: 'data-uuid',
        listing: { state: 'failed', status: 1, stderr: "ERROR: can't access '/data'" },
      },
    ],
  },
};

describe('Snapshots without snapper', () => {
  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
      resetRun();
      resetSnapshots();
    });
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
  });

  async function listRaw() {
    await completeScan(async () => btrfsOutcome);
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
  }

  it("lists each filesystem's subvolume IDs and paths, under its mount and uuid", async () => {
    await listRaw();
    const root = screen.getByRole('region', { name: 'Subvolumes on /' });
    expect(within(root).getByRole('heading')).toHaveTextContent('/volume-uuid');
    const rows = within(root).getAllByRole('listitem');
    expect(rows.map((item) => [...item.children].map((cell) => cell.textContent))).toEqual([
      ['257', '@snapshots/1/snapshot'],
      ['263', '@snapshots/2/snapshot'],
    ]);
    for (const item of rows) {
      for (const cell of item.children) expect(cell).toHaveClass('mono');
    }
    expect(screen.getByText(/lists these subvolumes but cannot delete them/)).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'No snapshots found' })).toBeNull();
  });

  it('shows a filesystem whose listing failed as an alert with its stderr', async () => {
    await listRaw();
    const data = screen.getByRole('region', { name: 'Subvolumes on /data' });
    expect(within(data).getByRole('heading')).toHaveTextContent('/datadata-uuid');
    expect(within(data).getByRole('alert')).toHaveTextContent("ERROR: can't access '/data'");
    expect(within(data).queryByRole('listitem')).toBeNull();
  });

  it('offers no toggle, Will run line, Update plan or review control', async () => {
    await listRaw();
    expect(screen.queryAllByRole('button')).toEqual([]);
    expect(screen.queryByRole('region', { name: 'Will run' })).toBeNull();
    expect(screen.queryByText(/Will run/)).toBeNull();
    expect(screen.queryByText(/Update plan|Review/)).toBeNull();
  });

  it('merges no Snapshots Category into the Scan report', async () => {
    await listRaw();
    const categories = getScan().report?.categories ?? [];
    expect(categories.filter((entry) => entry.category === 'snapshots')).toEqual([]);
    expect(getSelection().size).toBe(0);
  });
});

describe('Snapshots with a failed config', () => {
  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
      resetRun();
      resetSnapshots();
    });
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
  });

  it("shows the failed config's stderr in an alert, beside the rows of the config that listed", async () => {
    const listed = listedOutcome([rootSnapshot(412, null), rootSnapshot(413, null)], {
      state: 'off',
    });
    if (listed.state !== 'listed' || listed.view.source !== 'snapper') throw new Error('snapper');
    const outcome: SnapshotsOutcome = {
      state: 'listed',
      view: {
        ...listed.view,
        failed: [{ target: 'home', status: 1, stderr: "Unknown config 'home'." }],
      },
    };
    await completeScan(async () => outcome);
    render(<Snapshots volume={volume} onNavigate={navigate} />);
    await authenticate();
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent('home');
    expect(alert).toHaveTextContent("Unknown config 'home'.");
    const table = screen.getByRole('region', { name: 'Snapshots' });
    expect(within(table).getAllByRole('button', { name: /^Include snapper:root\// })).toHaveLength(
      2,
    );
  });
});
