import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import { resetRun } from '../state/run';
import { loadCached, resetScan } from '../state/scan';
import { resetSelection } from '../state/selection';
import { PackageCaches } from './PackageCaches';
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

const CARGO_NOTE = 'Close running cargo builds first.';

function scanItem(path: string, changes: Partial<ScanItem> = {}): ScanItem {
  return {
    path,
    category: 'package-caches',
    safety: 'regenerates',
    clean: { kind: 'remove-tree', path },
    sizeBytes: 10_000_000,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'npm',
    label: 'npm cache',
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

function toolchain(name: string): ScanItem {
  const argv = ['rustup', 'toolchain', 'uninstall', name];
  return scanItem(`/home/u/.rustup/toolchains/${name}`, {
    safety: 'your-call',
    clean: { kind: 'tool-command', argv },
    detector: 'rustup-toolchain',
    label: 'Rust toolchain',
    command: argv.join(' '),
  });
}

const EMERALD: readonly ScanItem[] = [
  scanItem('/home/u/.npm/_cacache', {
    detector: 'npm',
    label: 'npm cache',
    command: 'npm cache clean --force --cache /home/u/.npm',
  }),
  scanItem('/home/u/.local/share/pnpm/store', {
    detector: 'pnpm',
    label: 'pnpm store',
    command: 'pnpm store prune --store-dir /home/u/.local/share/pnpm/store',
  }),
  scanItem('/home/u/.cache/yarn', {
    detector: 'yarn',
    label: 'yarn cache',
    command: 'yarn cache clean --cache-folder /home/u/.cache/yarn',
  }),
  scanItem('/home/u/.bun/install/cache', {
    detector: 'bun',
    label: 'bun cache',
    command: 'bun pm cache rm',
  }),
  scanItem('/home/u/.cargo/registry', {
    detector: 'cargo-registry',
    label: 'Rust crate registry',
    note: CARGO_NOTE,
  }),
  scanItem('/home/u/.cargo/git', {
    detector: 'cargo-git',
    label: 'Rust git dependencies',
    note: CARGO_NOTE,
  }),
];

const TOOLCHAINS: readonly ScanItem[] = [
  toolchain('stable-x86_64-unknown-linux-gnu'),
  toolchain('nightly-x86_64-unknown-linux-gnu'),
];

function category(id: string, items: ScanItem[]): CategoryResult {
  return {
    id,
    category: 'package-caches',
    label: id,
    items,
    readings: [],
    totalBytes: items.reduce((total, item) => total + item.sizeBytes, 0),
    error: null,
    denied: null,
  };
}

// One result per detector, as the Scan reports them.
function packageCaches(items: readonly ScanItem[]): CategoryResult[] {
  const byDetector = new Map<string, ScanItem[]>();
  for (const item of items) {
    byDetector.set(item.detector, [...(byDetector.get(item.detector) ?? []), item]);
  }
  return [...byDetector].map(([id, entries]) => category(id, entries));
}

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

describe('PackageCaches', () => {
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

  it('shows the title', () => {
    render(<PackageCaches volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('heading', { level: 1, name: 'Package caches' })).toBeInTheDocument();
  });

  it('starts with no row ticked', async () => {
    await loadReport(report(packageCaches([...EMERALD, ...TOOLCHAINS])));
    render(<PackageCaches volume={volume} onNavigate={navigate} />);
    const table = screen.getByRole('region', { name: 'Package caches' });
    expect(within(table).getAllByRole('button', { name: /^(Include|Exclude) / })).toHaveLength(8);
    for (const toggle of within(table).getAllByRole('button', { name: /^(Include|Exclude) / })) {
      expect(toggle).toHaveAttribute('aria-pressed', 'false');
    }
  });

  it('ticks only the six emerald rows on Select all, and counts the amber ones left out', async () => {
    await loadReport(report(packageCaches([...EMERALD, ...TOOLCHAINS])));
    render(<PackageCaches volume={volume} onNavigate={navigate} />);
    const selectAll = screen.getByRole('button', { name: 'Select all' });
    expect(selectAll).toHaveAccessibleDescription('2 amber Items left out — tick them one by one');
    fireEvent.click(selectAll);
    for (const item of EMERALD) {
      expect(toggleOf(item.path)).toHaveAttribute('aria-pressed', 'true');
    }
    for (const item of TOOLCHAINS) {
      expect(toggleOf(item.path)).toHaveAttribute('aria-pressed', 'false');
    }
    expect(screen.getByRole('region', { name: 'Selected' })).toHaveTextContent('6 of 8 Items');
  });

  it('shows a rustup toolchain as amber, with its command, and refuses it with a reason', async () => {
    await loadReport(report(packageCaches([...EMERALD, ...TOOLCHAINS])));
    render(<PackageCaches volume={volume} onNavigate={navigate} />);
    const path = '/home/u/.rustup/toolchains/stable-x86_64-unknown-linux-gnu';
    expect(row(path)).toHaveClass('category-table__row--decision');
    expect(
      within(row(path)).getByText('rustup toolchain uninstall stable-x86_64-unknown-linux-gnu'),
    ).toBeInTheDocument();
    const toggle = toggleOf(path);
    expect(toggle).toBeDisabled();
    expect(toggle).toHaveAccessibleDescription(/cannot run rustup toolchain uninstall yet/);
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-pressed', 'false');
  });

  it('leaves the emerald rows selectable', async () => {
    await loadReport(report(packageCaches([...EMERALD, ...TOOLCHAINS])));
    render(<PackageCaches volume={volume} onNavigate={navigate} />);
    for (const item of EMERALD) {
      expect(toggleOf(item.path)).toBeEnabled();
      expect(row(item.path)).not.toHaveClass('category-table__row--decision');
    }
  });

  it('shows the cargo note on the cargo rows', async () => {
    await loadReport(report(packageCaches([...EMERALD, ...TOOLCHAINS])));
    render(<PackageCaches volume={volume} onNavigate={navigate} />);
    expect(within(row('/home/u/.cargo/registry')).getByText(CARGO_NOTE)).toBeInTheDocument();
    expect(within(row('/home/u/.cargo/git')).getByText(CARGO_NOTE)).toBeInTheDocument();
    expect(within(row('/home/u/.cache/yarn')).queryByText(CARGO_NOTE)).not.toBeInTheDocument();
  });

  it("badges each row with its tool's label, emerald or amber by its safety", async () => {
    await loadReport(report(packageCaches([...EMERALD, ...TOOLCHAINS])));
    render(<PackageCaches volume={volume} onNavigate={navigate} />);
    for (const item of EMERALD) {
      expect(within(row(item.path)).getByText(item.label)).toHaveClass(
        'category-table__badge--emerald',
      );
    }
    for (const item of TOOLCHAINS) {
      expect(within(row(item.path)).getByText(item.label)).toHaveClass(
        'category-table__badge--amber',
      );
    }
  });

  it('groups the rows by Tool', async () => {
    await loadReport(report(packageCaches([...EMERALD, ...TOOLCHAINS])));
    render(<PackageCaches volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Tool' }));
    const toolchains = screen.getByRole('list', { name: 'Rust toolchain' });
    expect(within(toolchains).getAllByRole('listitem')).toHaveLength(2);
    expect(screen.getByRole('list', { name: 'npm cache' })).toBeInTheDocument();
  });

  it('lists the Package caches Items and no other Category', async () => {
    await loadReport(
      report([
        ...packageCaches(EMERALD),
        {
          ...category('cargo-target', [
            scanItem('/home/u/code/a/target', {
              category: 'build-artifacts',
              detector: 'cargo-target',
              label: 'Rust build output',
            }),
          ]),
          category: 'build-artifacts',
        },
      ]),
    );
    render(<PackageCaches volume={volume} onNavigate={navigate} />);
    const table = screen.getByRole('region', { name: 'Package caches' });
    expect(within(table).getByText('/home/u/.npm/_cacache')).toBeInTheDocument();
    expect(within(table).queryByText('/home/u/code/a/target')).not.toBeInTheDocument();
  });

  it('disables the toggle of an Item the Scan marked protected, with its lock', async () => {
    await loadReport(
      report([category('npm', [scanItem('/home/u/.npm/_cacache', { protected: true })])]),
    );
    render(<PackageCaches volume={volume} onNavigate={navigate} />);
    const toggle = toggleOf('/home/u/.npm/_cacache');
    expect(toggle).toBeDisabled();
    expect(toggle).toHaveAccessibleDescription(/protected/);
    expect(toggle.querySelector('svg')).not.toBeNull();
  });

  it('shows its own empty state for a Scan without package caches', async () => {
    await loadReport(report([category('npm', [])]));
    render(<PackageCaches volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('heading', { name: 'No package caches found' })).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Package caches' })).not.toBeInTheDocument();
    expect(screen.queryByText(/nothing to free/i)).not.toBeInTheDocument();
  });
});
