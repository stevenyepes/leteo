import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import { resetRun } from '../state/run';
import { loadCached, resetScan } from '../state/scan';
import { resetSelection } from '../state/selection';
import { SystemApps } from './SystemApps';
import type { VolumeOption } from './VolumePicker';

const volume: VolumeOption = {
  id: 'volume-uuid',
  mountPoint: '/home',
  fsType: 'ext4',
  encrypted: false,
  used: '20 GB',
  free: '30 GB',
};
const navigate = vi.fn();
const defaultInvoke = vi.mocked(invoke).getMockImplementation();

const HOUR_SECS = 3_600;
const nowSecs = () => Math.floor(Date.now() / 1000);

const FIREFOX_NOTE = 'Close Firefox first.';

function scanItem(path: string, changes: Partial<ScanItem> = {}): ScanItem {
  return {
    path,
    category: 'system-apps',
    safety: 'regenerates',
    clean: { kind: 'remove-tree', path },
    sizeBytes: 10_000_000,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'thumbnails',
    label: 'Thumbnails',
    recurrenceTip: null,
    note: null,
    unavailable: null,
    preselected: false,
    protected: false,
    sizeComplete: true,
    command: `rm -rf -- ${path}`,
    ...changes,
  };
}

const EMERALD: readonly ScanItem[] = [
  scanItem('/home/u/.cache/thumbnails', { detector: 'thumbnails', label: 'Thumbnails' }),
  scanItem('/home/u/.cache/JetBrains/IntelliJIdea2024.1', {
    detector: 'jetbrains',
    label: 'JetBrains IDE cache',
  }),
  scanItem('/home/u/.config/Code/Cache', { detector: 'vscode', label: 'VS Code cache' }),
  scanItem('/home/u/.cache/mozilla/firefox/abc.default/cache2', {
    detector: 'firefox',
    label: 'Firefox cache',
    note: FIREFOX_NOTE,
  }),
  scanItem('/home/u/.cache/chromium/Default/Cache', {
    detector: 'chromium',
    label: 'Browser cache',
    note: 'Close the browser first.',
  }),
  scanItem('/home/u/.cache/fontconfig', { detector: 'cachedir-tag', label: 'Cache directory' }),
];

const AMBER: readonly ScanItem[] = [
  scanItem('/home/u/.local/share/Trash', {
    safety: 'your-call',
    detector: 'trash',
    label: 'Trash',
  }),
  scanItem('/home/u/.cache/huge-model', {
    safety: 'your-call',
    detector: 'cache-remainder',
    label: 'Cache entry',
  }),
];

function category(id: string, items: ScanItem[]): CategoryResult {
  return {
    id,
    category: 'system-apps',
    label: id,
    items,
    readings: [],
    totalBytes: items.reduce((total, item) => total + item.sizeBytes, 0),
    error: null,
    denied: null,
  };
}

// One result per detector, as the Scan reports them.
function systemApps(items: readonly ScanItem[]): CategoryResult[] {
  const byDetector = new Map<string, ScanItem[]>();
  for (const item of items) {
    byDetector.set(item.detector, [...(byDetector.get(item.detector) ?? []), item]);
  }
  return [...byDetector].map(([id, entries]) => category(id, entries));
}

const BUILD_OUTPUT: CategoryResult = {
  ...category('cargo-target', [
    scanItem('/home/u/code/a/target', {
      category: 'build-artifacts',
      detector: 'cargo-target',
      label: 'Rust build output',
    }),
  ]),
  category: 'build-artifacts',
};

function report(categories: CategoryResult[]): ScanReport {
  return {
    volume: {
      uuid: volume.id,
      fsType: 'ext4',
      encrypted: false,
      sizeBytes: 1_000_000_000,
      usedBytes: 600_000_000,
      availBytes: 300_000_000,
      mounts: [{ target: '/home', fsroot: '/', subvolume: null, options: ['rw'] }],
      containsHome: true,
    },
    categories,
    denied: [],
    unclaimedBytes: 0,
    durationMs: 900,
    scannedAt: nowSecs(),
    snapperConfigured: false,
    pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
  };
}

// Serves `scan` as the Volume's cached Scan and loads it, which seeds the selection.
async function loadReport(scan: ScanReport) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'load_cached_scan')
      return { report: scan, staleAfterSecs: 24 * HOUR_SECS, staleAfterDays: 14 };
    return defaultInvoke?.(cmd, args);
  });
  await act(async () => loadCached(volume.id));
}

function toggleOf(path: string): HTMLElement {
  const escaped = path.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return screen.getByRole('button', { name: new RegExp(`^(Include|Exclude) ${escaped}$`) });
}

// The row of `path`: the list item holding its toggle.
function row(path: string): HTMLElement {
  const item = toggleOf(path).closest('li');
  if (!item) throw new Error(`no row for ${path}`);
  return item;
}

