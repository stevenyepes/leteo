import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { CategoryResult, Owner, ScanItem, ScanReport } from '../lib/scan';
import { resetRun } from '../state/run';
import { beginScan, loadCached, resetScan } from '../state/scan';
import { resetSelection, setItemSelected } from '../state/selection';
import { beginSettingsWrite, replaceSettings, resetSettings } from '../state/settings';
import { BuildArtifacts } from './BuildArtifacts';
import { ReviewProvider } from './ReviewHost';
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

const DAY_SECS = 86_400;
const HOUR_SECS = 3_600;
// The table ages Items against the wall clock, so fixtures are placed relative to it.
const nowSecs = () => Math.floor(Date.now() / 1000);

function owner(kind: Owner['kind'], changes: Partial<Owner> = {}): Owner {
  return { kind, group: `/srv/code/${kind}`, worktree: null, ...changes };
}

function scanItem(path: string, changes: Partial<ScanItem> = {}): ScanItem {
  return {
    path,
    category: 'build-artifacts',
    safety: 'regenerates',
    clean: { kind: 'remove-tree', path },
    sizeBytes: 10_000_000,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'node-modules',
    label: 'node_modules',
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
    category: 'build-artifacts',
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

// Serves `scan` as the Volume's cached Scan and loads it, which seeds the selection.
async function loadReport(scan: ScanReport) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'load_cached_scan')
      return { report: scan, staleAfterSecs: 24 * HOUR_SECS, staleAfterDays: 14 };
    return defaultInvoke?.(cmd, args);
  });
  await act(async () => loadCached(volume.id));
}

// Runs a Scan of the Volume that `start_scan` completes with `scan`, which seeds the selection.
async function completeScan(scan: ScanReport) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'start_scan') return { outcome: 'completed', report: scan };
    return defaultInvoke?.(cmd, args);
  });
  await act(async () => beginScan(volume.id));
}

// The row of `path`: the list item holding its toggle.
function row(path: string): HTMLElement {
  const toggle = screen.getByRole('button', { name: new RegExp(` ${path}$`) });
  const item = toggle.closest('li');
  if (!item) throw new Error(`no row for ${path}`);
  return item;
}

function settingsCalls() {
  return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'get_settings');
}

