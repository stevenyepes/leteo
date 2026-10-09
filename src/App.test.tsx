import { Channel, invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { StrictMode } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import App from './App';
import { formatBytes } from './lib/format';
import type { ScanReport } from './lib/scan';
import type { Volume } from './lib/volumes';
import { resetScan } from './state/scan';
import { resetSelection } from './state/selection';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();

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

function mockCompletedScan() {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'list_volumes') return [scannedVolume];
    if (cmd === 'start_scan') return { outcome: 'completed', report: scanReport };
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

describe('App', () => {
  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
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

  it('shows a coming-soon panel for a non-Overview item and returns to Overview', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    await volumesDetected();
    const artifacts = screen.getByRole('button', { name: 'Build artifacts' });
    fireEvent.click(artifacts);

    expect(screen.getByRole('heading', { name: 'Build artifacts' })).toBeInTheDocument();
    expect(screen.getByText(/coming soon/i)).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Overview' })).not.toBeInTheDocument();
    expect(artifacts).toHaveAttribute('aria-current', 'page');
    expect(screen.getByRole('button', { name: 'Overview' })).not.toHaveAttribute('aria-current');

    fireEvent.click(screen.getByRole('button', { name: 'Overview' }));
    await screen.findByText(/0\.0\.0-test/);
    expect(screen.getByRole('heading', { name: 'Overview' })).toBeInTheDocument();
    expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
  });

  it('shows Rescan and Review plan disabled on Overview only', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    await volumesDetected();
    expect(screen.getByRole('button', { name: 'Rescan' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Review plan' })).toBeDisabled();

    fireEvent.click(screen.getByRole('button', { name: 'Build artifacts' }));
    expect(screen.queryByRole('button', { name: 'Rescan' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Review plan' })).not.toBeInTheDocument();
  });

  it('shows a coming-soon panel for System & apps', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    await volumesDetected();
    fireEvent.click(screen.getByRole('button', { name: 'System & apps' }));

    expect(screen.getByRole('heading', { name: 'System & apps' })).toBeInTheDocument();
    expect(screen.getByText(/coming soon/i)).toBeInTheDocument();
  });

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

  it.each([
    ['Open Build output', 'Build artifacts'],
    ['Choose items in Games', 'Large files & games'],
  ])('opens the matching rail screen from %s', async (button, label) => {
    mockCompletedScan();
    const rail = await completeScan();
    fireEvent.click(screen.getByRole('button', { name: button }));

    expect(within(rail).getByRole('button', { name: label })).toHaveAttribute(
      'aria-current',
      'page',
    );
    expect(screen.getByRole('heading', { name: label })).toBeInTheDocument();
    expect(screen.getByText(/coming soon/i)).toBeInTheDocument();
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
    expect(screen.getByText(/coming soon/i)).toBeInTheDocument();
  });

  it('shows the Settings screen from the rail footer, and leaves it from the list', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'get_settings') {
        return {
          staleAfterDays: 14,
          agentCheckoutRoots: [],
          scanStaleAfterHours: 24,
          protectedPaths: ['/home/u/work'],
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
