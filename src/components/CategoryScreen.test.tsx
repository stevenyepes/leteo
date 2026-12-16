import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import { resetRun } from '../state/run';
import { beginScan, loadCached, resetScan } from '../state/scan';
import { resetSelection } from '../state/selection';
import { CategoryScreen } from './CategoryScreen';
import type { VolumeOption } from './VolumePicker';

const volume: VolumeOption = {
  id: 'volume-uuid',
  mountPoint: '/srv',
  fsType: 'ext4',
  encrypted: false,
  used: '20 GB',
  free: '30 GB',
};
const navigate = vi.fn();
const defaultInvoke = vi.mocked(invoke).getMockImplementation();

const HOUR_SECS = 3_600;
const nowSecs = () => Math.floor(Date.now() / 1000);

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
    detector: 'npm-cache',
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

function report(categories: CategoryResult[], changes: Partial<ScanReport> = {}): ScanReport {
  return {
    volume: {
      uuid: volume.id,
      fsType: 'ext4',
      encrypted: false,
      sizeBytes: 1_000_000_000,
      usedBytes: 600_000_000,
      availBytes: 300_000_000,
      mounts: [{ target: '/srv', fsroot: '/', subvolume: null, options: ['rw'] }],
      containsHome: false,
    },
    categories,
    denied: [],
    unclaimedBytes: 0,
    durationMs: 900,
    scannedAt: nowSecs(),
    snapperConfigured: false,
    pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
    ...changes,
  };
}

async function loadReport(scan: ScanReport) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'load_cached_scan')
      return { report: scan, staleAfterSecs: 24 * HOUR_SECS, staleAfterDays: 14 };
    return defaultInvoke?.(cmd, args);
  });
  await act(async () => loadCached(volume.id));
}

function calls(command: string) {
  return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === command);
}

// A Package caches shell with only the props every screen must give.
function renderScreen(
  props: Partial<Omit<Parameters<typeof CategoryScreen>[0], 'showAge' | 'ageVerb'>> = {},
  target: VolumeOption = volume,
) {
  return render(
    <CategoryScreen
      volume={target}
      onNavigate={navigate}
      category="package-caches"
      title="Package caches"
      emptyTitle="No package caches found"
      emptyHint="Nothing to reclaim."
      noScanHint="Scan this Volume from the Overview to see its caches."
      badgeFor={(item) => ({ label: item.label, tone: 'emerald' })}
      badgeHeading="Kind"
      ageVerb="used"
      groupKeyOf={() => null}
      {...props}
    />,
  );
}