describe('BuildArtifacts', () => {
  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
      resetSettings();
      resetRun();
    });
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
    navigate.mockClear();
  });

  it('shows the title without Rescan or Review plan', () => {
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('heading', { level: 1, name: 'Build artifacts' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Rescan' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Review plan' })).not.toBeInTheDocument();
  });

  it('shows No Scan yet without a Scan of this Volume', async () => {
    await loadReport(report([category('cargo-target', [scanItem('/srv/code/a/target')])]));
    render(<BuildArtifacts volume={{ ...volume, id: 'other-volume' }} onNavigate={navigate} />);
    expect(screen.getByText('No Scan yet')).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Build artifacts' })).not.toBeInTheDocument();
  });

  it('shows the Scan in progress for this Volume', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'start_scan') return new Promise(() => {});
      return defaultInvoke?.(cmd, args);
    });
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    act(() => beginScan(volume.id));
    expect(screen.getByRole('status')).toHaveTextContent('Scanning /srv');
    expect(screen.getByRole('button', { name: 'Cancel' })).toBeInTheDocument();
  });

  it('shows a Scan error of this Volume as an alert and retries', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'start_scan') throw 'access denied';
      return defaultInvoke?.(cmd, args);
    });
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    await act(async () => beginScan(volume.id));
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent("Couldn't scan /srv");
    expect(alert).toHaveTextContent('access denied');
    fireEvent.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'start_scan')).toHaveLength(2);
  });

  it('shows a stale banner over rows that stay at full strength', async () => {
    await loadReport(
      report([category('build', [scanItem('/srv/code/a/target')])], {
        scannedAt: nowSecs() - 25 * HOUR_SECS,
      }),
    );
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    const banner = screen.getByText(/This is the last Scan of/).closest('.stale-banner');
    expect(banner).toHaveTextContent('may be out of date');
    const toggle = screen.getByRole('button', { name: 'Include /srv/code/a/target' });
    expect(toggle).toBeEnabled();
    for (let node: Element | null = row('/srv/code/a/target'); node; node = node.parentElement) {
      expect(node.className).not.toMatch(/dim/);
    }
  });

  it('shows no stale banner for a fresh Scan', async () => {
    await loadReport(report([category('build', [scanItem('/srv/code/a/target')])]));
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    expect(screen.queryByText(/This is the last Scan of/)).not.toBeInTheDocument();
  });

  it('names a detector that was denied permission, and one that failed', async () => {
    await loadReport(
      report([
        {
          ...category('docker-build', []),
          label: 'Docker build cache',
          denied: 'permission-denied',
        },
        { ...category('ccache', []), label: 'ccache', error: 'ccache exited with 1' },
        category('cargo-target', [scanItem('/srv/code/a/target')]),
      ]),
    );
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('list', { name: 'Not measured' })).toHaveTextContent(
      'Docker build cache — permission denied',
    );
    expect(screen.getByRole('list', { name: 'Detector errors' })).toHaveTextContent(
      'ccache: ccache exited with 1',
    );
    expect(screen.getByRole('region', { name: 'Build artifacts' })).toBeInTheDocument();
  });

  it('shows an empty state for a Scan without build output', async () => {
    await loadReport(
      report([
        category('cargo-target', []),
        {
          ...category('paccache', [
            scanItem('/var/cache/pacman/pkg', { category: 'package-caches' }),
          ]),
          category: 'package-caches',
        },
      ]),
    );
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('heading', { name: 'No build output found' })).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Build artifacts' })).not.toBeInTheDocument();
    expect(screen.queryByText('No Scan yet')).not.toBeInTheDocument();
  });

  it('disables the toggle of an Item the Scan marked protected, saying why', async () => {
    await loadReport(
      report([category('build', [scanItem('/srv/code/kept/target', { protected: true })])]),
    );
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    const toggle = screen.getByRole('button', { name: /\/srv\/code\/kept\/target$/ });
    expect(toggle).toBeDisabled();
    expect(toggle).toHaveAccessibleDescription(/protected/);
  });

  it('lists the Items of every Build artifacts result and no other Category', async () => {
    await loadReport(
      report([
        category('cargo-target', [scanItem('/srv/code/a/target')]),
        category('node-modules', [scanItem('/srv/code/b/node_modules')]),
        {
          ...category('paccache', [
            scanItem('/var/cache/pacman/pkg', { category: 'package-caches' }),
          ]),
          category: 'package-caches',
        },
      ]),
    );
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    const table = screen.getByRole('region', { name: 'Build artifacts' });
    expect(within(table).getByText('/srv/code/a/target')).toBeInTheDocument();
    expect(within(table).getByText('/srv/code/b/node_modules')).toBeInTheDocument();
    expect(within(table).queryByText('/var/cache/pacman/pkg')).not.toBeInTheDocument();
  });

  it('badges each Item by its owner, with Orphan first', async () => {
    await loadReport(
      report([
        category('build', [
          scanItem('/srv/code/repo/target', { owner: owner('repo') }),
          scanItem('/srv/agents/run-7/target', { owner: owner('agent-checkout') }),
          scanItem('/srv/code/wt/target', {
            owner: owner('worktree', {
              worktree: { gitdirMissing: false, lastCommitAt: nowSecs() - DAY_SECS },
            }),
          }),
          scanItem('/srv/code/gone/target', { orphaned: true, owner: owner('repo') }),
          scanItem('/srv/pkg/tool/src', { owner: owner('build-leftover') }),
        ]),
      ]),
    );
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    expect(within(row('/srv/code/repo/target')).getByText('Repo')).toBeInTheDocument();
    expect(within(row('/srv/agents/run-7/target')).getByText('Agent checkout')).toBeInTheDocument();
    expect(within(row('/srv/code/wt/target')).getByText('Worktree')).toBeInTheDocument();
    expect(within(row('/srv/code/gone/target')).getByText('Orphan')).toBeInTheDocument();
    expect(within(row('/srv/code/gone/target')).queryByText('Repo')).not.toBeInTheDocument();
    expect(within(row('/srv/pkg/tool/src')).getByText('Build leftover')).toBeInTheDocument();
  });

  it('shows one Build leftover in a mixed list, and groups it under its PKGBUILD directory', async () => {
    const leftover = scanItem('/srv/pkg/tool/src/tool-1.2/target', {
      owner: owner('build-leftover', { group: '/srv/pkg/tool' }),
    });
    await loadReport(
      report([
        category('cargo-target', [
          scanItem('/srv/code/app/target', { owner: owner('repo', { group: '/srv/code/app' }) }),
          leftover,
          scanItem('/srv/code/gone/target', { orphaned: true, owner: null }),
        ]),
        category('node-modules', [
          scanItem('/srv/code/app/node_modules', {
            owner: owner('repo', { group: '/srv/code/app' }),
          }),
          scanItem('/srv/loose/node_modules', { owner: null, label: 'node_modules' }),
        ]),
      ]),
    );
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    expect(screen.getAllByText('Build leftover')).toHaveLength(1);
    expect(within(row(leftover.path)).getByText('Build leftover')).toHaveClass(
      'category-table__badge--emerald',
    );
    fireEvent.click(screen.getByRole('button', { name: 'Project' }));
    const group = screen.getByRole('list', { name: '/srv/pkg/tool' });
    expect(within(group).getAllByRole('listitem')).toEqual([row(leftover.path)]);
  });

  it("badges an Item with no owner by its detector's label", async () => {
    const { owner: _, ...ownerless } = scanItem('/srv/code/plain/target', {
      label: 'Cargo target',
    });
    await loadReport(
      report([
        category('build', [
          ownerless,
          scanItem('/srv/code/null/dist', { owner: null, label: 'dist' }),
        ]),
      ]),
    );
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    expect(within(row('/srv/code/plain/target')).getByText('Cargo target')).toBeInTheDocument();
    expect(within(row('/srv/code/null/dist')).getByText('dist')).toBeInTheDocument();
  });

  it('flags a stale worktree but not a fresh one, and ticks neither', async () => {
    await loadReport(
      report([
        category('build', [
          scanItem('/srv/code/stale-wt/target', {
            owner: owner('worktree', { worktree: { gitdirMissing: true, lastCommitAt: null } }),
          }),
          scanItem('/srv/code/fresh-wt/target', {
            owner: owner('worktree', {
              worktree: { gitdirMissing: false, lastCommitAt: nowSecs() - DAY_SECS },
            }),
          }),
        ]),
      ]),
    );
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    await waitFor(() =>
      expect(within(row('/srv/code/stale-wt/target')).getByText('Stale worktree')).toBeVisible(),
    );
    expect(within(row('/srv/code/fresh-wt/target')).queryByText('Stale worktree')).toBeNull();
    for (const path of ['/srv/code/stale-wt/target', '/srv/code/fresh-wt/target']) {
      expect(screen.getByRole('button', { name: `Include ${path}` })).toHaveAttribute(
        'aria-pressed',
        'false',
      );
    }
  });

  it('judges a worktree stale by the staleAfterDays of the settings', async () => {
    const scan = report([
      category('build', [
        scanItem('/srv/code/wt/target', {
          owner: owner('worktree', {
            worktree: { gitdirMissing: false, lastCommitAt: nowSecs() - 5 * DAY_SECS },
          }),
        }),
      ]),
    ]);
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'load_cached_scan')
        return { report: scan, staleAfterSecs: 24 * HOUR_SECS, staleAfterDays: 14 };
      if (cmd === 'get_settings') {
        return {
          staleAfterDays: 3,
          agentCheckoutRoots: [],
          scanStaleAfterHours: 24,
          protectedPaths: [],
          excludedPaths: [],
          ignoredVolumes: [],
          disabledDetectors: [],
        };
      }
      return defaultInvoke?.(cmd, args);
    });
    await act(async () => loadCached(volume.id));
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    // Five days idle: stale under a three-day threshold, fresh under the default fourteen.
    expect(await within(row('/srv/code/wt/target')).findByText('Stale worktree')).toBeVisible();
  });

  it('follows a threshold written while the screen is open', async () => {
    await loadReport(
      report([
        category('build', [
          scanItem('/srv/code/wt/target', {
            owner: owner('worktree', {
              worktree: { gitdirMissing: false, lastCommitAt: nowSecs() - 5 * DAY_SECS },
            }),
          }),
        ]),
      ]),
    );
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    await waitFor(() => expect(settingsCalls().length).toBeGreaterThan(0));
    await act(async () => {});
    // Five days idle is fresh under the default fourteen.
    expect(within(row('/srv/code/wt/target')).queryByText('Stale worktree')).toBeNull();
    act(() =>
      replaceSettings(
        {
          staleAfterDays: 3,
          agentCheckoutRoots: [],
          scanStaleAfterHours: 24,
          protectedPaths: [],
          excludedPaths: [],
          ignoredVolumes: [],
          disabledDetectors: [],
        },
        beginSettingsWrite(),
      ),
    );
    expect(within(row('/srv/code/wt/target')).getByText('Stale worktree')).toBeVisible();
  });

  it('flags nothing when the settings cannot be read', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    const scan = report([
      category('build', [
        scanItem('/srv/code/wt/target', {
          owner: owner('worktree', { worktree: { gitdirMissing: true, lastCommitAt: null } }),
        }),
      ]),
    ]);
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'load_cached_scan')
        return { report: scan, staleAfterSecs: 24 * HOUR_SECS, staleAfterDays: 14 };
      if (cmd === 'get_settings') throw new Error('no settings');
      return defaultInvoke?.(cmd, args);
    });
    await act(async () => loadCached(volume.id));
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    await waitFor(() => expect(settingsCalls().length).toBeGreaterThan(0));
    await act(async () => {});
    expect(within(row('/srv/code/wt/target')).queryByText('Stale worktree')).toBeNull();
    consoleError.mockRestore();
  });

  it('leaves a recent build unticked and ticks a preselected orphan (D16)', async () => {
    await completeScan(
      report([
        category('build', [
          scanItem('/srv/code/recent/target', {
            owner: owner('repo'),
            staleness: { kind: 'explicit', at: nowSecs() - 3 * DAY_SECS - HOUR_SECS },
            preselected: false,
          }),
          scanItem('/srv/code/orphan/target', {
            owner: owner('repo'),
            orphaned: true,
            preselected: true,
          }),
        ]),
      ]),
    );
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('button', { name: 'Include /srv/code/recent/target' })).toHaveAttribute(
      'aria-pressed',
      'false',
    );
    expect(
      within(row('/srv/code/recent/target')).getByText('built 3 days ago'),
    ).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Exclude /srv/code/orphan/target' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
  });

  it('opens the review sheet in place from Review plan, with the Plan total beside it', async () => {
    const item = scanItem('/srv/code/a/target');
    await loadReport(report([category('build', [item])]));
    act(() => setItemSelected(item, true));
    render(
      <ReviewProvider volume={volume}>
        <BuildArtifacts volume={volume} onNavigate={navigate} />
      </ReviewProvider>,
    );
    const panel = screen.getByRole('region', { name: 'Selected' });
    expect(panel).toHaveTextContent('Plan total1 Item · 10 MB');
    expect(screen.getByRole('banner')).toHaveTextContent('Plan1 Item · 10 MB');
    fireEvent.click(within(panel).getByRole('button', { name: 'Review plan' }));
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith('build_plan', {
      selection: ['/srv/code/a/target'],
      moves: [],
    });
    expect(navigate).not.toHaveBeenCalled();
  });

  it('refreshes the protected paths on mount', async () => {
    await loadReport(
      report([category('build', [scanItem('/srv/code/kept/target', { preselected: true })])]),
    );
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'get_settings') {
        return {
          staleAfterDays: 14,
          agentCheckoutRoots: [],
          scanStaleAfterHours: 24,
          protectedPaths: ['/srv/code/kept'],
          excludedPaths: [],
          ignoredVolumes: [],
          disabledDetectors: [],
        };
      }
      return defaultInvoke?.(cmd, args);
    });
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);
    await waitFor(() =>
      expect(screen.getByRole('button', { name: /\/srv\/code\/kept\/target$/ })).toBeDisabled(),
    );
    expect(
      screen.getByRole('button', { name: /\/srv\/code\/kept\/target$/ }),
    ).toHaveAccessibleDescription(/protected/);
  });
});