describe('SystemApps', () => {
  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
      resetRun();
    });
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
    navigate.mockClear();
  });

  it('shows the title of the rail entry', () => {
    render(<SystemApps volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('heading', { level: 1, name: 'System & apps' })).toBeInTheDocument();
  });

  it('starts with no row ticked', async () => {
    await loadReport(report(systemApps([...EMERALD, ...AMBER])));
    render(<SystemApps volume={volume} onNavigate={navigate} />);
    const table = screen.getByRole('region', { name: 'System & apps' });
    const toggles = within(table).getAllByRole('button', { name: /^(Include|Exclude) / });
    expect(toggles).toHaveLength(8);
    for (const toggle of toggles) {
      expect(toggle).toHaveAttribute('aria-pressed', 'false');
    }
  });

  it('leaves Trash and an amber cache entry unticked on Select all, and counts them', async () => {
    await loadReport(report(systemApps([...EMERALD, ...AMBER])));
    render(<SystemApps volume={volume} onNavigate={navigate} />);
    const selectAll = screen.getByRole('button', { name: 'Select all' });
    expect(selectAll).toHaveAccessibleDescription('2 amber Items left out — tick them one by one');
    fireEvent.click(selectAll);
    for (const item of EMERALD) {
      expect(toggleOf(item.path)).toHaveAttribute('aria-pressed', 'true');
    }
    for (const item of AMBER) {
      expect(toggleOf(item.path)).toHaveAttribute('aria-pressed', 'false');
    }
    expect(screen.getByRole('region', { name: 'Selected' })).toHaveTextContent('6 of 8 Items');
  });

  it('shows the Firefox note on the Firefox row', async () => {
    await loadReport(report(systemApps([...EMERALD, ...AMBER])));
    render(<SystemApps volume={volume} onNavigate={navigate} />);
    const firefox = '/home/u/.cache/mozilla/firefox/abc.default/cache2';
    expect(within(row(firefox)).getByText(FIREFOX_NOTE)).toBeInTheDocument();
    expect(
      within(row('/home/u/.cache/thumbnails')).queryByText(FIREFOX_NOTE),
    ).not.toBeInTheDocument();
  });

  it("badges each row with its detector's label, emerald or amber by its safety", async () => {
    await loadReport(report(systemApps([...EMERALD, ...AMBER])));
    render(<SystemApps volume={volume} onNavigate={navigate} />);
    for (const item of EMERALD) {
      expect(within(row(item.path)).getByText(item.label)).toHaveClass(
        'category-table__badge--emerald',
      );
    }
    for (const item of AMBER) {
      expect(row(item.path)).toHaveClass('category-table__row--decision');
      expect(within(row(item.path)).getByText(item.label)).toHaveClass(
        'category-table__badge--amber',
      );
    }
  });

  it('groups the rows by Section, with no admin section without a privileged Item', async () => {
    await loadReport(report(systemApps([...EMERALD, ...AMBER])));
    render(<SystemApps volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Section' }));
    expect(screen.getByRole('heading', { name: 'Your account' })).toBeInTheDocument();
    expect(
      within(screen.getByRole('list', { name: 'Your account' })).getAllByRole('listitem'),
    ).toHaveLength(8);
    expect(screen.queryByRole('heading', { name: 'Needs admin rights' })).not.toBeInTheDocument();
  });

  it('sets a privileged Item apart under Needs admin rights, with its gated lock', async () => {
    const CORES = '/var/lib/systemd/coredump';
    const THUMBNAILS = '/home/u/.cache/thumbnails';
    const cores = scanItem(CORES, {
      clean: { kind: 'privileged', op: { op: 'coredump-clean' } },
      command: 'coredumpctl --vacuum',
      detector: 'coredump',
      label: 'Core dumps',
    });
    await loadReport(report(systemApps([cores, scanItem(THUMBNAILS)])));
    render(<SystemApps volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Section' }));

    expect(screen.getByRole('heading', { name: 'Needs admin rights' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Your account' })).toBeInTheDocument();
    const admin = screen.getByRole('list', { name: 'Needs admin rights' });
    expect(within(admin).getAllByRole('listitem')).toEqual([row(CORES)]);
    const account = screen.getByRole('list', { name: 'Your account' });
    expect(within(account).getAllByRole('listitem')).toEqual([row(THUMBNAILS)]);

    const gated = within(row(CORES)).getByText('Core dumps');
    expect(gated.querySelector('svg')).not.toBeNull();
    expect(within(gated).getByText(/Gated/)).toHaveClass('visually-hidden');
    const plain = within(row(THUMBNAILS)).getByText('Thumbnails');
    expect(plain.querySelector('svg')).toBeNull();
    expect(plain).not.toHaveTextContent(/Gated/);
  });

  it('lists the System & apps Items and no other Category', async () => {
    await loadReport(report([...systemApps(EMERALD), BUILD_OUTPUT]));
    render(<SystemApps volume={volume} onNavigate={navigate} />);
    const table = screen.getByRole('region', { name: 'System & apps' });
    expect(within(table).getByText('/home/u/.cache/thumbnails')).toBeInTheDocument();
    expect(within(table).queryByText('/home/u/code/a/target')).not.toBeInTheDocument();
  });

  it('says so when the search matches no Item', async () => {
    await loadReport(report(systemApps([...EMERALD, ...AMBER])));
    render(<SystemApps volume={volume} onNavigate={navigate} />);
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search paths and names' }), {
      target: { value: 'no-such-path' },
    });
    expect(screen.getByText(/No Items match/)).toHaveTextContent('No Items match no-such-path.');
    expect(screen.queryByRole('button', { name: /^(Include|Exclude) / })).not.toBeInTheDocument();
  });

  it('shows its own empty state for a Scan without app caches', async () => {
    await loadReport(report([category('thumbnails', []), BUILD_OUTPUT]));
    render(<SystemApps volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('heading', { name: 'No app caches found' })).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'System & apps' })).not.toBeInTheDocument();
    expect(screen.queryByText(/nothing to free/i)).not.toBeInTheDocument();
  });
});
