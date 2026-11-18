import { fireEvent, render, screen, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { type VolumeOption, VolumePicker } from './VolumePicker';

const OPTIONS: readonly VolumeOption[] = [
  {
    id: 'first',
    mountPoint: '/',
    fsType: 'btrfs',
    encrypted: true,
    used: '1.2 TB',
    free: '659 GB',
  },
  {
    id: 'second',
    mountPoint: '/data',
    fsType: 'ext4',
    encrypted: false,
    used: '310 GB',
    free: '690 GB',
  },
  {
    id: 'third',
    mountPoint: '/mnt/games',
    fsType: 'xfs',
    encrypted: true,
    used: '2.0 TB',
    free: '1.5 TB',
  },
];

function statusDot(container: HTMLElement): Element | null {
  return container.querySelector('.volume-picker__dot');
}

function picker(): HTMLElement {
  return screen.getByRole('button', { name: /^Volume\b/ });
}

function monoTexts(container: HTMLElement): (string | null)[] {
  return Array.from(container.querySelectorAll('.mono'), (el) => el.textContent);
}

/** The element that holds focus while the listbox is open and receives its keys. */
function activeTarget(): HTMLElement {
  return screen.getByRole('listbox');
}

function mountLabel(option: Element): string | null | undefined {
  return option.querySelector('.mono')?.textContent;
}

/** The mount label of the option the listbox's aria-activedescendant points at. */
function activeOption(): string | null | undefined {
  const listbox = screen.getByRole('listbox');
  expect(listbox).toHaveFocus();
  const id = listbox.getAttribute('aria-activedescendant');
  const option = id ? document.getElementById(id) : null;
  expect(option).not.toBeNull();
  expect(option).toHaveAttribute('role', 'option');
  return option ? mountLabel(option) : undefined;
}

function selectedOptions(): (string | null | undefined)[] {
  return within(screen.getByRole('listbox'))
    .getAllByRole('option', { selected: true })
    .map(mountLabel);
}

describe('VolumePicker', () => {
  it('renders a disabled Volume button reading "No Volume detected" when empty', () => {
    const { container } = render(<VolumePicker volumes={[]} />);
    expect(picker()).toHaveAttribute('type', 'button');
    expect(picker()).toBeDisabled();
    expect(picker()).toHaveTextContent('No Volume detected');
    expect(statusDot(container)).toBeNull();
  });

  it('treats an absent status as ready', () => {
    render(<VolumePicker volumes={[]} status="ready" />);
    expect(picker()).toHaveTextContent('No Volume detected');
  });

  it('shows the mount point and fs type of the shown option in a mono element', () => {
    const { container } = render(<VolumePicker volumes={OPTIONS} selectedId="second" />);
    expect(monoTexts(container)).toContain('/data · ext4');
    expect(picker()).not.toHaveTextContent('btrfs');
    expect(picker()).not.toHaveTextContent('No Volume detected');
    expect(statusDot(container)).not.toBeNull();
  });

  it('shows used and free space of the shown option in a mono element', () => {
    const { container } = render(<VolumePicker volumes={OPTIONS} selectedId="second" />);
    expect(monoTexts(container)).toContain('310 GB used · 690 GB free');
    expect(picker()).not.toHaveTextContent('659 GB');
  });

  it('shows a lock named "LUKS" only when the shown option is encrypted', () => {
    const { container, rerender } = render(<VolumePicker volumes={OPTIONS} selectedId="first" />);
    expect(picker()).toHaveAccessibleName(/\bLUKS\b/);
    expect(container.querySelector('.volume-picker__lock')).not.toBeNull();
    expect(container.querySelector('.volume-picker__lock svg')).toHaveAttribute(
      'aria-hidden',
      'true',
    );

    rerender(<VolumePicker volumes={OPTIONS} selectedId="second" />);
    expect(picker()).not.toHaveAccessibleName(/LUKS|encrypted/);
    expect(container.querySelector('.volume-picker__lock')).toBeNull();
  });

  it('falls back to the first option when selectedId is unknown or absent', () => {
    const { container, rerender } = render(<VolumePicker volumes={OPTIONS} selectedId="missing" />);
    expect(monoTexts(container)).toContain('/ · btrfs');

    rerender(<VolumePicker volumes={OPTIONS} />);
    expect(monoTexts(container)).toContain('/ · btrfs');
    expect(picker()).not.toHaveTextContent('/data');
  });

  it('is an enabled listbox button, closed, when given options', () => {
    render(<VolumePicker volumes={OPTIONS} selectedId="second" />);
    expect(picker()).toBeEnabled();
    expect(picker()).toHaveAttribute('aria-haspopup', 'listbox');
    expect(picker()).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it.each(['Enter', ' ', 'ArrowDown'])('opens the listbox on %j', (key) => {
    render(<VolumePicker volumes={OPTIONS} selectedId="second" />);
    fireEvent.keyDown(picker(), { key });
    expect(screen.getByRole('listbox')).toBeInTheDocument();
    expect(picker()).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getAllByRole('option')).toHaveLength(OPTIONS.length);
  });

  it('opens the listbox on click and closes it on a second click', () => {
    render(<VolumePicker volumes={OPTIONS} />);
    fireEvent.click(picker());
    expect(screen.getByRole('listbox')).toBeInTheDocument();
    fireEvent.blur(activeTarget(), { relatedTarget: picker() });
    fireEvent.click(picker());
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('stops the keys it handles from reaching an outer handler', () => {
    const outer = vi.fn();
    render(
      // biome-ignore lint/a11y/noStaticElementInteractions: a stand-in for the rail's own handler
      <div onKeyDown={outer}>
        <VolumePicker volumes={OPTIONS} />
      </div>,
    );
    fireEvent.keyDown(picker(), { key: 'ArrowDown' });
    for (const key of ['ArrowDown', 'ArrowUp', 'Home', 'End', 'Escape']) {
      fireEvent.keyDown(activeTarget(), { key });
    }
    expect(outer).not.toHaveBeenCalled();
  });

  it('shows every option with a mono mount point and fs type, and used/free', () => {
    render(<VolumePicker volumes={OPTIONS} />);
    fireEvent.keyDown(picker(), { key: 'ArrowDown' });
    const options = screen.getAllByRole('option');
    OPTIONS.forEach(({ mountPoint, fsType, used, free }, index) => {
      const monos = Array.from(options[index].querySelectorAll('.mono'), (el) => el.textContent);
      expect(monos).toEqual([`${mountPoint} · ${fsType}`, `${used} used · ${free} free`]);
    });
  });

  it('shows a lock named "LUKS" only on encrypted options', () => {
    render(<VolumePicker volumes={OPTIONS} />);
    fireEvent.keyDown(picker(), { key: 'ArrowDown' });
    const options = screen.getAllByRole('option');
    OPTIONS.forEach(({ encrypted }, index) => {
      const lock = options[index].querySelector('.volume-picker__lock');
      if (encrypted) {
        expect(lock).not.toBeNull();
        expect(options[index]).toHaveAccessibleName(/\bLUKS\b/);
      } else {
        expect(lock).toBeNull();
        expect(options[index]).not.toHaveAccessibleName(/LUKS/);
      }
    });
  });

  it('marks only the shown Volume as selected and starts on it', () => {
    render(<VolumePicker volumes={OPTIONS} selectedId="second" />);
    fireEvent.keyDown(picker(), { key: 'Enter' });
    expect(selectedOptions()).toEqual(['/data · ext4']);
    expect(activeOption()).toBe('/data · ext4');
  });

  it('moves the active option with ArrowDown and ArrowUp, wrapping at both ends', () => {
    render(<VolumePicker volumes={OPTIONS} />);
    fireEvent.keyDown(picker(), { key: 'ArrowDown' });
    expect(activeOption()).toBe('/ · btrfs');

    fireEvent.keyDown(activeTarget(), { key: 'ArrowUp' });
    expect(activeOption()).toBe('/mnt/games · xfs');
    fireEvent.keyDown(activeTarget(), { key: 'ArrowDown' });
    expect(activeOption()).toBe('/ · btrfs');
    fireEvent.keyDown(activeTarget(), { key: 'ArrowDown' });
    expect(activeOption()).toBe('/data · ext4');
    fireEvent.keyDown(activeTarget(), { key: 'ArrowUp' });
    expect(activeOption()).toBe('/ · btrfs');
  });

  it('jumps to the first and last option with Home and End', () => {
    render(<VolumePicker volumes={OPTIONS} selectedId="second" />);
    fireEvent.keyDown(picker(), { key: 'ArrowDown' });
    fireEvent.keyDown(activeTarget(), { key: 'End' });
    expect(activeOption()).toBe('/mnt/games · xfs');
    fireEvent.keyDown(activeTarget(), { key: 'Home' });
    expect(activeOption()).toBe('/ · btrfs');
  });

  it.each(['Enter', ' '])('selects the active option on %j and closes', (key) => {
    const onSelect = vi.fn();
    render(<VolumePicker volumes={OPTIONS} onSelect={onSelect} />);
    fireEvent.keyDown(picker(), { key: 'ArrowDown' });
    fireEvent.keyDown(activeTarget(), { key: 'End' });
    fireEvent.keyDown(activeTarget(), { key });
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(onSelect).toHaveBeenCalledWith('third');
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(picker()).toHaveAttribute('aria-expanded', 'false');
    expect(picker()).toHaveFocus();
  });

  it('closes on Escape without calling onSelect', () => {
    const onSelect = vi.fn();
    render(<VolumePicker volumes={OPTIONS} selectedId="first" onSelect={onSelect} />);
    fireEvent.keyDown(picker(), { key: 'ArrowDown' });
    fireEvent.keyDown(activeTarget(), { key: 'ArrowDown' });
    fireEvent.keyDown(activeTarget(), { key: 'Escape' });
    expect(onSelect).not.toHaveBeenCalled();
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(picker()).toHaveFocus();
    expect(monoTexts(document.body)).toContain('/ · btrfs');
  });

  it('selects a clicked option and closes', () => {
    const onSelect = vi.fn();
    render(<VolumePicker volumes={OPTIONS} onSelect={onSelect} />);
    fireEvent.click(picker());
    fireEvent.click(screen.getByRole('option', { name: /^\/data · ext4/ }));
    expect(onSelect).toHaveBeenCalledWith('second');
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('closes when focus leaves the listbox', () => {
    render(
      <>
        <VolumePicker volumes={OPTIONS} />
        <button type="button">Elsewhere</button>
      </>,
    );
    fireEvent.keyDown(picker(), { key: 'ArrowDown' });
    fireEvent.blur(activeTarget(), {
      relatedTarget: screen.getByRole('button', { name: 'Elsewhere' }),
    });
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it.each([
    ['empty', { volumes: [] }],
    ['loading', { volumes: OPTIONS, status: 'loading' as const }],
    ['error', { volumes: OPTIONS, status: 'error' as const }],
  ])('opens no listbox when %s', (_, props) => {
    render(<VolumePicker {...props} />);
    expect(picker()).toBeDisabled();
    expect(picker()).not.toHaveAttribute('aria-haspopup');
    expect(picker()).not.toHaveAttribute('aria-expanded');
    for (const key of ['Enter', ' ', 'ArrowDown']) {
      fireEvent.keyDown(picker(), { key });
    }
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('renders a disabled "Volume detection failed" state on error', () => {
    const { container } = render(<VolumePicker volumes={[]} status="error" />);
    expect(picker()).toBeDisabled();
    expect(picker()).toHaveAccessibleName('Volume Volume detection failed');
    expect(container.querySelector('.volume-picker__error')).toHaveTextContent(
      'Volume detection failed',
    );
    expect(picker()).not.toHaveTextContent('No Volume detected');
    expect(statusDot(container)).toBeNull();
  });

  it('shows the error state even when stale options are passed', () => {
    render(<VolumePicker volumes={OPTIONS} status="error" />);
    expect(picker()).toHaveTextContent('Volume detection failed');
    expect(picker()).not.toHaveTextContent('btrfs');
  });

  it('renders a disabled loading state while Volumes are detected', () => {
    const { container } = render(<VolumePicker volumes={[]} status="loading" />);
    expect(picker()).toBeDisabled();
    expect(picker()).toHaveAccessibleName('Volume Detecting Volumes…');
    expect(picker()).not.toHaveTextContent('No Volume detected');
    expect(statusDot(container)).toBeNull();
  });

  it('shows the error reason under the button and describes the button with it', () => {
    const reason = 'lsblk exited with status 1: lsblk: /dev/sdz: not a block device';
    const { container } = render(<VolumePicker volumes={[]} status="error" error={reason} />);
    const shown = screen.getByText(reason);
    expect(shown).toHaveAttribute('title', reason);
    expect(shown).toHaveClass('mono');
    expect(picker()).not.toContainElement(shown);
    expect(container.querySelector('.volume-picker-anchor')).toContainElement(shown);
    expect(picker()).toHaveAttribute('aria-describedby', shown.id);
    expect(picker()).toHaveAccessibleDescription(reason);
    expect(picker()).toHaveAccessibleName('Volume Volume detection failed');
  });

  it('offers a Retry button on error that calls onRetry', () => {
    const onRetry = vi.fn();
    render(<VolumePicker volumes={[]} status="error" error="boom" onRetry={onRetry} />);
    const retry = screen.getByRole('button', { name: 'Retry' });
    expect(retry).toHaveAttribute('type', 'button');
    expect(retry).toBeEnabled();
    fireEvent.click(retry);
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it('shows no reason line and no Retry without an error to show', () => {
    render(<VolumePicker volumes={[]} status="error" />);
    expect(picker()).not.toHaveAttribute('aria-describedby');
    expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull();
  });

  it.each([
    ['loading', { volumes: [], status: 'loading' as const }],
    ['ready', { volumes: OPTIONS, status: 'ready' as const }],
  ])('shows no reason line or Retry when %s', (_, props) => {
    const { container } = render(<VolumePicker {...props} error="stale" onRetry={() => {}} />);
    expect(screen.queryByText('stale')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull();
    expect(container.querySelector('.volume-picker__reason')).toBeNull();
    expect(picker()).not.toHaveAttribute('aria-describedby');
  });

  it('names itself from labelId plus the shown text, when empty', () => {
    render(
      <>
        <span id="volume-label">Volume</span>
        <VolumePicker volumes={[]} labelId="volume-label" />
      </>,
    );
    expect(picker()).toHaveAccessibleName('Volume No Volume detected');
    expect(picker().getAttribute('aria-labelledby')).toMatch(/^volume-label \S+$/);
    expect(picker()).not.toHaveAttribute('aria-label');
  });

  it('names itself from labelId plus the shown option', () => {
    render(
      <>
        <span id="volume-label">Volume</span>
        <VolumePicker volumes={OPTIONS} selectedId="second" labelId="volume-label" />
      </>,
    );
    expect(picker()).toHaveAccessibleName(/^Volume \/data · ext4\b/);
    expect(picker()).toHaveAccessibleName(/310 GB used · 690 GB free$/);
    expect(picker()).not.toHaveAccessibleName(/btrfs/);
  });

  it('names itself "Volume" plus the shown text without a labelId', () => {
    const { rerender } = render(<VolumePicker volumes={[]} />);
    expect(screen.getByRole('button')).toHaveAccessibleName('Volume No Volume detected');

    rerender(<VolumePicker volumes={OPTIONS} />);
    expect(screen.getByRole('button')).toHaveAccessibleName(
      'Volume / · btrfs LUKS 1.2 TB used · 659 GB free',
    );
    expect(screen.getByRole('button')).not.toHaveAttribute('aria-label');
  });
});
