import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { StrictMode } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import App from './App';
import type { Volume } from './lib/volumes';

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
    if (defaultInvoke) {
      vi.mocked(invoke).mockImplementation(defaultInvoke);
    }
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
    expect(screen.getByRole('heading', { name: 'Overview' })).toBeInTheDocument();
    expect(screen.queryByText(/coming soon/i)).not.toBeInTheDocument();
  });

  it('shows Rescan and Review plan disabled on Overview only', async () => {
    render(<App />);
    await screen.findByText(/0\.0\.0-test/);
    await volumesDetected();
    expect(screen.getByRole('button', { name: 'Rescan' })).toBeDisabled();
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
});
