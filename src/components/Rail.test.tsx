import { fireEvent, render, screen, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { NAV_ITEMS } from '../nav';
import iconsTsx from './icons.tsx?raw';
import { Rail } from './Rail';
import type { VolumeOption } from './VolumePicker';

const VOLUMES: readonly VolumeOption[] = [
  {
    id: 'root',
    mountPoint: '/',
    fsType: 'btrfs',
    encrypted: true,
    used: '120 GB',
    free: '380 GB',
  },
  {
    id: 'data',
    mountPoint: '/data',
    fsType: 'ext4',
    encrypted: false,
    used: '1.2 TB',
    free: '800 GB',
  },
];

describe('NAV_ITEMS', () => {
  it('lists the eight sections in canvas order, System & apps before History', () => {
    expect(NAV_ITEMS.map(({ id, label }) => [id, label])).toEqual([
      ['overview', 'Overview'],
      ['build-artifacts', 'Build artifacts'],
      ['package-caches', 'Package caches'],
      ['containers', 'Containers'],
      ['snapshots', 'Snapshots'],
      ['large-files', 'Large files & games'],
      ['system-apps', 'System & apps'],
      ['history', 'History'],
    ]);
  });
});

describe('Rail', () => {
  it('renders one button per nav item, with the brand wordmark', () => {
    render(<Rail active="overview" onSelect={() => {}} />);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    expect(rail).toHaveTextContent('Leteo');
    for (const { label } of NAV_ITEMS) {
      expect(screen.getByRole('button', { name: label })).toHaveAttribute('type', 'button');
    }
  });

  it('marks only the active item with aria-current="page"', () => {
    render(<Rail active="history" onSelect={() => {}} />);
    expect(screen.getByRole('button', { name: 'History' })).toHaveAttribute('aria-current', 'page');
    for (const { label } of NAV_ITEMS.filter(({ id }) => id !== 'history')) {
      expect(screen.getByRole('button', { name: label })).not.toHaveAttribute('aria-current');
    }
  });

  it('reports the clicked item through onSelect', () => {
    const onSelect = vi.fn();
    render(<Rail active="overview" onSelect={onSelect} />);
    fireEvent.click(screen.getByRole('button', { name: 'Build artifacts' }));
    expect(onSelect).toHaveBeenCalledWith('build-artifacts');
  });

  it('draws the brand mark as a 16px glyph inside a decorative tile', () => {
    const { container } = render(<Rail active="overview" onSelect={() => {}} />);
    const tile = container.querySelector('.rail__brand-tile');
    expect(tile).not.toBeNull();
    expect(tile).toHaveAttribute('aria-hidden', 'true');
    const glyphs = tile?.querySelectorAll('svg') ?? [];
    expect(glyphs).toHaveLength(1);
    expect(glyphs[0]).toHaveAttribute('width', '16');
    expect(glyphs[0]).toHaveAttribute('height', '16');
  });

  it('draws each entry icon as exactly one decorative inline svg', () => {
    const { container } = render(<Rail active="overview" onSelect={() => {}} />);
    // Scoped per entry, so the Volume picker's chevrons do not count.
    for (const { label } of NAV_ITEMS) {
      const svgs = screen.getByRole('button', { name: label }).querySelectorAll('svg');
      expect(svgs).toHaveLength(1);
      expect(svgs[0]).toHaveAttribute('aria-hidden', 'true');
    }
    for (const svg of container.querySelectorAll('svg')) {
      expect(svg).toHaveAttribute('aria-hidden', 'true');
    }
  });

  it.each([
    ['omitted', undefined],
    ['empty', []],
  ])('shows a labelled, disabled Volume picker when volumes are %s', (_, volumes) => {
    render(<Rail active="overview" onSelect={() => {}} volumes={volumes} />);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    expect(within(rail).getByText('Volume')).toHaveClass('label');
    const picker = within(rail).getByRole('button', { name: /^Volume\b/ });
    expect(picker).toHaveAccessibleName('Volume No Volume detected');
    expect(picker).toBeDisabled();
    expect(picker).toHaveTextContent('No Volume detected');
  });

  it('shows a disabled "Volume detection failed" picker when volumeStatus is error', () => {
    render(<Rail active="overview" onSelect={() => {}} volumes={VOLUMES} volumeStatus="error" />);
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    const picker = within(rail).getByRole('button', { name: /^Volume\b/ });
    expect(picker).toHaveAccessibleName('Volume Volume detection failed');
    expect(picker).toBeDisabled();
  });

  it('passes the detection error and Retry through to the picker', () => {
    const onRetryVolumes = vi.fn();
    render(
      <Rail
        active="overview"
        onSelect={() => {}}
        volumeStatus="error"
        volumeError="findmnt timed out"
        onRetryVolumes={onRetryVolumes}
      />,
    );
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    expect(within(rail).getByRole('button', { name: /^Volume\b/ })).toHaveAccessibleDescription(
      'findmnt timed out',
    );
    fireEvent.click(within(rail).getByRole('button', { name: 'Retry' }));
    expect(onRetryVolumes).toHaveBeenCalledTimes(1);
  });

  it('reports a Volume chosen in the picker through onSelectVolume', () => {
    const onSelect = vi.fn();
    const onSelectVolume = vi.fn();
    render(
      <Rail
        active="overview"
        onSelect={onSelect}
        volumes={VOLUMES}
        selectedVolumeId="root"
        onSelectVolume={onSelectVolume}
      />,
    );
    const rail = screen.getByRole('navigation', { name: 'Primary' });
    fireEvent.click(within(rail).getByRole('button', { name: /^Volume\b/ }));
    fireEvent.click(within(rail).getByRole('option', { name: /^\/data · ext4/ }));
    expect(onSelectVolume).toHaveBeenCalledTimes(1);
    expect(onSelectVolume).toHaveBeenCalledWith('data');
    expect(onSelect).not.toHaveBeenCalled();
  });
});

describe('Rail keyboard', () => {
  const entries = () => NAV_ITEMS.map(({ label }) => screen.getByRole('button', { name: label }));

  function expectSingleTabStop(label: string) {
    const stops = entries().filter((entry) => entry.tabIndex === 0);
    expect(stops).toHaveLength(1);
    expect(stops[0]).toHaveAccessibleName(label);
  }

  it('makes the active entry the only tab stop on render', () => {
    render(<Rail active="overview" onSelect={() => {}} />);
    expectSingleTabStop('Overview');
    expect(entries().filter((entry) => entry.tabIndex === -1)).toHaveLength(NAV_ITEMS.length - 1);
  });

  it('moves focus and the tab stop with ArrowDown and ArrowUp', () => {
    render(<Rail active="overview" onSelect={() => {}} />);
    const overview = screen.getByRole('button', { name: 'Overview' });
    overview.focus();

    fireEvent.keyDown(overview, { key: 'ArrowDown' });
    const artifacts = screen.getByRole('button', { name: 'Build artifacts' });
    expect(artifacts).toHaveFocus();
    expectSingleTabStop('Build artifacts');

    fireEvent.keyDown(artifacts, { key: 'ArrowUp' });
    expect(overview).toHaveFocus();
    expectSingleTabStop('Overview');
  });

  it('wraps at both ends of the list', () => {
    render(<Rail active="overview" onSelect={() => {}} />);
    const overview = screen.getByRole('button', { name: 'Overview' });
    const history = screen.getByRole('button', { name: 'History' });
    overview.focus();

    fireEvent.keyDown(overview, { key: 'ArrowUp' });
    expect(history).toHaveFocus();
    expectSingleTabStop('History');

    fireEvent.keyDown(history, { key: 'ArrowDown' });
    expect(overview).toHaveFocus();
    expectSingleTabStop('Overview');
  });

  it('jumps to the first and last entry with Home and End', () => {
    render(<Rail active="snapshots" onSelect={() => {}} />);
    const snapshots = screen.getByRole('button', { name: 'Snapshots' });
    snapshots.focus();

    fireEvent.keyDown(snapshots, { key: 'End' });
    expect(screen.getByRole('button', { name: 'History' })).toHaveFocus();
    expectSingleTabStop('History');

    fireEvent.keyDown(screen.getByRole('button', { name: 'History' }), { key: 'Home' });
    expect(screen.getByRole('button', { name: 'Overview' })).toHaveFocus();
    expectSingleTabStop('Overview');
  });

  it('selects the focused entry with Enter and Space, never with arrows', () => {
    const onSelect = vi.fn();
    render(<Rail active="overview" onSelect={onSelect} />);
    const overview = screen.getByRole('button', { name: 'Overview' });
    overview.focus();

    fireEvent.keyDown(overview, { key: 'ArrowDown' });
    fireEvent.keyDown(screen.getByRole('button', { name: 'Build artifacts' }), {
      key: 'ArrowDown',
    });
    fireEvent.keyDown(screen.getByRole('button', { name: 'Package caches' }), { key: 'ArrowUp' });
    expect(onSelect).not.toHaveBeenCalled();

    const artifacts = screen.getByRole('button', { name: 'Build artifacts' });
    expect(artifacts).toHaveFocus();
    fireEvent.keyDown(artifacts, { key: 'Enter' });
    expect(onSelect).toHaveBeenLastCalledWith('build-artifacts');

    fireEvent.keyDown(artifacts, { key: 'ArrowDown' });
    const caches = screen.getByRole('button', { name: 'Package caches' });
    fireEvent.keyDown(caches, { key: ' ' });
    expect(onSelect).toHaveBeenLastCalledWith('package-caches');
    expect(onSelect).toHaveBeenCalledTimes(2);
  });

  it('moves the tab stop to a new active entry', () => {
    const { rerender } = render(<Rail active="overview" onSelect={() => {}} />);
    const overview = screen.getByRole('button', { name: 'Overview' });
    overview.focus();
    fireEvent.keyDown(overview, { key: 'ArrowDown' });
    expectSingleTabStop('Build artifacts');

    rerender(<Rail active="containers" onSelect={() => {}} />);
    expectSingleTabStop('Containers');
    expect(screen.getByRole('button', { name: 'Containers' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    for (const entry of entries().filter((entry) => entry.tabIndex !== 0)) {
      expect(entry).not.toHaveAttribute('aria-current');
    }
  });
});

describe('Rail Settings entry', () => {
  it('sits outside the nav list and reports a click through onOpenSettings', () => {
    const onSelect = vi.fn();
    const onOpenSettings = vi.fn();
    render(<Rail active="overview" onSelect={onSelect} onOpenSettings={onOpenSettings} />);
    const settings = screen.getByRole('button', { name: 'Settings' });
    expect(settings).toHaveAttribute('type', 'button');
    expect(settings.closest('.rail__list')).toBeNull();
    expect(settings).not.toHaveAttribute('aria-current');

    fireEvent.click(settings);
    expect(onOpenSettings).toHaveBeenCalledTimes(1);
    expect(onSelect).not.toHaveBeenCalled();
  });

  it('draws its sliders icon as one decorative inline svg', () => {
    render(<Rail active="overview" onSelect={() => {}} />);
    const svgs = screen.getByRole('button', { name: 'Settings' }).querySelectorAll('svg');
    expect(svgs).toHaveLength(1);
    expect(svgs[0]).toHaveAttribute('aria-hidden', 'true');
  });

  it('is never reached by the arrow keys, Home or End', () => {
    render(<Rail active="overview" onSelect={() => {}} />);
    const settings = screen.getByRole('button', { name: 'Settings' });
    const history = screen.getByRole('button', { name: 'History' });
    history.focus();

    fireEvent.keyDown(history, { key: 'ArrowDown' });
    expect(screen.getByRole('button', { name: 'Overview' })).toHaveFocus();
    fireEvent.keyDown(screen.getByRole('button', { name: 'Overview' }), { key: 'ArrowUp' });
    expect(history).toHaveFocus();
    fireEvent.keyDown(history, { key: 'End' });
    expect(history).toHaveFocus();
    expect(settings).not.toHaveFocus();
  });

  it('is its own tab stop, and arrows on it do not move focus into the list', () => {
    const onSelect = vi.fn();
    render(<Rail active="overview" onSelect={onSelect} />);
    const settings = screen.getByRole('button', { name: 'Settings' });
    expect(settings.tabIndex).toBe(0);
    settings.focus();
    fireEvent.keyDown(settings, { key: 'ArrowUp' });
    fireEvent.keyDown(settings, { key: 'ArrowDown' });
    expect(settings).toHaveFocus();
    expect(onSelect).not.toHaveBeenCalled();
  });

  it('carries aria-current="page" when Settings is shown, and no list entry does', () => {
    render(<Rail active="settings" onSelect={() => {}} />);
    expect(screen.getByRole('button', { name: 'Settings' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    for (const { label } of NAV_ITEMS) {
      expect(screen.getByRole('button', { name: label })).not.toHaveAttribute('aria-current');
    }
  });

  it('keeps the list reachable with one tab stop while Settings is shown', () => {
    const { rerender } = render(<Rail active="snapshots" onSelect={() => {}} />);
    rerender(<Rail active="settings" onSelect={() => {}} />);
    const stops = NAV_ITEMS.map(({ label }) => screen.getByRole('button', { name: label })).filter(
      (entry) => entry.tabIndex === 0,
    );
    expect(stops).toHaveLength(1);
    expect(stops[0]).toHaveAccessibleName('Snapshots');
  });
});

describe('icons.tsx', () => {
  it('paints with currentColor only', () => {
    expect(iconsTsx).toContain('currentColor');
    const paints = iconsTsx.match(/\b(?:stroke|fill)="([^"]*)"/g) ?? [];
    expect(paints.length).toBeGreaterThan(0);
    for (const paint of paints) {
      expect(paint).toMatch(/="(?:currentColor|none)"$/);
    }
  });
});
