import { Channel, invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import type { ComponentProps } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { getAppInfo } from '../lib/appInfo';
import { formatBytes } from '../lib/format';
import type { Plan } from '../lib/run';
import type {
  CategoryResult,
  FoundSoFar,
  ScanItem,
  ScanOutcome,
  ScanProgress,
  ScanReport,
} from '../lib/scan';
import { queueMove, resetMoves } from '../state/moves';
import { beginRun, resetRun } from '../state/run';
import { loadCached, resetScan } from '../state/scan';
import {
  getSelection,
  markRemovedInLastRun,
  resetSelection,
  setItemSelected,
} from '../state/selection';
import { Overview } from './Overview';
import overviewTsx from './Overview.tsx?raw';
import { ReviewProvider } from './ReviewHost';
import type { VolumeOption } from './VolumePicker';

const volume: VolumeOption = {
  id: 'volume-uuid',
  mountPoint: '/data',
  fsType: 'ext4',
  encrypted: false,
  used: '20 GB',
  free: '30 GB',
};

/** The Overview under the app's review host, which owns the review sheet. */
function Hosted({
  onStartRun,
  onReviewOpenChange,
  ...props
}: ComponentProps<typeof Overview> & {
  onStartRun?: () => void;
  onReviewOpenChange?: (open: boolean) => void;
}) {
  return (
    <ReviewProvider volume={props.volume} onStartRun={onStartRun} onOpenChange={onReviewOpenChange}>
      <Overview {...props} />
    </ReviewProvider>
  );
}
const navigate = vi.fn();
const defaultInvoke = vi.mocked(invoke).getMockImplementation();

function scanItem(
  path: string,
  sizeBytes: number,
  safety: ScanItem['safety'],
  preselected: boolean,
  command: string,
  changes: Partial<ScanItem> = {},
): ScanItem {
  return {
    path,
    category: 'build-artifacts',
    safety,
    clean: { kind: 'remove-tree', path },
    sizeBytes,
    // Consistent with `preselected` as core judges it, since a cached load re-computes it.
    staleness: preselected ? { kind: 'explicit', at: 1_600_000_000 } : { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'cargo-target',
    label: path,
    recurrenceTip: null,
    note: null,
    unavailable: null,
    preselected,
    protected: false,
    sizeComplete: true,
    command,
    ...changes,
  };
}

function category(
  id: string,
  label: string,
  items: ScanItem[],
  changes: Partial<CategoryResult> = {},
): CategoryResult {
  return {
    id,
    category: 'build-artifacts',
    label,
    items,
    readings: [],
    totalBytes: items.reduce((total, item) => total + item.sizeBytes, 0),
    error: null,
    denied: null,
    ...changes,
  };
}

const scanReport: ScanReport = {
  volume: {
    uuid: volume.id,
    fsType: 'btrfs',
    encrypted: false,
    sizeBytes: 1_000_000_000,
    usedBytes: 600_000_000,
    availBytes: 300_000_000,
    mounts: [{ target: '/data', fsroot: '/', subvolume: null, options: ['rw'] }],
    containsHome: false,
  },
  categories: [
    category('cargo-target', 'Build output', [
      scanItem('/data/build/first', 100_000_000, 'regenerates', true, 'rm -- /data/build/first'),
      scanItem('/data/build/second', 50_000_000, 'regenerates', false, 'rm -- /data/build/second'),
    ]),
    category('mixed', 'Mixed cache', [
      scanItem('/data/mixed/safe', 40_000_000, 'regenerates', false, 'rm -- /data/mixed/safe'),
      scanItem('/data/mixed/choice', 20_000_000, 'your-call', false, 'rm -- /data/mixed/choice'),
    ]),
    category('games', 'Games', [
      scanItem('/data/game', 30_000_000, 'your-call', true, 'rm -- /data/game'),
    ]),
    category(
      'paccache',
      'Package cache',
      [
        scanItem('/var/cache/pacman/pkg', 10_000_000, 'regenerates', false, 'paccache -rk2 -ruk1', {
          category: 'package-caches',
          clean: {
            kind: 'privileged',
            op: { op: 'paccache-trim', keep: 2, keepUninstalled: 1 },
          },
        }),
      ],
      { category: 'package-caches' },
    ),
    category('empty', 'Empty category', []),
  ],
  denied: [
    { path: '/data/private', reason: 'permission-denied', uid: null, mode: null },
    { path: '/data/unreadable', reason: 'unreadable', uid: null, mode: null },
  ],
  unclaimedBytes: 0,
  durationMs: 1200,
  scannedAt: 1_700_000_000,
  snapperConfigured: true,
  pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
};

interface Pending {
  resolve: (outcome: ScanOutcome) => void;
  reject: (reason: unknown) => void;
}

function mockScan(): Pending[] {
  const pending: Pending[] = [];
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'start_scan') {
      return new Promise((resolve, reject) => pending.push({ resolve, reject }));
    }
    if (cmd === 'cancel_scan') return true;
    return defaultInvoke?.(cmd, args);
  });
  return pending;
}

// A fixed "now" for the Scan age tests, in whole seconds since the epoch.
const NOW_SECS = 1_800_000_000;
const HOUR_SECS = 3_600;

// Serves `report` as the selected Volume's cached Scan, then loads it into the store.
async function loadCachedReport(report: ScanReport) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'load_cached_scan')
      return { report, staleAfterSecs: 24 * HOUR_SECS, staleAfterDays: 14 };
    if (cmd === 'start_scan') return new Promise(() => {});
    return defaultInvoke?.(cmd, args);
  });
  await act(async () => loadCached(volume.id));
}

const reviewPaths = ['/data/build/first', '/data/build/second', '/var/cache/pacman/pkg'];
const reviewPlan: Plan = {
  fingerprint: 'a1b2c3d4e5f60718',
  steps: [
    {
      id: 1,
      title: 'First',
      category: 'build-artifacts',
      itemIds: [1],
      itemPaths: [reviewPaths[0]],
      display: 'rm -- /data/build/first',
      kind: { kind: 'user-command', argv: ['rm', '--', '/data/build/first'] },
      needsRoot: false,
      expectedBytes: 100_000_000,
      dependsOn: [],
    },
    {
      id: 2,
      title: 'Second',
      category: 'build-artifacts',
      itemIds: [2],
      itemPaths: [reviewPaths[1]],
      display: 'rm -- /data/build/second',
      kind: { kind: 'user-command', argv: ['rm', '--', '/data/build/second'] },
      needsRoot: false,
      expectedBytes: 50_000_000,
      dependsOn: [],
    },
    {
      id: 3,
      title: 'Package cache',
      category: 'package-caches',
      itemIds: [3],
      itemPaths: [reviewPaths[2]],
      display: 'paccache -rk2 -ruk1',
      kind: { kind: 'privileged', op: { op: 'paccache-trim', keep: 2, keepUninstalled: 1 } },
      needsRoot: true,
      expectedBytes: 10_000_000,
      dependsOn: [],
    },
  ],
};

function mockReviewPlan() {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'build_plan') return reviewPlan;
    return defaultInvoke?.(cmd, args);
  });
}

function selectReviewItems() {
  act(() => {
    setItemSelected(scanReport.categories[0].items[1], true);
    setItemSelected(scanReport.categories[3].items[0], true);
  });
}

function runCalls() {
  return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'start_run');
}

function startCalls() {
  return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'start_scan');
}

const USED_BYTES = 16_384;

/** A progress message with `bytes` counted of {@link USED_BYTES}, 65 s in. */
function progressAt(bytes: number): ScanProgress {
  return {
    files: 1234,
    bytes,
    currentPath: '/data/build',
    elapsedMs: 65_000,
    usedBytes: USED_BYTES,
    found: [],
  };
}

const pacman: FoundSoFar = {
  id: 'pacman-cache',
  category: 'package-caches',
  label: 'Pacman cache',
  totalBytes: 2_000_000,
  sizeComplete: true,
};

const journalPartial: FoundSoFar = {
  id: 'journal',
  category: 'system-apps',
  label: 'Journal',
  totalBytes: 9_000_000,
  sizeComplete: false,
};

function progressChannel(): Channel<ScanProgress> {
  const calls = startCalls();
  const args: unknown = calls[calls.length - 1]?.[1];
  if (typeof args !== 'object' || args === null || !('onProgress' in args)) {
    throw new Error('missing progress Channel');
  }
  if (!(args.onProgress instanceof Channel)) throw new Error('invalid progress Channel');
  return args.onProgress;
}

