import { Channel, invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { StrictMode } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import App from './App';
import { formatBytes } from './lib/format';
import type { Plan, RunEvent, RunReport } from './lib/run';
import type { ScanItem, ScanReport } from './lib/scan';
import type { Settings } from './lib/settings';
import type { SnapshotsOutcome } from './lib/snapshots';
import type { Volume } from './lib/volumes';
import { resetPinCheck } from './state/pinCheck';
import { PIN_CHECK_TITLE } from './state/pinned';
import { beginRun, RUN_OUTPUT_LIMIT, resetRun } from './state/run';
import { getScan, resetScan } from './state/scan';
import { resetSelection } from './state/selection';
import { resetSettings } from './state/settings';
import { resetSnapshots } from './state/snapshots';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();

const HOME_UUID = '8c5e2f41-9a7b-4d3c-b1e0-6f2a3d4c5b6a';
const BOOT_UUID = '1A2B-3C4D';

function settingsIgnoring(ignoredVolumes: string[]): Settings {
  return {
    staleAfterDays: 14,
    agentCheckoutRoots: [],
    scanStaleAfterHours: 24,
    protectedPaths: [],
    excludedPaths: [],
    ignoredVolumes,
    disabledDetectors: [],
  };
}

/**
 * Answers `get_settings` with `ignored` as the ignored Volumes, and `list_volumes` with
 * `volumes` when given; every other command keeps its default mock.
 */
function mockIgnoredVolumes(ignored: string[], volumes?: Volume[]) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'get_settings') return settingsIgnoring(ignored);
    if (cmd === 'list_volumes' && volumes) return volumes;
    return defaultInvoke?.(cmd, args);
  });
}

/** Answers `list_volumes` with `result`; every other command keeps its default mock. */
function mockListVolumes(result: () => Promise<Volume[]>) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'list_volumes') {
      return result();
    }
    return defaultInvoke?.(cmd, args);
  });
}

function volume(uuid: string, target: string, containsHome: boolean): Volume {
  return {
    uuid,
    fsType: 'ext4',
    encrypted: false,
    sizeBytes: 500_000_000_000,
    usedBytes: 200_000_000_000,
    availBytes: 275_000_000_000,
    mounts: [{ target, fsroot: '/', subvolume: null, options: ['rw', 'relatime'] }],
    containsHome,
  };
}

const scannedVolume: Volume = {
  ...volume('scan-volume', '/data', true),
  fsType: 'btrfs',
};

const scanReport: ScanReport = {
  volume: scannedVolume,
  categories: [
    {
      id: 'build-output',
      category: 'build-artifacts',
      label: 'Build output',
      items: [
        {
          path: '/data/build',
          category: 'build-artifacts',
          safety: 'regenerates',
          clean: { kind: 'remove-tree', path: '/data/build' },
          sizeBytes: 40_000_000,
          staleness: { kind: 'unknown' },
          orphaned: false,
          project: null,
          detector: 'build-output',
          label: 'Build output',
          recurrenceTip: null,
          note: null,
          unavailable: null,
          preselected: false,
          protected: false,
          sizeComplete: true,
          command: 'rm -- /data/build',
        },
      ],
      readings: [],
      totalBytes: 40_000_000,
      error: null,
      denied: null,
    },
    {
      id: 'games',
      category: 'large-files',
      label: 'Games',
      items: [
        {
          path: '/data/game',
          category: 'large-files',
          safety: 'your-call',
          clean: { kind: 'remove-tree', path: '/data/game' },
          sizeBytes: 60_000_000,
          staleness: { kind: 'unknown' },
          orphaned: false,
          project: null,
          detector: 'games',
          label: 'Games',
          recurrenceTip: null,
          note: null,
          unavailable: null,
          preselected: false,
          protected: false,
          sizeComplete: true,
          command: 'rm -- /data/game',
        },
      ],
      readings: [],
      totalBytes: 60_000_000,
      error: null,
      denied: null,
    },
  ],
  denied: [],
  unclaimedBytes: 0,
  durationMs: 1000,
  scannedAt: 1_700_000_000,
  snapperConfigured: true,
  pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
};

const [buildOutput, games] = scanReport.categories;
const buildItem = buildOutput.items[0];

// The same Scan with two more Build artifacts Items, one in a git repository.
const buildArtifactsReport: ScanReport = {
  ...scanReport,
  categories: [
    {
      ...buildOutput,
      items: [
        buildItem,
        {
          ...buildItem,
          path: '/data/src/app/target',
          clean: { kind: 'remove-tree', path: '/data/src/app/target' },
          sizeBytes: 7_000_000,
          detector: 'cargo-target',
          label: 'Cargo target',
          owner: { kind: 'repo', group: '/data/src/app', worktree: null },
          command: 'rm -- /data/src/app/target',
        },
        {
          ...buildItem,
          path: '/data/src/web/node_modules',
          clean: { kind: 'remove-tree', path: '/data/src/web/node_modules' },
          sizeBytes: 3_000_000,
          detector: 'node-modules',
          label: 'node_modules',
          command: 'rm -- /data/src/web/node_modules',
        },
      ],
      totalBytes: 50_000_000,
    },
    games,
  ],
};

function mockCompletedScan(report: ScanReport = scanReport) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'list_volumes') return [scannedVolume];
    if (cmd === 'start_scan') return { outcome: 'completed', report };
    return defaultInvoke?.(cmd, args);
  });
}

async function completeScan() {
  render(<App />);
  const rail = screen.getByRole('navigation', { name: 'Primary' });
  await within(rail).findByRole('button', { name: /^Volume \/data · btrfs\b/ });
  fireEvent.click(screen.getByRole('button', { name: 'Scan /data' }));
  await screen.findByRole('button', { name: 'Open Build output' });
  expect(invoke).toHaveBeenCalledWith('start_scan', {
    volumeId: scannedVolume.uuid,
    onProgress: expect.any(Channel),
  });
  return rail;
}

function selectedToReclaim() {
  return screen.getByText('Selected to reclaim', { selector: '.stat__label' }).closest('.stat');
}

function railPicker() {
  const rail = screen.getByRole('navigation', { name: 'Primary' });
  return within(rail).getByRole('button', { name: /^Volume\b/ });
}

/**
 * Waits for the default `list_volumes` mock to land in the picker, so detection
 * never updates state after a test has ended.
 */
function volumesDetected() {
  const rail = screen.getByRole('navigation', { name: 'Primary' });
  return within(rail).findByRole('button', { name: /^Volume \/ · btrfs\b/ });
}

/** The reviewed Plan for `/data/build` that tests starting a Run directly hand to beginRun. */
const buildPlan: Plan = {
  fingerprint: 'a1b2c3d4e5f60718',
  steps: [
    {
      id: 1,
      title: 'Build output',
      category: 'build-artifacts',
      itemIds: [1],
      itemPaths: ['/data/build'],
      display: 'rm -- /data/build',
      kind: { kind: 'user-command', argv: ['rm', '--', '/data/build'] },
      needsRoot: false,
      expectedBytes: 40_000_000,
      dependsOn: [],
    },
  ],
};