describe('BuildArtifacts with an agent worktree', () => {
  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
      resetSettings();
    });
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
  });

  it('shows what it holds, and that a selected one takes its build output along', async () => {
    const root = '/srv/app/.claude/worktrees/fix';
    const target = scanItem(`${root}/target`);
    const worktree = scanItem(root, {
      safety: 'your-call',
      sizeBytes: 15_000_000,
      staleness: { kind: 'explicit', at: nowSecs() - 3 * DAY_SECS },
      owner: owner('worktree'),
      agentWorktree: {
        main: '/srv/app',
        branch: 'fix',
        unpushed: 1,
        ignored: ['.env', 'a', 'b', 'c'],
      },
    });
    await loadReport(report([category('cargo', [target]), category('agent', [worktree])]));
    render(<BuildArtifacts volume={volume} onNavigate={navigate} />);

    expect(row(root)).toHaveTextContent('Agent worktree');
    expect(row(root)).toHaveTextContent('last commit 3 days ago');
    expect(row(root)).toHaveTextContent('Branch fix is kept, with 1 commit not pushed.');
    expect(row(root)).toHaveTextContent('and 1 more');
    const toggle = (path: string) => within(row(path)).getByRole('button', { pressed: undefined });
    fireEvent.click(toggle(target.path));
    expect(toggle(target.path)).toHaveAttribute('aria-pressed', 'true');

    fireEvent.click(toggle(root));
    expect(toggle(root)).toHaveAttribute('aria-pressed', 'true');
    expect(toggle(target.path)).toHaveAttribute('aria-pressed', 'false');
    expect(row(target.path)).toHaveTextContent('Goes with its worktree');
    expect(screen.getByRole('button', { name: 'Select all' })).toBeDisabled();
  });
});