// Spy on the typed wrapper so one test can make it fail; the rest fall through
// to the real wrapper and setup.ts's transport mock.
vi.mock('../lib/appInfo', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../lib/appInfo')>();
  return { ...actual, getAppInfo: vi.fn(actual.getAppInfo) };
});

describe('Overview', () => {
  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
      resetMoves();
      resetRun();
    });
    vi.mocked(getAppInfo)
      .mockReset()
      .mockImplementation(async () => ({ version: '0.0.0-test' }));
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
    navigate.mockClear();
  });

  it('renders the version in the mono font', async () => {
    render(<Hosted onNavigate={navigate} />);
    const version = await screen.findByText('v0.0.0-test');
    expect(version).toHaveClass('mono');
  });

  it('leaves the version empty when get_app_info fails', async () => {
    vi.mocked(getAppInfo).mockClear().mockRejectedValueOnce(new Error('no backend'));
    render(<Hosted onNavigate={navigate} />);
    // Wait for the rejection itself to settle, so the assertions see the final state.
    await waitFor(() =>
      expect(vi.mocked(getAppInfo).mock.settledResults[0]?.type).toBe('rejected'),
    );
    expect(screen.getByRole('heading', { name: 'Overview' })).toBeInTheDocument();
    expect(screen.queryByText(/^v/)).not.toBeInTheDocument();
  });

  it('shows empty states and a disabled scan action', async () => {
    render(<Hosted onNavigate={navigate} />);
    await screen.findByText('v0.0.0-test');
    expect(screen.getByText('No Scan yet')).toBeInTheDocument();
    expect(
      screen.getByText('Leteo reads one Volume and changes nothing until you approve a Plan.'),
    ).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Scan' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Scan' })).toHaveAttribute('aria-describedby');
    expect(screen.getByRole('button', { name: 'Scan' })).toHaveAccessibleDescription(
      'No Volume detected yet, so there is nothing to scan.',
    );
    expect(screen.getByRole('button', { name: 'Rescan' })).toHaveAttribute('aria-disabled', 'true');
    expect(screen.getByRole('button', { name: 'Rescan' })).toHaveAttribute('aria-describedby');
    expect(screen.getByRole('button', { name: 'Rescan' })).toHaveAccessibleDescription(
      'No Volume detected yet, so there is nothing to scan.',
    );
  });

  it('starts a first Scan for the selected Volume', async () => {
    mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    await screen.findByText('v0.0.0-test');
    expect(screen.getByText('No Scan yet')).toBeInTheDocument();
    expect(
      screen.getByText('Stays on this Volume and never follows symlinks.'),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    expect(invoke).toHaveBeenCalledWith('start_scan', {
      volumeId: volume.id,
      onProgress: expect.any(Channel),
    });
  });

  it('shows progress against the used space, the elapsed time, and cancels', async () => {
    const pending = mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => progressChannel().onmessage(progressAt(4096)));
    expect(screen.getByRole('status')).toHaveTextContent('Scanning /data');
    expect(screen.getByText('1,234')).toBeInTheDocument();
    expect(screen.getByText(formatBytes(4096))).toBeInTheDocument();
    expect(screen.getByText('/data/build')).toHaveAttribute('title', '/data/build');
    expect(screen.getByText('/data/build')).toHaveClass('mono');
    expect(screen.getByText('1:05')).toHaveClass('mono');
    const bar = screen.getByRole('progressbar', { name: 'Walked so far' });
    expect(bar).toHaveAttribute('aria-valuenow', '25');
    expect(bar).toHaveAttribute('aria-valuetext', 'about 25% of used space');
    expect(screen.getByText('about 25% of used space')).toBeInTheDocument();
    expect(screen.queryByText('Nothing found so far is kept.')).not.toBeInTheDocument();
    expect(
      screen.getByText(/If you cancel, what was found so far stays on screen, marked incomplete/),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(invoke).toHaveBeenCalledWith('cancel_scan');
    await act(async () => pending[0]?.resolve({ outcome: 'cancelled' }));
    expect(
      screen.getByRole('heading', { name: 'Incomplete — Scan cancelled' }),
    ).toBeInTheDocument();
    expect(screen.queryByText('No Scan yet')).not.toBeInTheDocument();
  });

  it('never shows the walk as done while it runs', async () => {
    mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => progressChannel().onmessage(progressAt(USED_BYTES * 2)));
    expect(screen.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '99');
  });

  it('lists early findings as they arrive, display only', async () => {
    mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => progressChannel().onmessage({ ...progressAt(4096), found: [pacman] }));
    await act(async () =>
      progressChannel().onmessage({ ...progressAt(8192), found: [journalPartial] }),
    );
    const list = screen.getByRole('region', { name: 'Found so far' });
    const rows = within(list).getAllByRole('listitem');
    expect(rows.map((row) => row.textContent)).toEqual([
      `Journal≥ ${formatBytes(journalPartial.totalBytes)}`,
      `Pacman cache${formatBytes(pacman.totalBytes)}`,
    ]);
    // No toggle and no link: early figures are never Plan input.
    expect(within(list).queryByRole('button')).not.toBeInTheDocument();
    expect(screen.getByText(/The finished Scan replaces these figures/)).toBeInTheDocument();
  });

  it("keeps a cancelled Scan's findings, marked incomplete, with planning disabled", async () => {
    const pending = mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => progressChannel().onmessage({ ...progressAt(4096), found: [pacman] }));
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await act(async () => pending[0]?.resolve({ outcome: 'cancelled' }));

    const panel = screen.getByRole('region', { name: 'Incomplete — Scan cancelled' });
    expect(panel).toHaveTextContent('stopped at about 25% of used space');
    expect(within(panel).getByText('1,234')).toBeInTheDocument();
    const found = within(panel).getByRole('region', { name: 'Found before the cancel' });
    expect(found).toHaveTextContent('Pacman cache');
    expect(within(panel).getByText('Finish a Scan to plan.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Review plan' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    expect(screen.getByRole('button', { name: 'Review plan' })).toHaveAccessibleDescription(
      'Finish a Scan to plan.',
    );
    fireEvent.click(within(panel).getByRole('button', { name: 'Scan /data' }));
    expect(startCalls()).toHaveLength(2);
  });

  it('keeps the last completed Scan below a cancelled one', async () => {
    await loadCachedReport(scanReport);
    const pending = mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    await screen.findByText('v0.0.0-test');
    fireEvent.click(screen.getAllByRole('button', { name: 'Rescan' })[0]);
    await act(async () => pending[0]?.resolve({ outcome: 'cancelled' }));
    const panel = screen.getByRole('region', { name: 'Incomplete — Scan cancelled' });
    expect(panel).toHaveTextContent(
      'Finish a Scan to plan. Below is the last completed Scan, which you can still plan from.',
    );
    expect(screen.getByRole('region', { name: 'Capacity' })).toBeInTheDocument();
  });

  it('shows a Scan error and retries', async () => {
    const pending = mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.reject('access denied'));
    expect(screen.getByRole('alert')).toHaveTextContent("Couldn't scan /data");
    expect(screen.getByRole('alert')).toHaveTextContent('access denied');
    expect(screen.getByText('access denied')).toHaveClass('mono');
    fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(startCalls()).toHaveLength(2);
  });

  it('enables Rescan for a Volume and disables it with a reason during a Scan', async () => {
    mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    await screen.findByText('v0.0.0-test');
    const rescan = screen.getByRole('button', { name: 'Rescan' });
    expect(rescan).not.toHaveAttribute('aria-disabled');
    fireEvent.click(rescan);
    expect(invoke).toHaveBeenCalledWith('start_scan', {
      volumeId: volume.id,
      onProgress: expect.any(Channel),
    });
    expect(screen.getByRole('button', { name: 'Rescan' })).toHaveAttribute('aria-disabled', 'true');
    expect(screen.getByRole('button', { name: 'Rescan' })).toHaveAttribute('aria-describedby');
    expect(screen.getByRole('button', { name: 'Rescan' })).toHaveAccessibleDescription(
      'A Scan is already running.',
    );
  });

  it('disables Scan and Rescan on another Volume while a Scan runs', async () => {
    mockScan();
    const { rerender } = render(<Hosted volume={volume} onNavigate={navigate} />);
    await screen.findByText('v0.0.0-test');
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    rerender(
      <Hosted volume={{ ...volume, id: 'other', mountPoint: '/other' }} onNavigate={navigate} />,
    );
    expect(screen.getByRole('button', { name: 'Scan /other' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Scan /other' })).toHaveAccessibleDescription(
      'A Scan is already running.',
    );
    expect(screen.getByRole('button', { name: 'Rescan' })).toHaveAccessibleDescription(
      'A Scan is already running.',
    );
  });

  it('shows the completed Scan capacity bar and four derived stats', async () => {
    const pending = mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: scanReport }));

    const selectedItems = scanReport.categories.flatMap((result) =>
      result.items.filter((item) => item.preselected && item.safety === 'regenerates'),
    );
    const selectedPaths = new Set(selectedItems.map((item) => item.path));
    const selectedBytes = selectedItems.reduce((sum, item) => sum + item.sizeBytes, 0);
    const selectedCategories = scanReport.categories.filter((result) =>
      result.items.some((item) => selectedPaths.has(item.path)),
    ).length;
    const categoryCount = scanReport.categories.filter((result) => result.items.length > 0).length;
    const used = scanReport.volume.usedBytes;
    const free = scanReport.volume.availBytes;
    const size = scanReport.volume.sizeBytes;
    const amberItems = scanReport.categories.flatMap((result) =>
      result.items.filter((item) => item.safety === 'your-call'),
    );
    const amberBytes = amberItems.reduce((sum, item) => sum + item.sizeBytes, 0);
    const reclaim = Math.min(selectedBytes, used);
    // The fixture is btrfs with snapper, so the reclaim is a most.
    const caveat = 'snapshots may hold some of it until they are deleted';
    const bar = screen.getByRole('img', {
      name: `Kept ${formatBytes(used - reclaim)}, reclaim up to ${formatBytes(reclaim)} (${caveat}), free ${formatBytes(free)}`,
    });
    const segments = [...bar.children];
    expect(segments).toHaveLength(3);
    expect(segments.map((segment) => [...segment.classList])).toEqual([
      ['capacity__segment', 'capacity__segment--kept'],
      ['capacity__segment', 'capacity__segment--reclaim', 'capacity__segment--caveat'],
      ['capacity__segment', 'capacity__segment--free'],
    ]);
    expect(segments[1]).toHaveAttribute('title', `up to ${formatBytes(reclaim)} (${caveat})`);
    expect(
      segments.map((segment) => (segment as HTMLElement).style.getPropertyValue('--share')),
    ).toEqual([
      String((used - reclaim) / (used + free)),
      String(reclaim / (used + free)),
      String(free / (used + free)),
    ]);

    const expected = [
      [
        'Free now',
        formatBytes(free),
        `${Math.round((free / size) * 100)}% of ${formatBytes(size)}`,
      ],
      [
        'Selected to reclaim',
        formatBytes(selectedBytes),
        `${selectedCategories} of ${categoryCount} categories`,
      ],
      [
        'Free after plan',
        `up to ${formatBytes(free + reclaim)}`,
        `${Math.round(((free + reclaim) / size) * 100)}% of ${formatBytes(size)}`,
      ],
      ['Needs your call', formatBytes(amberBytes), `${amberItems.length} items`],
    ];
    expect(screen.getByRole('region', { name: 'Capacity' }).querySelectorAll('.stat')).toHaveLength(
      expected.length,
    );
    for (const [label, value, hint] of expected) {
      const stat = screen.getByText(label, { selector: '.stat__label' }).closest('.stat');
      expect(stat).not.toBeNull();
      expect(stat?.querySelector('.label')?.textContent).toBe(label);
      const valueElement = stat?.querySelector('.stat__value');
      expect(valueElement).toHaveClass('mono');
      expect(valueElement?.textContent).toBe(value);
      expect(stat?.querySelector('.stat__hint')?.textContent).toBe(hint);
    }
    expect(screen.getByText('Kept', { selector: '.capacity__legend-item' })).toBeInTheDocument();
    expect(
      screen.getByText('Selected to reclaim', { selector: '.capacity__legend-item' }),
    ).toHaveTextContent('Selected to reclaimup to');
    expect(screen.getByText('up to', { selector: '.capacity__legend-caveat' })).toBeInTheDocument();
    expect(screen.getByText('Free', { selector: '.capacity__legend-item' })).toBeInTheDocument();
    expect(screen.getByText('up to', { selector: '.stat__qualifier' })).toBeInTheDocument();
    expect(
      screen.getByText(
        `Up to ${formatBytes(reclaim)} comes back: snapshots may hold some of it until they are deleted.`,
      ),
    ).toHaveClass('capacity__note', 'capacity__note--decision');
  });

  it('draws an exact reclaim without a caveat off btrfs', async () => {
    const pending = mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    const ext4 = { ...scanReport, volume: { ...scanReport.volume, fsType: 'ext4' } };
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: ext4 }));

    const bar = screen.getByRole('img', { name: /^Kept / });
    expect(bar.getAttribute('aria-label')).not.toContain('up to');
    expect(bar.children[1]).not.toHaveClass('capacity__segment--caveat');
    expect(bar.children[1]).not.toHaveAttribute('title');
    expect(document.querySelector('.stat__qualifier')).toBeNull();
    expect(document.querySelector('.capacity__legend-caveat')).toBeNull();
    expect(document.querySelector('.capacity__notes')).toBeNull();
  });

  it('counts a Move to another Volume as reclaim and names one that stays', async () => {
    const pending = mockScan();
    const other = {
      ...scanReport.volume,
      uuid: 'other-uuid',
      mounts: [{ target: '/mnt/backup', fsroot: '/', subvolume: null, options: [] }],
    };
    const ext4 = { ...scanReport, volume: { ...scanReport.volume, fsType: 'ext4' } };
    render(<Hosted volume={volume} volumes={[ext4.volume, other]} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: ext4 }));

    act(() => queueMove('/data/game', '/mnt/backup/games'));
    const selected = () =>
      screen.getByText('Selected to reclaim', { selector: '.stat__label' }).closest('.stat');
    expect(selected()).toHaveTextContent(formatBytes(130_000_000));
    expect(selected()).toHaveTextContent('1 move');
    // The Plan tray counts the same Items and Moves.
    expect(document.querySelector('.plan-tray__figures')).toHaveTextContent(
      formatBytes(130_000_000),
    );

    act(() => queueMove('/data/game', '/data/elsewhere'));
    expect(selected()).toHaveTextContent(formatBytes(100_000_000));
    expect(
      screen.getByText(
        `1 queued move stays on this Volume, so ${formatBytes(30_000_000)} frees nothing here; the Plan tray still counts it.`,
      ),
    ).toHaveClass('capacity__note--hint');
  });

  it('shows the snapshot note after Capacity for btrfs with Snapper and opens Snapshots', async () => {
    const pending = mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: scanReport }));

    const note = screen.getByRole('note');
    expect(note).toHaveClass('snapshot-note');
    expect(note).toHaveTextContent('Snapper snapshots can pin deleted data on btrfs');
    expect(note).toHaveTextContent(
      'Files you remove stay on disk until the snapshots that contain them are pruned, so less space may be freed than deleted.',
    );
    expect(note.querySelector('svg')).toHaveAttribute('aria-hidden', 'true');
    expect(screen.getByRole('region', { name: 'Capacity' }).nextElementSibling).toBe(note);
    expect(note.nextElementSibling).toHaveClass('category-section');
    fireEvent.click(screen.getByRole('button', { name: 'Inspect snapshots' }));
    expect(navigate).toHaveBeenCalledWith('snapshots');
  });

  it.each([
    ['btrfs without Snapper', { snapperConfigured: false }],
    ['ext4 with Snapper', { volume: { ...scanReport.volume, fsType: 'ext4' } }],
  ])('does not show the snapshot note for %s', async (_case, changes) => {
    const pending = mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () =>
      pending[0]?.resolve({ outcome: 'completed', report: { ...scanReport, ...changes } }),
    );

    expect(screen.queryByRole('note')).not.toBeInTheDocument();
    expect(
      screen.queryByText('Snapper snapshots can pin deleted data on btrfs'),
    ).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Inspect snapshots' })).not.toBeInTheDocument();
  });

  it('shows one card for each non-empty Category with its Scan details', async () => {
    const pending = mockScan();
    const { container } = render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: scanReport }));

    expect(screen.getByRole('heading', { name: 'What can go' })).toBeInTheDocument();
    expect(
      screen.getByText('Safe items regenerate on their own. Amber items are yours to decide.'),
    ).toBeInTheDocument();
    const cards = [...container.querySelectorAll('.category-grid > .category-card')];
    const nonEmpty = scanReport.categories.filter((result) => result.items.length > 0);
    expect(cards).toHaveLength(nonEmpty.length);
    for (const [index, result] of nonEmpty.entries()) {
      const card = cards[index];
      expect(card).toHaveTextContent(result.label);
      expect(card).toHaveTextContent(formatBytes(result.totalBytes));
      expect(card?.querySelector('.category-card__size')).toHaveClass('mono');
      const safe = result.items.some((item) => item.safety === 'regenerates');
      expect(card?.querySelector(safe ? '.badge--safe' : '.badge--decision')).toHaveTextContent(
        safe ? 'Safe · regenerates' : 'Your call',
      );
      expect(card?.querySelector('.category-card__command')).toHaveClass('mono');
      expect(card?.querySelector('.category-card__command')?.textContent).toBe(
        result.items[0]?.command,
      );
      expect(card?.querySelector('.category-card__command')).toHaveAttribute(
        'title',
        result.items[0]?.command,
      );
      const gated = result.items.some((item) => item.clean.kind === 'privileged');
      expect(card?.querySelector('.badge--gated') !== null).toBe(gated);
      if (gated) {
        const badge = card?.querySelector('.badge--gated');
        expect(badge).toHaveTextContent(
          'Some Items are gated · admin: they need admin rights through polkit',
        );
        expect(badge?.querySelector('svg')).toHaveAttribute('aria-hidden', 'true');
      }
      expect(card).not.toHaveTextContent(/sudo/i);
    }
    expect(container.querySelector('.category-card')).not.toHaveTextContent('Empty category');
    expect(cards[0]).toHaveClass('category-card--selected');
    expect(cards[2]).toHaveClass('category-card--decision');
    expect(cards[0]?.querySelector('.category-card__more')).toHaveTextContent('and 1 more');
    expect(cards[0]?.querySelector('.category-card__more')).not.toHaveClass('mono');
    expect(screen.getByRole('button', { name: 'Open Build output' })).toBeInTheDocument();
    expect(cards[0]?.querySelector('.category-card__toggle svg')).toHaveAttribute(
      'aria-hidden',
      'true',
    );
    fireEvent.click(screen.getByRole('button', { name: 'Open Build output' }));
    expect(navigate).toHaveBeenCalledWith(scanReport.categories[0]?.category);
  });

  it('seeds only preselected emerald Items from the completed Scan', async () => {
    const pending = mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: scanReport }));

    const expected = scanReport.categories.flatMap((result) =>
      result.items
        .filter((item) => item.preselected && item.safety === 'regenerates')
        .map((item) => item.path),
    );
    expect([...getSelection()]).toEqual(expected);
    expect(getSelection().has('/data/game')).toBe(false);
  });

  it('updates both plan stats and pressed state when an emerald toggle is clicked', async () => {
    const pending = mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: scanReport }));

    const toggle = screen.getByRole('button', { name: 'Include all of Build output' });
    expect(toggle).toHaveAttribute('aria-pressed', 'mixed');
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-pressed', 'true');
    expect(
      screen.getByText('Selected to reclaim', { selector: '.stat__label' }).closest('.stat'),
    ).toHaveTextContent(formatBytes(150_000_000));
    expect(
      screen.getByText('Free after plan', { selector: '.stat__label' }).closest('.stat'),
    ).toHaveTextContent(formatBytes(450_000_000));
    expect(getSelection().has('/data/build/second')).toBe(true);
  });

  it('handles one Space keydown on an emerald toggle exactly once', async () => {
    const pending = mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: scanReport }));

    const toggle = screen.getByRole('button', { name: 'Include all of Build output' });
    fireEvent.keyDown(toggle, { key: ' ' });
    expect(toggle).toHaveAttribute('aria-pressed', 'true');
    expect(
      screen.getByText('Selected to reclaim', { selector: '.stat__label' }).closest('.stat'),
    ).toHaveTextContent(formatBytes(150_000_000));
    expect(
      screen.getByText('Free after plan', { selector: '.stat__label' }).closest('.stat'),
    ).toHaveTextContent(formatBytes(450_000_000));
  });

  it('leaves amber Items unselected when the mixed card is toggled on', async () => {
    const pending = mockScan();
    render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: scanReport }));

    fireEvent.click(screen.getByRole('button', { name: 'Include Mixed cache' }));
    expect(getSelection().has('/data/mixed/safe')).toBe(true);
    expect(getSelection().has('/data/mixed/choice')).toBe(false);
  });

  it('keeps emerald choices across a Rescan with a quiet note, never an amber opt-in', async () => {
    const pending = mockScan();
    render(<Overview volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: scanReport }));
    expect(screen.queryByText(/from your last Plan/)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Include all of Build output' }));
    const game = scanReport.categories[2]?.items[0];
    if (!game) throw new Error('fixture has no game');
    act(() => setItemSelected(game, true));

    const [rescan] = screen.getAllByRole('button', { name: 'Rescan' });
    if (!rescan) throw new Error('no Rescan button');
    fireEvent.click(rescan);
    await act(async () => pending[1]?.resolve({ outcome: 'completed', report: scanReport }));

    expect(screen.getByText('Kept 1 choice from your last Plan')).toHaveClass('kept-note');
    expect(getSelection().has('/data/build/second')).toBe(true);
    expect(getSelection().has('/data/game')).toBe(false);
  });

  it('stops counting the Items removed in the last Run in Free after plan', async () => {
    const pending = mockScan();
    render(<Overview volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: scanReport }));
    expect(
      screen.getByText('Free after plan', { selector: '.stat__label' }).closest('.stat'),
    ).toHaveTextContent(formatBytes(400_000_000));

    act(() => markRemovedInLastRun(scanReport, ['/data/build/first']));

    expect(
      screen.getByText('Free after plan', { selector: '.stat__label' }).closest('.stat'),
    ).toHaveTextContent(formatBytes(300_000_000));
    expect(getSelection().has('/data/build/first')).toBe(false);
    expect(screen.getByRole('button', { name: 'Include Build output' })).toHaveAttribute(
      'aria-pressed',
      'false',
    );
  });

  describe('a path several Items share', () => {
    const docker = (label: string, safety: ScanItem['safety'], preselected = false) =>
      scanItem('/var/lib/docker', 10, safety, preselected, `docker ${label}`, {
        category: 'containers',
        detector: 'docker',
        label,
      });
    const twice = (command: string) => scanItem('/data/twice', 5, 'regenerates', false, command);
    const sharedReport: ScanReport = {
      ...scanReport,
      categories: [
        category(
          'docker',
          'Docker',
          [
            docker('build cache', 'regenerates', true),
            docker('dangling images', 'regenerates'),
            docker('unused images', 'your-call'),
            docker('stopped containers', 'your-call'),
            docker('volumes', 'your-call'),
          ],
          { category: 'containers' },
        ),
        category('cargo-target', 'Build output', [
          scanItem('/data/unique', 20, 'regenerates', false, 'rm -- /data/unique'),
          twice('rm -- /data/twice'),
          twice('rm -rf -- /data/twice'),
        ]),
      ],
    };

    async function renderShared() {
      const pending = mockScan();
      const view = render(<Hosted volume={volume} onNavigate={navigate} />);
      fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
      await act(async () => pending[0]?.resolve({ outcome: 'completed', report: sharedReport }));
      return view;
    }

    it('gives the Docker card a toggle over its emerald prunes, each by its own key', async () => {
      await renderShared();
      const key = (label: string) => `/var/lib/docker\0docker\0${label}`;
      // The preselected emerald prune is seeded by its own key.
      expect([...getSelection()]).toEqual([key('build cache')]);

      fireEvent.click(screen.getByRole('button', { name: 'Include all of Docker' }));
      expect([...getSelection()].sort()).toEqual([key('build cache'), key('dangling images')]);
      fireEvent.click(screen.getByRole('button', { name: 'Exclude Docker' }));
      expect(getSelection().size).toBe(0);
    });

    it('selects only the Item a key names alone when a card is switched on', async () => {
      await renderShared();
      act(() => resetSelection());

      fireEvent.click(screen.getByRole('button', { name: 'Include Build output' }));
      expect([...getSelection()]).toEqual(['/data/unique']);
      expect(screen.getByRole('button', { name: 'Exclude Build output' })).toHaveAttribute(
        'aria-pressed',
        'true',
      );
    });

    it('still clears an already selected unnamed Item when a card is switched off', async () => {
      await renderShared();
      act(() => {
        resetSelection();
        const [, build] = sharedReport.categories;
        for (const entry of build?.items ?? []) setItemSelected(entry, true);
      });
      // Selected without the report's keys, as before a rescan made the path shared.
      expect([...getSelection()].sort()).toEqual(['/data/twice', '/data/unique']);

      fireEvent.click(screen.getByRole('button', { name: 'Exclude Build output' }));
      expect(getSelection().size).toBe(0);
    });
  });

  it('offers item choice instead of a toggle for an all-amber card', async () => {
    const pending = mockScan();
    const { container } = render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: scanReport }));

    const games = [...container.querySelectorAll('.category-card')].find((card) =>
      card.textContent?.includes('Games'),
    );
    expect(games).toBeDefined();
    expect(games?.querySelector('[aria-pressed]')).toBeNull();
    const choose = screen.getByRole('button', { name: /^Choose items in Games/ });
    expect(games).toContainElement(choose);
    fireEvent.click(choose);
    expect(navigate).toHaveBeenCalledWith(scanReport.categories[2]?.category);
  });

  it('shows a slate lock and the protected count on a card with protected Items', async () => {
    const pending = mockScan();
    const protectedReport: ScanReport = {
      ...scanReport,
      categories: [
        category('cargo-target', 'Build output', [
          scanItem('/data/build/open', 100, 'regenerates', true, 'rm -- /data/build/open'),
          scanItem('/data/build/locked', 50, 'regenerates', true, 'rm -- /data/build/locked', {
            protected: true,
          }),
          scanItem('/data/build/mine', 25, 'your-call', false, 'rm -- /data/build/mine', {
            protected: true,
          }),
        ]),
        category('all-locked', 'Locked cache', [
          scanItem('/data/locked', 10, 'regenerates', true, 'rm -- /data/locked', {
            protected: true,
          }),
        ]),
        category('games', 'Games', [
          scanItem('/data/game', 30, 'your-call', false, 'rm -- /data/game'),
        ]),
      ],
    };
    const { container } = render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: protectedReport }));

    const [build, locked, games] = [
      ...container.querySelectorAll('.category-grid > .category-card'),
    ];
    const count = build?.querySelector('.category-card__protected');
    expect(count).toHaveTextContent('2 protected');
    expect(count?.querySelector('svg')).toHaveAttribute('aria-hidden', 'true');
    expect(within(count as HTMLElement).getByText('2 protected')).toHaveClass('mono');
    expect(games?.querySelector('.category-card__protected')).toBeNull();

    // Every unprotected emerald Item is selected, so the card reads fully on.
    const toggle = screen.getByRole('button', { name: 'Exclude Build output' });
    expect(toggle).toHaveAttribute('aria-pressed', 'true');
    expect([...getSelection()]).toEqual(['/data/build/open']);

    // An emerald card whose Items are all protected stays safe but has nothing to toggle.
    expect(locked).toHaveTextContent('1 protected');
    expect(locked?.querySelector('.badge--safe')).not.toBeNull();
    expect(locked?.querySelector('[aria-pressed]')).toBeNull();
    expect(screen.getByRole('button', { name: 'Open Locked cache' })).toBeInTheDocument();
  });

  it('applies the protected paths from get_settings on mount to the cards and selection', async () => {
    const laterReport: ScanReport = {
      ...scanReport,
      categories: [
        category('cargo-target', 'Build output', [
          scanItem('/data/work/target', 100, 'regenerates', true, 'rm -- /data/work/target'),
          scanItem('/data/workbench/target', 50, 'regenerates', true, 'rm -- /data/workbench'),
        ]),
      ],
    };
    await loadCachedReport(laterReport);
    // The Scan marked nothing, so the cached report seeds both emerald Items.
    expect([...getSelection()].sort()).toEqual(['/data/work/target', '/data/workbench/target']);
    const served = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'get_settings') {
        return {
          staleAfterDays: 14,
          agentCheckoutRoots: [],
          scanStaleAfterHours: 24,
          protectedPaths: ['/data/work'],
          excludedPaths: [],
          ignoredVolumes: [],
          disabledDetectors: [],
        };
      }
      return served?.(cmd, args);
    });

    const { container } = render(<Hosted volume={volume} onNavigate={navigate} />);

    const card = container.querySelector('.category-grid > .category-card');
    await waitFor(() =>
      expect(card?.querySelector('.category-card__protected')).toHaveTextContent('1 protected'),
    );
    expect(card?.querySelector('.category-card__protected svg')).not.toBeNull();
    expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'get_settings')).toHaveLength(1);
    expect([...getSelection()]).toEqual(['/data/workbench/target']);
    fireEvent.click(screen.getByRole('button', { name: 'Exclude Build output' }));
    fireEvent.click(screen.getByRole('button', { name: 'Include Build output' }));
    expect([...getSelection()]).toEqual(['/data/workbench/target']);
  });

  it('shows an empty Result without cards while keeping Capacity and the snapshot note', async () => {
    const pending = mockScan();
    const emptyReport: ScanReport = {
      ...scanReport,
      categories: scanReport.categories.map((result) => category(result.id, result.label, [])),
      denied: [],
    };
    const { container } = render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: emptyReport }));

    expect(screen.getByRole('heading', { name: 'Nothing to reclaim here' })).toBeInTheDocument();
    expect(container.querySelector('.empty-state__hint')).toHaveTextContent(
      `No reclaimable space was found on ${volume.mountPoint}.`,
    );
    expect(container.querySelector('.category-card')).toBeNull();
    expect(screen.queryByRole('heading', { name: 'What can go' })).not.toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Capacity' })).toBeInTheDocument();
    expect(screen.getByRole('note')).toBeInTheDocument();
  });

  it('lists every denied path with the count and reason below the cards', async () => {
    const pending = mockScan();
    const { container } = render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: scanReport }));

    expect(
      screen.getByRole('heading', { name: `${scanReport.denied.length} paths couldn't be read` }),
    ).toBeInTheDocument();
    expect(screen.getByText('Their size is not counted.')).toBeInTheDocument();
    const rows = [...container.querySelectorAll('.denied-list > li')];
    expect(rows).toHaveLength(scanReport.denied.length);
    for (const [index, denied] of scanReport.denied.entries()) {
      expect(rows[index]?.querySelector('.mono')).toHaveTextContent(denied.path);
      expect(rows[index]).toHaveTextContent(
        denied.reason === 'permission-denied' ? 'permission denied' : 'unreadable',
      );
    }
    expect(screen.getByRole('heading', { name: 'What can go' })).toBeInTheDocument();
  });

  it('uses the singular heading for one denied path alongside an empty Result', async () => {
    const pending = mockScan();
    const deniedReport: ScanReport = {
      ...scanReport,
      categories: [],
      denied: scanReport.denied.slice(0, 1),
    };
    const { container } = render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report: deniedReport }));

    expect(screen.getByRole('heading', { name: "1 path couldn't be read" })).toBeInTheDocument();
    expect(container.querySelector('.denied-list > li .mono')).toHaveTextContent(
      deniedReport.denied[0]?.path,
    );
    expect(screen.getByRole('heading', { name: 'Nothing to reclaim here' })).toBeInTheDocument();
  });

  it('lists errored results below the grid in the error tone, without a card', async () => {
    const pending = mockScan();
    const failed = category('failed', 'Broken cache', [], { error: 'probe failed' });
    const report: ScanReport = {
      ...scanReport,
      categories: [...scanReport.categories, failed],
      denied: [],
    };
    const { container } = render(<Hosted volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
    await act(async () => pending[0]?.resolve({ outcome: 'completed', report }));

    const errors = container.querySelector('.category-errors');
    expect(errors).toHaveTextContent(`${failed.label}: ${failed.error}`);
    expect(errors?.previousElementSibling).toHaveClass('category-section');
    expect(
      [...container.querySelectorAll('.category-card')].some((card) =>
        card.textContent?.includes(failed.label),
      ),
    ).toBe(false);
  });

  it('renders errored results with a shared label without duplicate React keys', async () => {
    const pending = mockScan();
    const first = category('first-probe', 'Shared label', [], { error: 'first failed' });
    const second = category('second-probe', 'Shared label', [], { error: 'second failed' });
    const report: ScanReport = {
      ...scanReport,
      categories: [first, second],
      denied: [],
    };
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});

    try {
      const { container } = render(<Hosted volume={volume} onNavigate={navigate} />);
      fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
      await act(async () => pending[0]?.resolve({ outcome: 'completed', report }));

      const lines = [...container.querySelectorAll('.category-errors > li')];
      expect(lines).toHaveLength(2);
      expect(lines[0]).toHaveTextContent('Shared label: first failed');
      expect(lines[1]).toHaveTextContent('Shared label: second failed');
      expect(
        consoleError.mock.calls.some(
          ([message]) =>
            typeof message === 'string' &&
            message.includes('Encountered two children with the same key'),
        ),
      ).toBe(false);
    } finally {
      consoleError.mockRestore();
    }
  });

  describe('Review plan', () => {
    it('keeps its disabled reason with an empty selection', async () => {
      await loadCachedReport({ ...scanReport, categories: [] });
      render(<Hosted volume={volume} onNavigate={navigate} />);
      await screen.findByText('v0.0.0-test');
      const button = screen.getByRole('button', { name: 'Review plan' });
      expect(button).toHaveAttribute('aria-disabled', 'true');
      expect(button).toHaveAttribute('aria-describedby');
      expect(button).toHaveAccessibleDescription(
        'Nothing is selected yet. Scan a Volume and choose Items to build a Plan.',
      );
      expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'build_plan')).toHaveLength(0);
    });

    it('is disabled when the cached report belongs to another Volume', async () => {
      await loadCachedReport(scanReport);
      expect(getSelection().size).toBeGreaterThan(0);
      render(<Hosted volume={{ ...volume, id: 'another-volume' }} onNavigate={navigate} />);
      await screen.findByText('v0.0.0-test');
      expect(screen.getByRole('button', { name: 'Review plan' })).toHaveAttribute(
        'aria-disabled',
        'true',
      );
    });

    it('requires a selected Item in the shown Volume report', async () => {
      await loadCachedReport(scanReport);
      act(() => {
        resetSelection();
        setItemSelected(
          scanItem('/elsewhere/orphan', 1, 'regenerates', false, 'rm -- /elsewhere/orphan'),
          true,
        );
      });
      render(<Hosted volume={volume} onNavigate={navigate} />);
      const button = screen.getByRole('button', { name: 'Review plan' });
      expect(button).toHaveAttribute('aria-disabled', 'true');
      expect(button).toHaveAccessibleDescription(
        'Nothing is selected yet. Scan a Volume and choose Items to build a Plan.',
      );
      expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'build_plan')).toHaveLength(0);
    });

    it('builds a Plan with only selected Items in the shown report', async () => {
      await loadCachedReport(scanReport);
      act(() => {
        resetSelection();
        setItemSelected(
          scanItem('/elsewhere/orphan', 1, 'regenerates', false, 'rm -- /elsewhere/orphan'),
          true,
        );
        setItemSelected(scanReport.categories[0].items[1], true);
      });
      mockReviewPlan();
      render(<Hosted volume={volume} onNavigate={navigate} />);
      fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
      expect(invoke).toHaveBeenCalledWith('build_plan', {
        selection: ['/data/build/second'],
        moves: [],
      });
    });

    it('opens with only a queued move and sends the moves of the shown report', async () => {
      await loadCachedReport(scanReport);
      act(() => {
        resetSelection();
        queueMove('/elsewhere/disk.qcow2', '/mnt/archive');
        queueMove('/data/build/second', '/mnt/archive');
      });
      mockReviewPlan();
      render(<Hosted volume={volume} onNavigate={navigate} />);
      const button = screen.getByRole('button', { name: 'Review plan' });
      expect(button).not.toHaveAttribute('aria-disabled');
      fireEvent.click(button);
      expect(invoke).toHaveBeenCalledWith('build_plan', {
        selection: [],
        moves: [{ path: '/data/build/second', targetDir: '/mnt/archive' }],
      });
      await screen.findByRole('list', { name: 'Steps, in Run order' });
      fireEvent.click(screen.getByRole('button', { name: 'Dry run' }));
      await screen.findByRole('list', { name: 'Steps with preflight results' });
      expect(invoke).toHaveBeenCalledWith('preflight', {
        selection: [],
        moves: [{ path: '/data/build/second', targetDir: '/mnt/archive' }],
        reviewedFingerprint: reviewPlan.fingerprint,
      });
      fireEvent.click(screen.getByRole('button', { name: 'Start run' }));
      expect(invoke).toHaveBeenCalledWith('start_run', {
        selection: [],
        moves: [{ path: '/data/build/second', targetDir: '/mnt/archive' }],
        reviewedFingerprint: reviewPlan.fingerprint,
        approveGates: false,
        onEvent: expect.any(Channel),
      });
    });

    it('is disabled while a Scan is running over a cached report', async () => {
      await loadCachedReport(scanReport);
      const pending = mockScan();
      render(<Hosted volume={volume} onNavigate={navigate} />);
      await screen.findByText('v0.0.0-test');
      fireEvent.click(screen.getAllByRole('button', { name: 'Rescan' })[0]);
      expect(screen.getByRole('button', { name: 'Review plan' })).toHaveAttribute(
        'aria-disabled',
        'true',
      );
      await act(async () => pending[0]?.resolve({ outcome: 'cancelled' }));
    });

    it('opens a modal Plan for exactly the selected paths', async () => {
      await loadCachedReport(scanReport);
      selectReviewItems();
      mockReviewPlan();
      render(<Hosted volume={volume} onNavigate={navigate} />);
      const button = screen.getByRole('button', { name: 'Review plan' });
      expect(button).not.toHaveAttribute('aria-disabled');
      expect(button).toHaveAttribute('aria-haspopup', 'dialog');
      expect(button).toHaveAttribute('aria-expanded', 'false');
      expect(button.closest('.action-tooltip')).toBeNull();
      fireEvent.click(button);
      expect(invoke).toHaveBeenCalledWith('build_plan', { selection: reviewPaths, moves: [] });
      const dialog = await screen.findByRole('dialog', { name: /3 Steps on \/data/ });
      expect(dialog).toHaveAttribute('aria-modal', 'true');
      expect(dialog).toHaveAccessibleName(/3 Steps on \/data/);
      expect(button).toHaveAttribute('aria-expanded', 'true');
      expect(button.closest('.review-host')).toHaveAttribute('inert');
      expect(button.closest('.review-host')).toHaveAttribute('aria-hidden', 'true');
      expect(runCalls()).toHaveLength(0);
    });

    it.each(['Escape', 'Cancel'])(
      'closes on %s and restores focus to Review plan',
      async (close) => {
        await loadCachedReport(scanReport);
        mockReviewPlan();
        render(<Hosted volume={volume} onNavigate={navigate} />);
        const button = screen.getByRole('button', { name: 'Review plan' });
        fireEvent.click(button);
        const dialog = await screen.findByRole('dialog', { name: /Steps on \/data/ });
        if (close === 'Escape') fireEvent.keyDown(dialog, { key: 'Escape' });
        else fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
        expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
        expect(document.activeElement).toBe(button);
        expect(runCalls()).toHaveLength(0);
      },
    );

    it('keeps the sheet open when its backdrop is clicked', async () => {
      await loadCachedReport(scanReport);
      mockReviewPlan();
      const { container } = render(<Hosted volume={volume} onNavigate={navigate} />);
      fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
      await screen.findByRole('list', { name: 'Steps, in Run order' });
      const backdrop = container.querySelector('.review-sheet__backdrop');
      expect(backdrop).not.toBeNull();
      if (backdrop) fireEvent.click(backdrop);
      expect(screen.getByRole('dialog')).toBeInTheDocument();
      expect(runCalls()).toHaveLength(0);
    });

    it('keeps the opening selection for Dry run and Start run after the store changes', async () => {
      await loadCachedReport(scanReport);
      selectReviewItems();
      mockReviewPlan();
      const onStartRun = vi.fn();
      render(<Hosted volume={volume} onNavigate={navigate} onStartRun={onStartRun} />);
      fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
      await screen.findByRole('list', { name: 'Steps, in Run order' });
      expect(invoke).toHaveBeenCalledWith('build_plan', { selection: reviewPaths, moves: [] });
      act(() => resetSelection());
      fireEvent.click(screen.getByRole('button', { name: 'Dry run' }));
      await screen.findByRole('list', { name: 'Steps with preflight results' });
      expect(invoke).toHaveBeenCalledWith('preflight', {
        selection: reviewPaths,
        moves: [],
        reviewedFingerprint: reviewPlan.fingerprint,
      });
      expect(runCalls()).toHaveLength(0);
      fireEvent.click(screen.getByRole('button', { name: 'Start run' }));
      expect(runCalls()).toHaveLength(1);
      expect(invoke).toHaveBeenCalledWith('start_run', {
        selection: reviewPaths,
        moves: [],
        reviewedFingerprint: 'a1b2c3d4e5f60718',
        approveGates: false,
        onEvent: expect.any(Channel),
      });
      expect(onStartRun).toHaveBeenCalledOnce();
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });

    it('closes a review when the shown Volume changes before Start run', async () => {
      await loadCachedReport(scanReport);
      selectReviewItems();
      mockReviewPlan();
      const onReviewOpenChange = vi.fn();
      const onStartRun = vi.fn();
      const { rerender } = render(
        <Hosted
          volume={volume}
          onNavigate={navigate}
          onReviewOpenChange={onReviewOpenChange}
          onStartRun={onStartRun}
        />,
      );
      fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
      await screen.findByRole('dialog', { name: /3 Steps on \/data/ });

      rerender(
        <Hosted
          volume={{ ...volume, id: 'other-volume', mountPoint: '/other' }}
          onNavigate={navigate}
          onReviewOpenChange={onReviewOpenChange}
          onStartRun={onStartRun}
        />,
      );
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
      expect(screen.queryByText(/Steps on \/other/)).not.toBeInTheDocument();
      expect(runCalls()).toHaveLength(0);
      expect(onStartRun).not.toHaveBeenCalled();
      expect(onReviewOpenChange).toHaveBeenLastCalledWith(false);

      rerender(
        <Hosted
          volume={volume}
          onNavigate={navigate}
          onReviewOpenChange={onReviewOpenChange}
          onStartRun={onStartRun}
        />,
      );
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
      expect(runCalls()).toHaveLength(0);
    });

    it('keeps the opening mount point when the same Volume is renamed', async () => {
      await loadCachedReport(scanReport);
      mockReviewPlan();
      const { rerender } = render(<Hosted volume={volume} onNavigate={navigate} />);
      fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
      await screen.findByRole('dialog', { name: /Steps on \/data/ });

      rerender(<Hosted volume={{ ...volume, mountPoint: '/renamed' }} onNavigate={navigate} />);
      expect(screen.getByRole('dialog')).toHaveAccessibleName(/Steps on \/data/);
      expect(screen.queryByRole('dialog', { name: /Steps on \/renamed/ })).not.toBeInTheDocument();
    });
  });

  describe('review request', () => {
    function buildCalls() {
      return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'build_plan');
    }

    // The cached report is stale, so its banner is a status too: find the notice by its text.
    async function findNotice(text: RegExp) {
      const notice = (await screen.findByText(text)).closest('[role="status"]');
      expect(notice).not.toBeNull();
      return notice as HTMLElement;
    }

    it('opens the review sheet for only the requested paths in the Scan, once', async () => {
      await loadCachedReport(scanReport);
      mockReviewPlan();
      const onReviewOpenChange = vi.fn();
      const onReviewRequestHandled = vi.fn();
      const reviewRequest = ['/elsewhere/orphan', '/data/build/second'];
      const { rerender } = render(
        <Hosted
          volume={volume}
          onNavigate={navigate}
          onReviewOpenChange={onReviewOpenChange}
          reviewRequest={reviewRequest}
          onReviewRequestHandled={onReviewRequestHandled}
        />,
      );
      const dialog = await screen.findByRole('dialog', { name: /Steps on \/data/ });
      expect(dialog).toHaveAttribute('aria-modal', 'true');
      expect(buildCalls()).toEqual([
        ['build_plan', { selection: ['/data/build/second'], moves: [] }],
      ]);
      expect(onReviewOpenChange).toHaveBeenCalledExactlyOnceWith(true);
      expect(onReviewRequestHandled).toHaveBeenCalledOnce();
      expect(screen.queryByText(/no longer in this Scan/)).not.toBeInTheDocument();
      expect(screen.queryByText(/Review is not available/)).not.toBeInTheDocument();
      const button = screen.getByRole('button', { name: 'Review plan', hidden: true });
      expect(button).toHaveAttribute('aria-expanded', 'true');
      expect(button.closest('.review-host')).toHaveAttribute('inert');
      expect(runCalls()).toHaveLength(0);

      fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
      rerender(
        <Hosted
          volume={volume}
          onNavigate={navigate}
          onReviewOpenChange={onReviewOpenChange}
          reviewRequest={reviewRequest}
          onReviewRequestHandled={onReviewRequestHandled}
        />,
      );
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
      expect(onReviewRequestHandled).toHaveBeenCalledOnce();
      expect(buildCalls()).toHaveLength(1);
    });

    it('drops a request while a Run is running', async () => {
      await loadCachedReport(scanReport);
      vi.mocked(invoke).mockImplementation(async (cmd, args) => {
        if (cmd === 'start_run') return new Promise(() => {});
        if (cmd === 'build_plan') return reviewPlan;
        return defaultInvoke?.(cmd, args);
      });
      act(() => beginRun(reviewPaths, [], reviewPlan));
      const onReviewOpenChange = vi.fn();
      const onReviewRequestHandled = vi.fn();
      render(
        <Hosted
          volume={volume}
          onNavigate={navigate}
          onReviewOpenChange={onReviewOpenChange}
          reviewRequest={['/data/build/second']}
          onReviewRequestHandled={onReviewRequestHandled}
        />,
      );
      await screen.findByText('v0.0.0-test');
      expect(onReviewRequestHandled).toHaveBeenCalledOnce();
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
      expect(await findNotice(/Review is not available/)).toHaveTextContent(
        'A Run is already running. Review is not available right now.',
      );
      expect(onReviewOpenChange).not.toHaveBeenCalled();
      expect(buildCalls()).toHaveLength(0);
      expect(runCalls()).toHaveLength(1);
    });

    it('drops a request with no path in the current Scan', async () => {
      await loadCachedReport(scanReport);
      mockReviewPlan();
      const onReviewOpenChange = vi.fn();
      const onReviewRequestHandled = vi.fn();
      render(
        <Hosted
          volume={volume}
          onNavigate={navigate}
          onReviewOpenChange={onReviewOpenChange}
          reviewRequest={['/elsewhere/orphan']}
          onReviewRequestHandled={onReviewRequestHandled}
        />,
      );
      await screen.findByText('v0.0.0-test');
      expect(onReviewRequestHandled).toHaveBeenCalledOnce();
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
      const notice = await findNotice(/no longer in this Scan/);
      expect(notice).toBeVisible();
      expect(notice).toHaveTextContent(
        'Those paths are no longer in this Scan of /data, so there is nothing to review again.',
      );
      expect(within(notice).getByText('/data')).toHaveClass('mono');
      expect(onReviewOpenChange).not.toHaveBeenCalled();
      expect(buildCalls()).toHaveLength(0);
    });

    it('clears the dropped-request notice once the user opens a review', async () => {
      await loadCachedReport(scanReport);
      mockReviewPlan();
      render(
        <Hosted volume={volume} onNavigate={navigate} reviewRequest={['/elsewhere/orphan']} />,
      );
      await findNotice(/no longer in this Scan/);
      fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
      const dialog = await screen.findByRole('dialog', { name: /Steps on \/data/ });
      expect(screen.queryByText(/no longer in this Scan/)).not.toBeInTheDocument();
      fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
      expect(screen.queryByText(/no longer in this Scan/)).not.toBeInTheDocument();
    });

    it('clears the dropped-request notice when a Scan starts', async () => {
      await loadCachedReport(scanReport);
      render(
        <Hosted volume={volume} onNavigate={navigate} reviewRequest={['/elsewhere/orphan']} />,
      );
      await findNotice(/no longer in this Scan/);
      const pending = mockScan();
      fireEvent.click(screen.getAllByRole('button', { name: 'Rescan' })[0]);
      expect(screen.queryByText(/no longer in this Scan/)).not.toBeInTheDocument();
      await act(async () => pending[0]?.resolve({ outcome: 'cancelled' }));
    });

    it('replaces the notice when a new request arrives', async () => {
      await loadCachedReport(scanReport);
      mockReviewPlan();
      const { rerender } = render(
        <Hosted volume={volume} onNavigate={navigate} reviewRequest={['/elsewhere/orphan']} />,
      );
      await findNotice(/no longer in this Scan/);
      rerender(
        <Hosted volume={volume} onNavigate={navigate} reviewRequest={['/data/build/second']} />,
      );
      await screen.findByRole('dialog', { name: /Steps on \/data/ });
      expect(screen.queryByText(/no longer in this Scan/)).not.toBeInTheDocument();
    });
  });

  describe('with a cached Scan', () => {
    afterEach(() => {
      vi.useRealTimers();
    });

    it('shows the age of a fresh cached Scan in mono, without a stale banner', async () => {
      vi.useFakeTimers({ toFake: ['Date'] });
      vi.setSystemTime(NOW_SECS * 1_000);
      await loadCachedReport({ ...scanReport, scannedAt: NOW_SECS - 3 * HOUR_SECS });
      render(<Hosted volume={volume} onNavigate={navigate} />);
      await screen.findByText('v0.0.0-test');
      expect(screen.getByText('Scanned 3 hours ago')).toHaveClass('mono');
      expect(screen.getByRole('region', { name: 'Capacity' })).toBeInTheDocument();
      expect(screen.queryByRole('status')).not.toBeInTheDocument();
      expect(screen.getAllByRole('button', { name: 'Rescan' })).toHaveLength(1);
    });

    it('shows a stale banner over the cached data and rescans from it', async () => {
      vi.useFakeTimers({ toFake: ['Date'] });
      vi.setSystemTime(NOW_SECS * 1_000);
      await loadCachedReport({ ...scanReport, scannedAt: NOW_SECS - 25 * HOUR_SECS });
      render(<Hosted volume={volume} onNavigate={navigate} />);
      await screen.findByText('v0.0.0-test');
      expect(screen.getByText('Scanned 1 day ago')).toHaveClass('mono');
      const banner = screen.getByRole('status');
      expect(banner).toHaveTextContent('This is the last Scan of /data');
      expect(banner).toHaveTextContent('may be out of date');
      expect(screen.getByRole('region', { name: 'Capacity' })).toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'Open Build output' })).toBeInTheDocument();
      const rescan = within(banner).getByRole('button', { name: 'Rescan' });
      expect(rescan).toBeEnabled();
      fireEvent.click(rescan);
      expect(invoke).toHaveBeenCalledWith('start_scan', {
        volumeId: volume.id,
        onProgress: expect.any(Channel),
      });
    });

    it('is not stale at exactly the threshold', async () => {
      vi.useFakeTimers({ toFake: ['Date'] });
      vi.setSystemTime(NOW_SECS * 1_000);
      await loadCachedReport({ ...scanReport, scannedAt: NOW_SECS - 24 * HOUR_SECS });
      render(<Hosted volume={volume} onNavigate={navigate} />);
      await screen.findByText('v0.0.0-test');
      expect(screen.getByText('Scanned 1 day ago')).toHaveClass('mono');
      expect(screen.queryByRole('status')).not.toBeInTheDocument();
    });

    it("disables the banner's Rescan with the header's reason while another Volume scans", async () => {
      vi.useFakeTimers({ toFake: ['Date'] });
      vi.setSystemTime(NOW_SECS * 1_000);
      await loadCachedReport({ ...scanReport, scannedAt: NOW_SECS - 25 * HOUR_SECS });
      const { rerender } = render(
        <Hosted volume={{ ...volume, id: 'other', mountPoint: '/other' }} onNavigate={navigate} />,
      );
      await screen.findByText('v0.0.0-test');
      await act(async () => {
        fireEvent.click(screen.getByRole('button', { name: 'Scan /other' }));
      });
      rerender(<Hosted volume={volume} onNavigate={navigate} />);
      const rescan = within(screen.getByRole('status')).getByRole('button', { name: 'Rescan' });
      expect(rescan).toBeDisabled();
      expect(rescan).toHaveAccessibleDescription('A Scan is already running.');
    });

    it('ages the Scan and shows the stale banner while the Overview sits idle', async () => {
      vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
      vi.setSystemTime(NOW_SECS * 1_000);
      await loadCachedReport({ ...scanReport, scannedAt: NOW_SECS - 23 * HOUR_SECS });
      render(<Hosted volume={volume} onNavigate={navigate} />);
      await screen.findByText('v0.0.0-test');
      expect(screen.getByText('Scanned 23 hours ago')).toBeInTheDocument();
      expect(screen.queryByRole('status')).not.toBeInTheDocument();

      act(() => vi.advanceTimersByTime(2 * HOUR_SECS * 1_000));

      // 25 hours reads as a day.
      expect(screen.getByText('Scanned 1 day ago')).toBeInTheDocument();
      const banner = screen.getByRole('status');
      expect(banner).toHaveTextContent('This is the last Scan of /data');
      expect(within(banner).getByRole('button', { name: 'Rescan' })).toBeEnabled();
    });

    it('refreshes the Scan age when the window regains focus', async () => {
      vi.useFakeTimers({ toFake: ['Date'] });
      vi.setSystemTime(NOW_SECS * 1_000);
      await loadCachedReport({ ...scanReport, scannedAt: NOW_SECS - 3 * HOUR_SECS });
      render(<Hosted volume={volume} onNavigate={navigate} />);
      await screen.findByText('v0.0.0-test');
      vi.setSystemTime((NOW_SECS + 2 * HOUR_SECS) * 1_000);
      expect(screen.getByText('Scanned 3 hours ago')).toBeInTheDocument();
      fireEvent.focus(window);
      expect(screen.getByText('Scanned 5 hours ago')).toBeInTheDocument();
    });

    it('stops its clock on unmount', async () => {
      vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
      vi.setSystemTime(NOW_SECS * 1_000);
      await loadCachedReport({ ...scanReport, scannedAt: NOW_SECS - 3 * HOUR_SECS });
      const { unmount } = render(<Hosted volume={volume} onNavigate={navigate} />);
      await screen.findByText('v0.0.0-test');
      expect(vi.getTimerCount()).toBe(1);
      unmount();
      expect(vi.getTimerCount()).toBe(0);
    });

    it('keeps the first-run state when there is no cached Scan', async () => {
      vi.useFakeTimers({ toFake: ['Date'] });
      vi.setSystemTime(NOW_SECS * 1_000);
      await act(async () => loadCached(volume.id));
      render(<Hosted volume={volume} onNavigate={navigate} />);
      await screen.findByText('v0.0.0-test');
      expect(screen.getByText('No Scan yet')).toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'Scan /data' })).toBeEnabled();
      expect(screen.queryByText(/^Scanned /)).not.toBeInTheDocument();
      expect(screen.queryByRole('status')).not.toBeInTheDocument();
    });

    it('keeps the first-run state when the cached Scan has an unexpected shape', async () => {
      const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
      try {
        vi.mocked(invoke).mockImplementation(async (cmd, args) => {
          if (cmd === 'load_cached_scan') return { report: {} };
          return defaultInvoke?.(cmd, args);
        });
        await act(async () => loadCached(volume.id));
        render(<Hosted volume={volume} onNavigate={navigate} />);
        await screen.findByText('v0.0.0-test');
        expect(screen.getByText('No Scan yet')).toBeInTheDocument();
        expect(screen.getByRole('button', { name: 'Scan /data' })).toBeEnabled();
        expect(consoleError).toHaveBeenCalledWith(
          '[leteo] discarding a cached Scan of an unexpected shape',
        );
      } finally {
        consoleError.mockRestore();
      }
    });
  });

  it('holds no sample data: no numbers in its source', () => {
    expect(overviewTsx).not.toBe('');
    // A digit glued to a letter is an identifier such as <h2>, not a value.
    expect(overviewTsx).not.toMatch(/(?<![A-Za-z])\d/);
  });
});