describe('App', () => {
  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
      resetRun();
      resetSettings();
      resetSnapshots();
      resetPinCheck();
    });
    if (defaultInvoke) {
      vi.mocked(invoke).mockImplementation(defaultInvoke);
    }
    vi.mocked(invoke).mockClear();
  });

  it('renders the rail with Overview selected', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    await volumesDetected();
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    expect(rail).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Overview' })).toHaveAttribute(
      'aria-current',
      'page',
    );
  });

  it('selects the Volume holding home once Volumes load, even when it is not first', async () => {
    render(<App />);
    const picker = await volumesDetected();
    await screen.findByText(/0\.0\.0-test/);
    expect(picker).toHaveAccessibleName('Volume / · btrfs LUKS 812 GB used · 1.1 TB free');
    expect(picker).toBeEnabled();
  });

  it('shows the loading state while Volumes are being detected', async () => {
    mockListVolumes(() => new Promise(() => {}));
    render(<App />);
    expect(railPicker()).toHaveAccessibleName('Volume Detecting Volumes…');
    await screen.findByText(/0\.0\.0-test/);
  });

  it('falls back to the first Volume when none holds home', async () => {
    mockListVolumes(async () => [volume('a', '/data', false), volume('b', '/srv', false)]);
    render(<App />);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    expect(
      await within(rail).findByRole('button', { name: /^Volume \/data · ext4\b/ }),
    ).toBeEnabled();
    await screen.findByText(/0\.0\.0-test/);
  });

  it('switches the shown Volume when another is chosen in the picker', async () => {
    mockListVolumes(async () => [volume('a', '/data', false), volume('b', '/srv', false)]);
    render(<App />);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    fireEvent.click(await within(rail).findByRole('button', { name: /^Volume \/data\b/ }));
    fireEvent.click(screen.getByRole('option', { name: /\/srv/ }));
    expect(railPicker()).toHaveAccessibleName(/^Volume \/srv · ext4\b/);
    await screen.findByText(/0\.0\.0-test/);
  });

  it('loads the cached Scan of the home Volume at startup', async () => {
    render(<App />);
    await volumesDetected();
    await screen.findByText(/0\.0\.0-test/);
    expect(invoke).toHaveBeenCalledWith('load_cached_scan', {
      volumeId: '8c5e2f41-9a7b-4d3c-b1e0-6f2a3d4c5b6a',
    });
  });

  it('applies the stored cache age to the Scan store when no cached Scan is loaded', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) =>
      cmd === 'get_settings'
        ? { ...settingsIgnoring([]), scanStaleAfterHours: 1 }
        : defaultInvoke?.(cmd, args),
    );
    render(<App />);
    await volumesDetected();
    await screen.findByText(/0\.0\.0-test/);
    expect(invoke).toHaveBeenCalledWith('load_cached_scan', { volumeId: HOME_UUID });
    await waitFor(() => expect(getScan().staleAfterSecs).toBe(3600));
    expect(getScan().report).toBeNull();
  });

  it('loads the cached Scan of the Volume chosen in the picker', async () => {
    render(<App />);
    fireEvent.click(await volumesDetected());
    fireEvent.click(screen.getByRole('option', { name: /\/boot/ }));
    expect(railPicker()).toHaveAccessibleName(/^Volume \/boot · vfat\b/);
    await screen.findByText(/0\.0\.0-test/);
    expect(invoke).toHaveBeenCalledWith('load_cached_scan', { volumeId: '1A2B-3C4D' });
  });

  it('shows the empty Volume picker when no Volume is detected', async () => {
    mockListVolumes(async () => []);
    render(<App />);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    const picker = await within(rail).findByRole('button', {
      name: 'Volume No Volume detected',
    });
    expect(picker).toBeDisabled();
    expect(picker).toHaveTextContent('No Volume detected');
    await screen.findByText(/0\.0\.0-test/);
  });

  it('leaves a Volume ignored in Settings out of the picker', async () => {
    mockIgnoredVolumes([BOOT_UUID]);
    render(<App />);
    fireEvent.click(await volumesDetected());
    const options = screen.getAllByRole('option');
    expect(options).toHaveLength(1);
    expect(options[0]).toHaveAccessibleName(/^\/ · btrfs\b/);
    expect(screen.queryByRole('option', { name: /\/boot/ })).not.toBeInTheDocument();
    await screen.findByText(/0\.0\.0-test/);
    expect(invoke).not.toHaveBeenCalledWith('load_cached_scan', { volumeId: BOOT_UUID });
  });

  it('falls back to the first Volume not ignored when the home Volume is ignored', async () => {
    mockIgnoredVolumes(
      ['b'],
      [volume('a', '/data', false), volume('b', '/', true), volume('c', '/srv', false)],
    );
    render(<App />);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    const picker = await within(rail).findByRole('button', { name: /^Volume \/data · ext4\b/ });
    expect(picker).toBeEnabled();
    fireEvent.click(picker);
    expect(screen.getAllByRole('option').map((o) => o.textContent)).toEqual([
      expect.stringMatching(/^\/data · ext4/),
      expect.stringMatching(/^\/srv · ext4/),
    ]);
    await screen.findByText(/0\.0\.0-test/);
    expect(invoke).toHaveBeenCalledWith('load_cached_scan', { volumeId: 'a' });
    expect(invoke).not.toHaveBeenCalledWith('load_cached_scan', { volumeId: 'b' });
  });

  it('shows an empty state and starts no Scan when every Volume is ignored', async () => {
    mockIgnoredVolumes([BOOT_UUID, HOME_UUID]);
    render(<App />);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    const picker = await within(rail).findByRole('button', {
      name: 'Volume Every Volume is ignored',
    });
    expect(picker).toBeDisabled();
    expect(picker).toHaveAccessibleDescription('Un-ignore one in Settings to scan it.');
    expect(within(rail).getByText('Un-ignore one in Settings to scan it.')).toBeVisible();
    await screen.findByText(/0\.0\.0-test/);

    const scan = screen.getByRole('button', { name: /^Scan\b/ });
    expect(scan).toBeDisabled();
    fireEvent.click(scan);
    expect(invoke).not.toHaveBeenCalledWith('start_scan', expect.anything());
    expect(invoke).not.toHaveBeenCalledWith('load_cached_scan', expect.anything());
  });

  it('moves the selection when the shown Volume is ignored on the Settings screen', async () => {
    let ignored: string[] = [];
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'get_settings') return settingsIgnoring(ignored);
      if (cmd === 'set_volume_ignored') {
        const { uuid, ignored: on } = args as { uuid: string; ignored: boolean };
        ignored = on ? [...ignored, uuid] : ignored.filter((u) => u !== uuid);
        return settingsIgnoring(ignored);
      }
      return defaultInvoke?.(cmd, args);
    });
    render(<App />);
    await volumesDetected();
    await screen.findByText(/0\.0\.0-test/);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    fireEvent.click(within(rail).getByRole('button', { name: 'Settings' }));
    const root = await screen.findByRole('checkbox', { name: 'Ignore / · btrfs' });
    await waitFor(() => expect(root).toBeEnabled());
    vi.mocked(invoke).mockClear();

    fireEvent.click(root);

    await waitFor(() => expect(railPicker()).toHaveAccessibleName(/^Volume \/boot · vfat\b/));
    expect(invoke).toHaveBeenCalledWith('load_cached_scan', { volumeId: BOOT_UUID });
    fireEvent.click(railPicker());
    expect(screen.getAllByRole('option')).toHaveLength(1);
  });

  it('offers every Volume, and logs why, when the Settings cannot be loaded', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      vi.mocked(invoke).mockImplementation(async (cmd, args) => {
        if (cmd === 'get_settings') throw 'settings.json is not valid JSON';
        return defaultInvoke?.(cmd, args);
      });
      render(<App />);
      fireEvent.click(await volumesDetected());
      expect(screen.getAllByRole('option')).toHaveLength(2);
      await screen.findByText(/0\.0\.0-test/);
      expect(consoleError).toHaveBeenCalledWith(
        '[leteo] could not load the settings:',
        'settings.json is not valid JSON',
      );
    } finally {
      consoleError.mockRestore();
    }
  });

  it('keeps the chosen Volume while Settings reload after a failed first load', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    let release = () => {};
    const reload = new Promise<void>((resolve) => {
      release = resolve;
    });
    let broken = true;
    try {
      vi.mocked(invoke).mockImplementation(async (cmd, args) => {
        if (cmd === 'get_settings') {
          if (broken) throw 'settings.json is not valid JSON';
          await reload;
          return settingsIgnoring([]);
        }
        return defaultInvoke?.(cmd, args);
      });
      render(<App />);
      fireEvent.click(await volumesDetected());
      fireEvent.click(screen.getByRole('option', { name: /\/boot/ }));
      expect(railPicker()).toHaveAccessibleName(/^Volume \/boot · vfat\b/);
      await screen.findByText(/0\.0\.0-test/);

      broken = false;
      vi.mocked(invoke).mockClear();
      const rail = screen.getByRole('navigation', { name: 'Primary' });
      fireEvent.click(within(rail).getByRole('button', { name: 'Settings' }));
      await waitFor(() => expect(invoke).toHaveBeenCalledWith('get_settings'));
      expect(railPicker()).toHaveAccessibleName(/^Volume \/boot · vfat\b/);

      await act(async () => release());
      await screen.findByRole('checkbox', { name: 'Ignore /boot · vfat' });
      expect(railPicker()).toHaveAccessibleName(/^Volume \/boot · vfat\b/);
    } finally {
      consoleError.mockRestore();
    }
  });

  it('shows the detection error and its reason, logs it, and still renders the Overview', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      mockListVolumes(() => Promise.reject('lsblk exited with status 1'));
      render(<App />);
      const rail = screen.getByRole('navigation', { name: 'Primary' });
      const picker = await within(rail).findByRole('button', {
        name: 'Volume Volume detection failed',
      });
      expect(picker).toBeDisabled();
      expect(within(rail).getByText('lsblk exited with status 1')).toBeVisible();
      expect(picker).toHaveAccessibleDescription('lsblk exited with status 1');
      expect(consoleError).toHaveBeenCalledTimes(1);
      expect(consoleError).toHaveBeenCalledWith(
        'Volume detection failed:',
        'lsblk exited with status 1',
      );
      expect(screen.getByRole('heading', { name: 'Overview' })).toBeInTheDocument();
      expect(await screen.findByText(/0\.0\.0-test/)).toBeInTheDocument();
    } finally {
      consoleError.mockRestore();
    }
  });

  it('re-runs detection on Retry and shows the Volumes it finds', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      let fail = true;
      mockListVolumes(async () => {
        if (fail) {
          throw 'lsblk exited with status 1';
        }
        return [volume('a', '/data', true)];
      });
      render(<App />);
      const rail = screen.getByRole('navigation', { name: 'Primary' });
      const retry = await within(rail).findByRole('button', { name: 'Retry' });
      await screen.findByText(/0\.0\.0-test/);

      fail = false;
      fireEvent.click(retry);
      expect(railPicker()).toHaveAccessibleName('Volume Detecting Volumes…');
      expect(within(rail).queryByText('lsblk exited with status 1')).toBeNull();
      expect(within(rail).queryByRole('button', { name: 'Retry' })).toBeNull();

      expect(
        await within(rail).findByRole('button', { name: /^Volume \/data · ext4\b/ }),
      ).toBeEnabled();
      expect(consoleError).toHaveBeenCalledTimes(1);
    } finally {
      consoleError.mockRestore();
    }
  });

  it('ignores a detection result that lands after a newer attempt started', async () => {
    // StrictMode runs the effect twice, so the first attempt is stale before it settles.
    const pending: ((volumes: Volume[]) => void)[] = [];
    mockListVolumes(
      () =>
        new Promise((resolve) => {
          pending.push(resolve);
        }),
    );
    render(
      <StrictMode>
        <App />
      </StrictMode>,
    );
    await screen.findByText(/0\.0\.0-test/);
    expect(pending).toHaveLength(2);
    const [stale, latest] = pending;

    await act(async () => latest?.([volume('b', '/srv', true)]));
    await act(async () => stale?.([volume('a', '/data', true)]));
    expect(railPicker()).toHaveAccessibleName(/^Volume \/srv · ext4\b/);
  });

  it('renders the Overview heading', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    await volumesDetected();
    expect(screen.getByRole('heading', { name: 'Overview' })).toBeInTheDocument();
  });

  it('shows the app version once get_app_info resolves', async () => {
    render(<App />);
    expect(await screen.findByText(/0\.0\.0-test/)).toBeInTheDocument();
    await volumesDetected();
  });

  it('opens the Snapshots screen from the rail without listing, and returns to Overview', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    await volumesDetected();
    const snapshots = screen.getByRole('button', { name: 'Snapshots' });
    fireEvent.click(snapshots);

    expect(screen.getByRole('heading', { name: 'Snapshots' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'No Scan yet' })).toBeInTheDocument();
    expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
    expect(vi.mocked(invoke).mock.calls.map(([cmd]) => cmd)).not.toContain('list_snapshots');
    expect(screen.queryByRole('heading', { name: 'Overview' })).not.toBeInTheDocument();
    expect(snapshots).toHaveAttribute('aria-current', 'page');
    expect(screen.getByRole('button', { name: 'Overview' })).not.toHaveAttribute('aria-current');

    fireEvent.click(screen.getByRole('button', { name: 'Overview' }));
    await screen.findByText(/0\.0\.0-test/);
    expect(screen.getByRole('heading', { name: 'Overview' })).toBeInTheDocument();
    expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
  });

  it('shows Rescan on Overview only, and the Plan tray on every screen', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    await volumesDetected();
    expect(screen.getByRole('button', { name: 'Rescan' })).not.toHaveAttribute('aria-disabled');
    expect(screen.getByRole('button', { name: 'Review plan' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    expect(screen.getByRole('banner')).toHaveTextContent('Plan0 Items · 0 B');

    for (const screenName of ['Build artifacts', 'History']) {
      fireEvent.click(screen.getByRole('button', { name: screenName }));
      expect(screen.queryByRole('button', { name: 'Rescan' })).not.toBeInTheDocument();
      expect(
        within(screen.getByRole('banner')).getByRole('button', { name: 'Review plan' }),
      ).toHaveAttribute('aria-disabled', 'true');
    }
  });

  it('opens the review sheet from the Plan tray on a Category screen, over that screen', async () => {
    mockCompletedScan();
    await completeScan();
    fireEvent.click(screen.getByRole('button', { name: 'Include Build output' }));
    fireEvent.click(screen.getByRole('button', { name: 'Open Build output' }));
    const banner = screen.getByRole('banner');
    expect(banner).toHaveTextContent(/Plan\d+ Items? · /);
    const trigger = within(banner).getByRole('button', { name: 'Review plan' });
    fireEvent.click(trigger);
    const dialog = await screen.findByRole('dialog');
    expect(dialog).toHaveAttribute('aria-modal', 'true');
    expect(trigger.closest('.review-host')).toHaveAttribute('inert');
    expect(screen.getByRole('region', { name: 'Selected', hidden: true })).toBeInTheDocument();
    fireEvent.keyDown(dialog, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(document.activeElement).toBe(trigger);
  });

  it('keeps the rail and Volume picker outside the modal boundary and restores focus on close', async () => {
    mockCompletedScan();
    const rail = await completeScan();
    fireEvent.click(screen.getByRole('button', { name: 'Include Build output' }));
    const trigger = screen.getByRole('button', { name: 'Review plan' });
    const overviewContent = trigger.closest('.review-host');
    const railButton = within(rail).getByRole('button', { name: 'History' });
    const picker = within(rail).getByRole('button', { name: /^Volume \/data · btrfs\b/ });

    fireEvent.click(trigger);
    const dialog = await screen.findByRole('dialog');
    expect(dialog).toHaveAttribute('aria-modal', 'true');
    expect(rail).toHaveAttribute('inert');
    expect(rail).toHaveAttribute('aria-hidden', 'true');
    expect(overviewContent).toHaveAttribute('inert');
    expect(overviewContent).toHaveAttribute('aria-hidden', 'true');
    expect(screen.queryByRole('navigation', { name: 'Primary' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'History' })).not.toBeInTheDocument();
    expect(
      screen.queryByRole('button', { name: /^Volume \/data · btrfs\b/ }),
    ).not.toBeInTheDocument();

    act(() => railButton.focus());
    expect(document.activeElement?.closest('dialog')).toBe(dialog);
    act(() => picker.focus());
    expect(document.activeElement?.closest('dialog')).toBe(dialog);
    expect(within(rail).queryByRole('listbox', { hidden: true })).not.toBeInTheDocument();

    fireEvent.keyDown(dialog, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(rail).not.toHaveAttribute('inert');
    expect(rail).not.toHaveAttribute('aria-hidden');
    expect(overviewContent).not.toHaveAttribute('inert');
    expect(overviewContent).not.toHaveAttribute('aria-hidden');
    expect(screen.getByRole('navigation', { name: 'Primary' })).toBeInTheDocument();
    expect(document.activeElement).toBe(trigger);
    act(() => picker.focus());
    expect(document.activeElement).toBe(picker);
  });

  it('shows a pending Run, streamed output, Stop, and a completed Reconciliation after navigation', async () => {
    const plan: Plan = {
      fingerprint: 'a1b2c3d4e5f60718',
      steps: [
        {
          id: 1,
          title: 'Build output',
          category: 'build-artifacts',
          itemIds: [1],
          itemPaths: ['/data/build'],
          display: 'rm -- /data/build',
          kind: { kind: 'user-command', argv: ['rm', '--', '/data/build'] },
          needsRoot: false,
          expectedBytes: 40_000_000,
          dependsOn: [],
        },
      ],
    };
    let finishRun: ((report: RunReport) => void) | undefined;
    let sendEvent: ((event: RunEvent) => void) | undefined;
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'list_volumes') return [scannedVolume];
      if (cmd === 'load_cached_scan')
        return { report: scanReport, staleAfterSecs: 86_400, staleAfterDays: 14 };
      if (cmd === 'build_plan') return plan;
      if (cmd === 'start_run') {
        sendEvent = (args as { onEvent: Channel<RunEvent> }).onEvent.onmessage;
        return new Promise<RunReport>((resolve) => {
          finishRun = resolve;
        });
      }
      if (cmd === 'stop_run') return true;
      return defaultInvoke?.(cmd, args);
    });

    render(<App />);
    await screen.findByRole('button', { name: 'Open Build output' });
    fireEvent.click(screen.getByRole('button', { name: 'Include Build output' }));
    fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    const dialog = screen.getByRole('dialog');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Start run' }));

    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Cleaning run' })).toBeInTheDocument();
    expect(screen.getByRole('status')).toHaveTextContent('Running');
    expect(screen.getByRole('status')).toHaveFocus();
    act(() =>
      sendEvent?.({ kind: 'line', step: 1, stream: 'stdout', line: 'Removed build output' }),
    );
    expect(screen.getByText('Removed build output')).toBeInTheDocument();
    act(() => {
      for (let index = 0; index < RUN_OUTPUT_LIMIT + 25; index += 1) {
        sendEvent?.({ kind: 'line', step: 1, stream: 'stdout', line: `recent line ${index}` });
      }
    });
    const output = screen.getByRole('region', { name: 'Output' });
    expect(output.querySelectorAll('.run-output__line')).toHaveLength(RUN_OUTPUT_LIMIT);
    expect(screen.queryByText('Removed build output')).not.toBeInTheDocument();
    expect(screen.getByText(`recent line ${RUN_OUTPUT_LIMIT + 24}`)).toBeInTheDocument();
    expect(
      screen.getByText(`Showing the latest ${RUN_OUTPUT_LIMIT} Step output events.`),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Stop run' }));
    expect(invoke).toHaveBeenCalledWith('stop_run');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();

    await act(async () =>
      finishRun?.({
        steps: [{ step: 1, outcome: { outcome: 'done' }, deletedBytes: 40_000_000 }],
        reconciliation: {
          deletedBytes: 40_000_000,
          movedBytes: 0,
          availBeforeBytes: 100_000_000,
          availAfterBytes: 110_000_000,
          gainedBytes: 10_000_000,
          notYetReturnedBytes: 30_000_000,
          measuredAt: 0,
          mayStillBeSettling: false,
          mayBeCompressed: false,
        },
      }),
    );
    const result = screen.getByRole('region', { name: 'Reconciliation' });
    expect(within(result).getByText('40 MB')).toBeInTheDocument();
    expect(within(result).getByText('+10 MB')).toBeInTheDocument();
    expect(within(result).getByText('30 MB')).toBeInTheDocument();
    expect(
      within(screen.getByRole('list', { name: 'Steps' })).getByRole('listitem', {
        name: 'Step 1: Build output, Done',
      }),
    ).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Build artifacts' }));
    expect(screen.getByRole('heading', { name: 'Build artifacts' })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'View Run' }));
    expect(screen.getByRole('heading', { name: 'Cleaning run' })).toBeInTheDocument();
    expect(
      within(screen.getByRole('region', { name: 'Reconciliation' })).getByText('+10 MB'),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Overview' }));
    expect(screen.getByRole('heading', { name: 'Overview' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Cleaning run' })).not.toBeInTheDocument();
  });

  it('blocks a second review while a Run is active', async () => {
    const plan: Plan = {
      fingerprint: 'a1b2c3d4e5f60718',
      steps: [
        {
          id: 1,
          title: 'Build output',
          category: 'build-artifacts',
          itemIds: [1],
          itemPaths: ['/data/build'],
          display: 'rm -- /data/build',
          kind: { kind: 'user-command', argv: ['rm', '--', '/data/build'] },
          needsRoot: false,
          expectedBytes: 40_000_000,
          dependsOn: [],
        },
      ],
    };
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'list_volumes') return [scannedVolume];
      if (cmd === 'load_cached_scan')
        return { report: scanReport, staleAfterSecs: 86_400, staleAfterDays: 14 };
      if (cmd === 'build_plan') return plan;
      if (cmd === 'start_run') return new Promise<RunReport>(() => {});
      return defaultInvoke?.(cmd, args);
    });

    render(<App />);
    await screen.findByRole('button', { name: 'Open Build output' });
    fireEvent.click(screen.getByRole('button', { name: 'Include Build output' }));
    fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Start run' }));

    const startCalls = () => vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'start_run');
    expect(startCalls()).toHaveLength(1);
    expect(startCalls()[0]?.[1]).toMatchObject({
      selection: ['/data/build'],
      reviewedFingerprint: plan.fingerprint,
    });
    expect(screen.getByRole('status')).toHaveTextContent('Running');

    fireEvent.click(screen.getByRole('button', { name: 'Overview' }));
    const review = screen.getByRole('button', { name: 'Review plan' });
    expect(review).toHaveAttribute('aria-disabled', 'true');
    expect(review).toHaveAccessibleDescription('A Run is already running.');
    fireEvent.click(review);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(startCalls()).toHaveLength(1);

    fireEvent.click(screen.getByRole('button', { name: 'View Run' }));
    expect(screen.getByRole('status')).toHaveTextContent('Running');
    expect(startCalls()).toHaveLength(1);
  });

  it('marks History as current in the rail while the Run screen is shown', async () => {
    const plan: Plan = {
      fingerprint: 'a1b2c3d4e5f60718',
      steps: [
        {
          id: 1,
          title: 'Build output',
          category: 'build-artifacts',
          itemIds: [1],
          itemPaths: ['/data/build'],
          display: 'rm -- /data/build',
          kind: { kind: 'user-command', argv: ['rm', '--', '/data/build'] },
          needsRoot: false,
          expectedBytes: 40_000_000,
          dependsOn: [],
        },
      ],
    };
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'list_volumes') return [scannedVolume];
      if (cmd === 'load_cached_scan')
        return { report: scanReport, staleAfterSecs: 86_400, staleAfterDays: 14 };
      if (cmd === 'build_plan') return plan;
      if (cmd === 'start_run') return new Promise<RunReport>(() => {});
      return defaultInvoke?.(cmd, args);
    });

    render(<App />);
    await screen.findByRole('button', { name: 'Open Build output' });
    fireEvent.click(screen.getByRole('button', { name: 'Include Build output' }));
    fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Start run' }));
    expect(await screen.findByRole('heading', { name: 'Cleaning run' })).toBeInTheDocument();

    const rail = screen.getByRole('navigation', { name: 'Primary' });
    const history = within(rail).getByRole('button', { name: 'History' });
    expect(history).toHaveAttribute('aria-current', 'page');
    const current = within(rail)
      .getAllByRole('button')
      .filter((button) => button.hasAttribute('aria-current'));
    expect(current).toEqual([history]);
    expect(within(rail).getByRole('button', { name: 'Overview' })).not.toHaveAttribute(
      'aria-current',
    );
    expect(within(rail).queryByRole('button', { name: 'Run' })).not.toBeInTheDocument();

    fireEvent.click(history);
    expect(screen.getByRole('heading', { name: 'History' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Cleaning run' })).not.toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Run status' })).not.toBeInTheDocument();
    expect(history).toHaveAttribute('aria-current', 'page');
    expect(await screen.findByText('No Runs yet')).toBeInTheDocument();
  });

  it('reopens review on the Overview for an in-use Step on Retry, without starting a Run', async () => {
    let finishRun: ((report: RunReport) => void) | undefined;
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'list_volumes') return [scannedVolume];
      if (cmd === 'load_cached_scan')
        return { report: scanReport, staleAfterSecs: 86_400, staleAfterDays: 14 };
      if (cmd === 'build_plan') return buildPlan;
      if (cmd === 'start_run')
        return new Promise<RunReport>((resolve) => {
          finishRun = resolve;
        });
      return defaultInvoke?.(cmd, args);
    });

    render(<App />);
    await screen.findByRole('button', { name: 'Open Build output' });
    fireEvent.click(screen.getByRole('button', { name: 'Include Build output' }));
    fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Start run' }));
    const startCalls = () => vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'start_run');
    const buildCalls = () => vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'build_plan');
    expect(startCalls()).toHaveLength(1);
    expect(buildCalls()).toHaveLength(1);

    await act(async () =>
      finishRun?.({
        steps: [
          {
            step: 1,
            outcome: { outcome: 'in-use', pid: 42, comm: 'cargo', cwd: '/data/build' },
            deletedBytes: 0,
          },
        ],
        reconciliation: {
          deletedBytes: 0,
          movedBytes: 0,
          availBeforeBytes: 100_000_000,
          availAfterBytes: 100_000_000,
          gainedBytes: 0,
          notYetReturnedBytes: 0,
          measuredAt: 0,
          mayStillBeSettling: false,
          mayBeCompressed: false,
        },
      }),
    );
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    const step = screen.getByRole('listitem', { name: /^Step 1: Build output, / });
    fireEvent.click(within(step).getByRole('button', { name: 'Retry' }));

    expect(screen.queryByRole('heading', { name: 'Cleaning run' })).not.toBeInTheDocument();
    const dialog = await screen.findByRole('dialog', { name: /Steps on \/data/ });
    expect(await within(dialog).findByText('rm -- /data/build')).toBeInTheDocument();
    expect(buildCalls()).toHaveLength(2);
    expect(buildCalls()[1]?.[1]).toEqual({ selection: ['/data/build'], moves: [] });
    expect(startCalls()).toHaveLength(1);

    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Overview' })).toBeInTheDocument();
    expect(within(rail).getByRole('button', { name: 'Overview' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    fireEvent.click(screen.getByRole('button', { name: 'View Run' }));
    expect(screen.getByRole('heading', { name: 'Cleaning run' })).toBeInTheDocument();
    expect(within(rail).getByRole('button', { name: 'History' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    expect(startCalls()).toHaveLength(1);
  });

  it("rescans the Run's Volume from the Run screen and shows it on the Overview", async () => {
    let finishRun: ((report: RunReport) => void) | undefined;
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'list_volumes') return [scannedVolume];
      if (cmd === 'load_cached_scan')
        return { report: scanReport, staleAfterSecs: 86_400, staleAfterDays: 14 };
      if (cmd === 'build_plan') return buildPlan;
      if (cmd === 'start_run')
        return new Promise<RunReport>((resolve) => {
          finishRun = resolve;
        });
      if (cmd === 'start_scan') return new Promise(() => {});
      return defaultInvoke?.(cmd, args);
    });

    render(<App />);
    await screen.findByRole('button', { name: 'Open Build output' });
    fireEvent.click(screen.getByRole('button', { name: 'Include Build output' }));
    fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Start run' }));
    expect(screen.queryByRole('button', { name: 'Rescan now' })).not.toBeInTheDocument();

    await act(async () =>
      finishRun?.({
        steps: [{ step: 1, outcome: { outcome: 'done' }, deletedBytes: 1_000 }],
        reconciliation: {
          deletedBytes: 1_000,
          movedBytes: 0,
          availBeforeBytes: 100_000_000,
          availAfterBytes: 100_001_000,
          gainedBytes: 1_000,
          notYetReturnedBytes: 0,
          measuredAt: 0,
          mayStillBeSettling: false,
          mayBeCompressed: false,
        },
      }),
    );
    fireEvent.click(screen.getByRole('button', { name: 'Rescan now' }));

    expect(invoke).toHaveBeenCalledWith(
      'start_scan',
      expect.objectContaining({ volumeId: scannedVolume.uuid }),
    );
    expect(screen.queryByRole('heading', { name: 'Cleaning run' })).not.toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Scanning /data' })).toBeInTheDocument();
  });

  it('opens review in place for the snapshots pruned from the Run screen, as one gated snapper Step', async () => {
    // A btrfs root Volume whose `/` mount is snapper config `root`'s subvolume.
    const rootVolume: Volume = {
      ...scannedVolume,
      uuid: 'root-volume',
      mounts: [{ target: '/', fsroot: '/@', subvolume: '/@', options: ['rw'] }],
    };
    const rootReport: ScanReport = { ...scanReport, volume: rootVolume, snapperConfigured: true };
    // Taken before the Run starts, whatever the clock says.
    const snapshotItem = (number: number, date: string): ScanItem => ({
      ...buildItem,
      path: `snapper:root/${number}`,
      category: 'snapshots',
      safety: 'your-call',
      clean: { kind: 'privileged', op: { op: 'snapper-delete', config: 'root', ids: [number] } },
      sizeBytes: 2_000_000_000,
      detector: 'snapper',
      label: 'Snapper snapshot',
      command: `/usr/bin/snapper --config root delete ${number}`,
      snapshot: {
        config: 'root',
        number,
        kind: 'single',
        date,
        description: 'nightly',
        cleanup: 'timeline',
        preNumber: null,
      },
    });
    const snapshots = [
      snapshotItem(412, '2020-09-12 08:41:07'),
      snapshotItem(416, '2020-09-28 00:00:01'),
      snapshotItem(420, '2020-10-01 12:30:00'),
    ];
    const listed: SnapshotsOutcome = {
      state: 'listed',
      view: {
        source: 'snapper',
        category: {
          id: 'snapper',
          category: 'snapshots',
          label: 'Snapper snapshots',
          items: snapshots,
          readings: [],
          totalBytes: 6_000_000_000,
          error: null,
          denied: null,
        },
        failed: [],
        quotas: { state: 'on', inconsistent: false },
        configs: [{ config: 'root', subvolume: '/' }],
      },
    };
    const prunePlan: Plan = {
      fingerprint: 'f0e1d2c3b4a59687',
      steps: [
        {
          id: 1,
          title: 'Snapper snapshot',
          category: 'snapshots',
          itemIds: [3, 4],
          itemPaths: ['snapper:root/412', 'snapper:root/420'],
          display: '/usr/bin/snapper --config root delete 412 420',
          kind: {
            kind: 'privileged',
            op: { op: 'snapper-delete', config: 'root', ids: [412, 420] },
          },
          needsRoot: true,
          expectedBytes: 4_000_000_000,
          dependsOn: [],
        },
      ],
    };
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'list_volumes') return [rootVolume];
      if (cmd === 'load_cached_scan')
        return { report: rootReport, staleAfterSecs: 86_400, staleAfterDays: 14 };
      if (cmd === 'build_plan') {
        const { selection } = args as { selection: string[] };
        return selection.some((path) => path.startsWith('snapper:')) ? prunePlan : buildPlan;
      }
      if (cmd === 'start_run')
        return {
          steps: [{ step: 1, outcome: { outcome: 'done' }, deletedBytes: 40_000_000 }],
          reconciliation: {
            deletedBytes: 40_000_000,
            movedBytes: 0,
            availBeforeBytes: 100_000_000,
            availAfterBytes: 110_000_000,
            gainedBytes: 10_000_000,
            notYetReturnedBytes: 30_000_000,
            measuredAt: 0,
            mayStillBeSettling: false,
            mayBeCompressed: false,
          },
        } satisfies RunReport;
      if (cmd === 'list_snapshots') return listed;
      return defaultInvoke?.(cmd, args);
    });
    const calls = (name: string) => vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === name);

    render(<App />);
    await screen.findByRole('button', { name: 'Open Build output' });
    fireEvent.click(screen.getByRole('button', { name: 'Include Build output' }));
    fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Start run' }));
    await screen.findByRole('region', { name: 'Reconciliation' });

    const card = await screen.findByRole('region', { name: `Gate: ${PIN_CHECK_TITLE}` });
    await act(async () =>
      fireEvent.click(within(card).getByRole('button', { name: 'Authenticate' })),
    );
    expect(calls('list_snapshots')).toHaveLength(1);
    expect(getScan().report?.categories.map((category) => category.id)).toContain('snapper');

    const panel = await screen.findByRole('region', { name: 'Pinned by snapshots' });
    fireEvent.click(within(panel).getByRole('button', { name: 'Include snapper:root/412' }));
    fireEvent.click(within(panel).getByRole('button', { name: 'Include snapper:root/420' }));
    fireEvent.click(within(panel).getByRole('button', { name: 'Prune selected' }));

    // The sheet opens over the finished Run, never on a stale Overview.
    const dialog = await screen.findByRole('dialog', { name: /Steps on \// });
    expect(
      await within(dialog).findByText('/usr/bin/snapper --config root delete 412 420'),
    ).toBeInTheDocument();
    expect(calls('build_plan')).toHaveLength(2);
    expect(calls('build_plan')[1]?.[1]).toEqual({
      selection: ['snapper:root/412', 'snapper:root/420'],
      moves: [],
    });
    const steps = within(dialog).getByRole('list', { name: 'Steps, in Run order' });
    expect(within(steps).getAllByRole('listitem')).toHaveLength(1);
    expect(screen.getByRole('heading', { name: 'Cleaning run', hidden: true })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Overview', hidden: true })).toBeNull();
    expect(calls('start_run')).toHaveLength(1);
  });

  it('shows a failed Step and reads unmeasured free space as not measured', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'start_run')
        return {
          steps: [
            {
              step: 1,
              outcome: {
                outcome: 'failed',
                exitCode: 1,
                signal: null,
                stderrTail: ['permission denied'],
              },
              deletedBytes: 0,
            },
          ],
          reconciliation: {
            deletedBytes: 0,
            availBeforeBytes: null,
            availAfterBytes: null,
            gainedBytes: null,
            notYetReturnedBytes: null,
            measuredAt: 0,
            mayStillBeSettling: false,
            mayBeCompressed: false,
          },
        };
      return defaultInvoke?.(cmd, args);
    });
    render(<App />);
    await volumesDetected();
    act(() => beginRun(['/data/build'], [], buildPlan));
    fireEvent.click(await screen.findByRole('button', { name: 'View Run' }));
    expect(
      await screen.findByText('Failed', { selector: '.run-view__status' }),
    ).toBeInTheDocument();
    const failed = screen.getByRole('listitem', { name: 'Step 1: Build output, Failed' });
    expect(within(failed).getByText('exit 1')).toBeInTheDocument();
    expect(within(failed).getByText('permission denied')).toBeInTheDocument();
    const reconciliation = screen.getByRole('region', { name: 'Reconciliation' });
    expect(within(reconciliation).getAllByText('not measured')).toHaveLength(2);
    expect(within(reconciliation).getByRole('img')).toHaveAccessibleName(
      /free space gained not measured; not yet returned not measured/,
    );
  });

  it('shows a stopped Run with its partial Reconciliation', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'start_run')
        return {
          steps: [{ step: 1, outcome: { outcome: 'stopped' }, deletedBytes: 0 }],
          reconciliation: {
            deletedBytes: 0,
            availBeforeBytes: 100,
            availAfterBytes: 100,
            gainedBytes: 0,
            notYetReturnedBytes: 0,
            measuredAt: 0,
            mayStillBeSettling: false,
            mayBeCompressed: false,
          },
        };
      return defaultInvoke?.(cmd, args);
    });
    render(<App />);
    await volumesDetected();
    act(() => beginRun(['/data/build'], [], buildPlan));
    fireEvent.click(await screen.findByRole('button', { name: 'View Run' }));
    expect(
      await screen.findByText('Stopped', { selector: '.run-view__status' }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole('listitem', { name: 'Step 1: Build output, Stopped' }),
    ).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Reconciliation' })).toBeInTheDocument();
  });

  it.each([
    {
      name: 'a missing path',
      outcome: { outcome: 'skipped', preflight: { kind: 'missing', path: '/data/missing' } },
      label: 'Skipped',
      detail: 'missing · /data/missing',
    },
    {
      name: 'an in-use path',
      outcome: { outcome: 'in-use', pid: 42, comm: 'builder', cwd: '/data/build' },
      label: 'In use',
      detail: 'builder (PID 42) in /data/build',
    },
    {
      name: 'a Gate whose polkit dialog was dismissed',
      outcome: { outcome: 'gate-skipped', reason: 'polkit-dismissed' },
      label: 'Skipped',
      detail: 'you dismissed the polkit dialog',
    },
    {
      name: 'a Step blocked by a dependency',
      outcome: { outcome: 'not-run', reason: { kind: 'depends-on', step: 1 } },
      label: 'Not run',
      detail: 'depends on Step 1',
    },
    {
      name: 'a Step left after a stop request',
      outcome: { outcome: 'not-run', reason: { kind: 'stopped' } },
      label: 'Not run',
      detail: 'Run stopped',
    },
    {
      name: 'a Step skipped by a changed path',
      outcome: { outcome: 'skipped', preflight: { kind: 'symlink', path: '/data/changed' } },
      label: 'Skipped',
      detail: 'changed since the Scan · /data/changed',
    },
  ] as const)(
    'shows an incomplete Run and the reason for $name',
    async ({ outcome, label, detail }) => {
      const twoStepPlan: Plan = {
        ...buildPlan,
        steps: [
          ...buildPlan.steps,
          {
            id: 2,
            title: 'Old build output',
            category: 'build-artifacts',
            itemIds: [2],
            itemPaths: ['/data/old'],
            display: 'rm -- /data/old',
            kind: { kind: 'user-command', argv: ['rm', '--', '/data/old'] },
            needsRoot: false,
            expectedBytes: 10_000_000,
            dependsOn: [],
          },
        ],
      };
      const report: RunReport = {
        steps: [
          { step: 1, outcome: { outcome: 'done' }, deletedBytes: 40_000_000 },
          { step: 2, outcome, deletedBytes: 0 },
        ],
        reconciliation: {
          deletedBytes: 40_000_000,
          movedBytes: 0,
          availBeforeBytes: 100_000_000,
          availAfterBytes: 110_000_000,
          gainedBytes: 10_000_000,
          notYetReturnedBytes: 30_000_000,
          measuredAt: 0,
          mayStillBeSettling: false,
          mayBeCompressed: false,
        },
      };
      vi.mocked(invoke).mockImplementation(async (cmd, args) => {
        if (cmd === 'start_run') return report;
        return defaultInvoke?.(cmd, args);
      });
      render(<App />);
      await volumesDetected();
      act(() => beginRun(['/data/build', '/data/old'], [], twoStepPlan));
      fireEvent.click(await screen.findByRole('button', { name: 'View Run' }));

      expect(
        await screen.findByText('Incomplete', { selector: '.run-view__status' }),
      ).toBeVisible();
      const steps = screen.getByRole('list', { name: 'Steps' });
      expect(
        within(steps).getByRole('listitem', { name: 'Step 1: Build output, Done' }),
      ).toBeVisible();
      const step2 = within(steps).getByRole('listitem', {
        name: `Step 2: Old build output, ${label}`,
      });
      expect(within(step2).getByText(detail)).toBeVisible();
      const reconciliation = screen.getByRole('region', { name: 'Reconciliation' });
      expect(within(reconciliation).getByText('40 MB')).toBeVisible();
      expect(within(reconciliation).getByText('+10 MB')).toBeVisible();
    },
  );

  it('shows a backend Run error and retains it after navigation', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'start_run') throw 'fingerprint changed';
      return defaultInvoke?.(cmd, args);
    });
    render(<App />);
    await volumesDetected();
    act(() => beginRun(['/data/build'], [], buildPlan));
    fireEvent.click(await screen.findByRole('button', { name: 'View Run' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('fingerprint changed');
    fireEvent.click(screen.getByRole('button', { name: 'Overview' }));
    fireEvent.click(screen.getByRole('button', { name: 'View Run' }));
    expect(screen.getByRole('alert')).toHaveTextContent('fingerprint changed');
  });

  it('opens the Large files & games screen from the rail', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    await volumesDetected();
    fireEvent.click(screen.getByRole('button', { name: 'Large files & games' }));

    expect(
      screen.getByRole('heading', { level: 1, name: 'Large files & games' }),
    ).toBeInTheDocument();
    expect(await screen.findByText('No Scan yet')).toBeInTheDocument();
    expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
  });

  it.each(['Package caches', 'Containers', 'System & apps'])(
    'opens the %s screen from the rail',
    async (name) => {
      render(<App />);
      await screen.findByText(/0\.0\.0-test/);
      await volumesDetected();
      const rail = screen.getByRole('navigation', { name: 'Primary' });
      fireEvent.click(within(rail).getByRole('button', { name }));

      expect(screen.getByRole('heading', { name })).toBeInTheDocument();
      expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
    },
  );

  it('opens the History screen from the rail', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    await volumesDetected();
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    const history = within(rail).getByRole('button', { name: 'History' });
    fireEvent.click(history);

    expect(history).toHaveAttribute('aria-current', 'page');
    expect(screen.getByRole('heading', { name: 'History' })).toBeInTheDocument();
    expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
    expect(await screen.findByText('No Runs yet')).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith('list_runs');
  });

  it('keeps the completed report and selection after leaving Overview and returning', async () => {
    mockCompletedScan();
    const rail = await completeScan();
    expect(selectedToReclaim()).toHaveTextContent(formatBytes(0));

    fireEvent.click(screen.getByRole('button', { name: 'Include Build output' }));
    expect(selectedToReclaim()).toHaveTextContent(formatBytes(40_000_000));
    fireEvent.click(within(rail).getByRole('button', { name: 'System & apps' }));
    expect(screen.getByRole('heading', { name: 'System & apps' })).toBeInTheDocument();
    fireEvent.click(within(rail).getByRole('button', { name: 'Overview' }));
    await screen.findByText(/0\.0\.0-test/);

    expect(screen.getByRole('button', { name: 'Open Build output' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Choose items in Games' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Exclude Build output' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(selectedToReclaim()).toHaveTextContent(formatBytes(40_000_000));
  });

  it('opens the Build artifacts table from Open Build output', async () => {
    mockCompletedScan(buildArtifactsReport);
    const rail = await completeScan();
    fireEvent.click(screen.getByRole('button', { name: 'Open Build output' }));

    expect(within(rail).getByRole('button', { name: 'Build artifacts' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    expect(screen.getByRole('heading', { name: 'Build artifacts' })).toBeInTheDocument();
    const table = await screen.findByRole('region', { name: 'Build artifacts' });
    for (const item of buildArtifactsReport.categories[0].items) {
      const row = within(table).getByText(item.path).closest('li');
      expect(row).not.toBeNull();
      expect(row).toHaveTextContent(formatBytes(item.sizeBytes));
    }
    expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
  });

  it('opens the matching rail screen from Choose items in Games', async () => {
    mockCompletedScan();
    const rail = await completeScan();
    fireEvent.click(screen.getByRole('button', { name: 'Choose items in Games' }));

    expect(within(rail).getByRole('button', { name: 'Large files & games' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    expect(
      screen.getByRole('heading', { level: 1, name: 'Large files & games' }),
    ).toBeInTheDocument();
    expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
  });

  it('lists every Build artifacts Item of the Scan with its size', async () => {
    mockCompletedScan(buildArtifactsReport);
    const rail = await completeScan();
    fireEvent.click(within(rail).getByRole('button', { name: 'Build artifacts' }));

    const table = await screen.findByRole('region', { name: 'Build artifacts' });
    for (const item of buildArtifactsReport.categories[0].items) {
      const row = within(table).getByText(item.path).closest('li');
      expect(row).not.toBeNull();
      expect(row).toHaveTextContent(formatBytes(item.sizeBytes));
    }
    expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
  });

  it('shares the selection made on Build artifacts with the Overview', async () => {
    mockCompletedScan(buildArtifactsReport);
    const rail = await completeScan();
    expect(selectedToReclaim()).toHaveTextContent(formatBytes(0));
    fireEvent.click(within(rail).getByRole('button', { name: 'Build artifacts' }));

    const path = '/data/src/app/target';
    fireEvent.click(await screen.findByRole('button', { name: `Include ${path}` }));
    expect(screen.getByRole('button', { name: `Exclude ${path}` })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    fireEvent.click(within(rail).getByRole('button', { name: 'Overview' }));
    await screen.findByText(/0\.0\.0-test/);

    expect(selectedToReclaim()).toHaveTextContent(formatBytes(7_000_000));
  });

  it('opens Snapshots from the btrfs snapshot note', async () => {
    mockCompletedScan();
    const rail = await completeScan();
    fireEvent.click(screen.getByRole('button', { name: 'Inspect snapshots' }));

    expect(within(rail).getByRole('button', { name: 'Snapshots' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    expect(screen.getByRole('heading', { name: 'Snapshots' })).toBeInTheDocument();
    expect(await screen.findByRole('region', { name: 'Gate: List snapshots' })).toBeInTheDocument();
    expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
    expect(vi.mocked(invoke).mock.calls.map(([cmd]) => cmd)).not.toContain('list_snapshots');
  });

  it('opens Snapshots on a cached report at the List snapshots Gate, for the Volume shown', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'list_volumes') return [scannedVolume];
      if (cmd === 'load_cached_scan')
        return { report: scanReport, staleAfterSecs: 86_400, staleAfterDays: 14 };
      if (cmd === 'list_snapshots') return { state: 'skipped', reason: 'polkit-dismissed' };
      return defaultInvoke?.(cmd, args);
    });
    render(<App />);
    fireEvent.click(await screen.findByRole('button', { name: 'Inspect snapshots' }));

    expect(screen.getByRole('heading', { name: 'Snapshots' })).toBeInTheDocument();
    const gate = await screen.findByRole('region', { name: 'Gate: List snapshots' });
    expect(screen.queryByRole('button', { name: 'Go to Overview' })).toBeNull();
    expect(vi.mocked(invoke).mock.calls.map(([cmd]) => cmd)).not.toContain('list_snapshots');
    await act(async () =>
      fireEvent.click(within(gate).getByRole('button', { name: 'Authenticate' })),
    );
    expect(invoke).toHaveBeenCalledWith('list_snapshots', { volumeId: scannedVolume.uuid });
  });

  it('opens Snapshots from the rail with a stored Scan at the List snapshots Gate', async () => {
    mockCompletedScan();
    const rail = await completeScan();
    fireEvent.click(within(rail).getByRole('button', { name: 'Snapshots' }));

    expect(screen.getByRole('heading', { name: 'Snapshots' })).toBeInTheDocument();
    expect(await screen.findByRole('region', { name: 'Gate: List snapshots' })).toBeInTheDocument();
    expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
    expect(vi.mocked(invoke).mock.calls.map(([cmd]) => cmd)).not.toContain('list_snapshots');
  });

  it('shows the Settings screen from the rail footer, and leaves it from the list', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'get_settings') {
        return {
          staleAfterDays: 14,
          agentCheckoutRoots: [],
          scanStaleAfterHours: 24,
          protectedPaths: ['/home/u/work'],
          excludedPaths: [],
          ignoredVolumes: [],
          disabledDetectors: [],
        };
      }
      return defaultInvoke?.(cmd, args);
    });
    render(<App />);
    await volumesDetected();
    await screen.findByText(/0\.0\.0-test/);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    const settings = within(rail).getByRole('button', { name: 'Settings' });

    fireEvent.click(settings);
    expect(settings).toHaveAttribute('aria-current', 'page');
    expect(within(rail).getByRole('button', { name: 'Overview' })).not.toHaveAttribute(
      'aria-current',
    );
    expect(screen.getByRole('heading', { name: 'Settings' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Protected paths' })).toBeInTheDocument();
    expect(await screen.findByText('/home/u/work')).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith('get_settings');

    fireEvent.click(within(rail).getByRole('button', { name: 'History' }));
    expect(settings).not.toHaveAttribute('aria-current');
    expect(screen.queryByRole('heading', { name: 'Protected paths' })).not.toBeInTheDocument();
    expect(await screen.findByText('No Runs yet')).toBeInTheDocument();
  });
});