describe('CategoryScreen', () => {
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

  it('shows the Scan in progress for this Volume and cancels it', () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'start_scan') return new Promise(() => {});
      return defaultInvoke?.(cmd, args);
    });
    renderScreen();
    act(() => beginScan(volume.id));
    expect(screen.getByRole('status')).toHaveTextContent('Scanning /srv');
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(calls('cancel_scan')).toHaveLength(1);
  });

  it('promises on the running Scan that a cancel keeps its figures on the Overview', () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'start_scan') return new Promise(() => {});
      return defaultInvoke?.(cmd, args);
    });
    renderScreen();
    act(() => beginScan(volume.id));
    expect(
      screen.getByText(/what was found so far stays on the Overview, marked incomplete/),
    ).toBeInTheDocument();
    expect(screen.queryByText(/Nothing found so far is kept/)).not.toBeInTheDocument();
  });

  it('marks a cancelled Scan with no completed report as incomplete, with no Plan', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'start_scan') return { outcome: 'cancelled' };
      return defaultInvoke?.(cmd, args);
    });
    renderScreen();
    await act(async () => beginScan(volume.id));
    expect(screen.getByRole('status')).toHaveTextContent('Incomplete — Scan cancelled');
    expect(screen.getByText('Finish a Scan to plan.')).toBeInTheDocument();
    expect(screen.queryByText('No Scan yet')).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Scan again' }));
    expect(calls('start_scan')).toHaveLength(2);
  });

  it('marks a cancelled Scan above the last completed report, which still shows', async () => {
    await loadReport(report([category('npm', [scanItem('/srv/.npm')])]));
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'start_scan') return { outcome: 'cancelled' };
      return defaultInvoke?.(cmd, args);
    });
    renderScreen();
    await act(async () => beginScan(volume.id));
    expect(screen.getByText('Incomplete — Scan cancelled')).toBeInTheDocument();
    expect(
      screen.getByText(/last completed Scan, which you can still plan from/),
    ).toBeInTheDocument();
    expect(screen.getByText('/srv/.npm')).toBeInTheDocument();
  });

  it('shows a Scan error of this Volume as an alert and retries', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'start_scan') throw 'access denied';
      return defaultInvoke?.(cmd, args);
    });
    renderScreen();
    await act(async () => beginScan(volume.id));
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent("Couldn't scan /srv");
    expect(alert).toHaveTextContent('access denied');
    fireEvent.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(calls('start_scan')).toHaveLength(2);
  });

  it('shows a stale banner over a stale Scan', async () => {
    await loadReport(
      report([category('npm', [scanItem('/srv/.npm')])], {
        scannedAt: nowSecs() - 25 * HOUR_SECS,
      }),
    );
    renderScreen();
    expect(screen.getByText(/This is the last Scan of/).closest('.stale-banner')).toHaveTextContent(
      'may be out of date',
    );
    expect(screen.getByRole('button', { name: 'Rescan' })).toBeEnabled();
  });

  it('lists a denied result in the copy the screen gives', async () => {
    await loadReport(report([{ ...category('docker', []), denied: 'permission-denied' }]));
    renderScreen({ deniedCopy: (result) => `${result.id} could not be read.` });
    expect(screen.getByRole('list', { name: 'Not measured' })).toHaveTextContent(
      'docker could not be read.',
    );
  });

  it('lists a detector that failed', async () => {
    await loadReport(
      report([
        { ...category('pnpm', []), label: 'pnpm store', error: 'pnpm exited with 1' },
        category('npm', [scanItem('/srv/.npm')]),
      ]),
    );
    renderScreen();
    expect(screen.getByRole('list', { name: 'Detector errors' })).toHaveTextContent(
      'pnpm store: pnpm exited with 1',
    );
  });

  it('shows only the error, not its empty state, when a detector failed and found nothing', async () => {
    await loadReport(
      report([{ ...category('pnpm', []), label: 'pnpm store', error: 'pnpm exited with 1' }]),
    );
    renderScreen();
    expect(screen.getByRole('list', { name: 'Detector errors' })).toHaveTextContent(
      'pnpm store: pnpm exited with 1',
    );
    expect(
      screen.queryByRole('heading', { name: 'No package caches found' }),
    ).not.toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Package caches' })).not.toBeInTheDocument();
  });

  it("shows the table of this Category's Items only", async () => {
    await loadReport(
      report([
        category('npm', [scanItem('/srv/.npm')]),
        {
          ...category('cargo-target', [
            scanItem('/srv/code/a/target', { category: 'build-artifacts' }),
          ]),
          category: 'build-artifacts',
        },
      ]),
    );
    renderScreen();
    const table = screen.getByRole('region', { name: 'Package caches' });
    expect(within(table).getByText('/srv/.npm')).toBeInTheDocument();
    expect(within(table).queryByText('/srv/code/a/target')).not.toBeInTheDocument();
  });

  it('shows its empty state for a Scan without Items of this Category', async () => {
    await loadReport(report([category('npm', [])]));
    renderScreen();
    expect(screen.getByRole('heading', { name: 'No package caches found' })).toBeInTheDocument();
    expect(screen.getByText('Nothing to reclaim.')).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Package caches' })).not.toBeInTheDocument();
  });

  it('shows No Scan yet when the last Scan is of another Volume', async () => {
    await loadReport(report([category('npm', [scanItem('/srv/.npm')])]));
    renderScreen({}, { ...volume, id: 'other-volume' });
    expect(screen.getByRole('heading', { name: 'No Scan yet' })).toBeInTheDocument();
    expect(
      screen.getByText('Scan this Volume from the Overview to see its caches.'),
    ).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Package caches' })).not.toBeInTheDocument();
  });
});
