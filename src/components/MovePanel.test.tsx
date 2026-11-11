import { invoke } from '@tauri-apps/api/core';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ScanItem } from '../lib/scan';
import type { MoveTarget } from '../lib/volumes';
import { getMoves, resetMoves } from '../state/moves';
import { MovePanel } from './MovePanel';

const SOURCE = '/home/ana/VMs/ubuntu-24.04.qcow2';

const item: ScanItem = {
  path: SOURCE,
  category: 'large-files',
  safety: 'your-call',
  clean: { kind: 'remove-tree', path: SOURCE },
  sizeBytes: 48_000_000_000,
  staleness: { kind: 'unknown' },
  orphaned: false,
  project: null,
  detector: 'vm-image',
  label: 'VM image',
  recurrenceTip: null,
  note: null,
  unavailable: null,
  preselected: false,
  protected: false,
  sizeComplete: true,
  command: `rm -rf --one-file-system -- ${SOURCE}`,
};

function target(mountPoint: string, fit: MoveTarget['fit'], fsType = 'ext4'): MoveTarget {
  return { uuid: `uuid-${mountPoint}`, mountPoint, fsType, availBytes: 812_000_000_000, fit };
}

const DATA = target('/mnt/data', { kind: 'fits', leftAfterBytes: 764_000_000_000 });
const T7 = target('/run/media/T7', { kind: 'short', shortBytes: 17_000_000_000 }, 'exfat');
const STICK = target('/run/media/STICK', { kind: 'too-large-for-fs' }, 'vfat');
const ARCHIVE = target('/mnt/archive', { kind: 'fits', leftAfterBytes: 300_000_000_000 });

function answerTargets(targets: MoveTarget[]) {
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === 'move_targets') return targets;
    throw new Error(`unexpected command ${cmd}`);
  });
}

async function renderPanel(targets: MoveTarget[]) {
  answerTargets(targets);
  const onDone = vi.fn();
  const onCancel = vi.fn();
  render(<MovePanel item={item} onDone={onDone} onCancel={onCancel} />);
  const group = await screen.findByRole('radiogroup', { name: 'Target Volume' });
  return { group, onDone, onCancel };
}

function radio(name: RegExp) {
  return screen.getByRole('radio', { name });
}

afterEach(() => {
  resetMoves();
  vi.mocked(invoke).mockReset();
});

describe('MovePanel', () => {
  it('asks move_targets for the Item and shows its path and size in mono', async () => {
    await renderPanel([DATA]);
    expect(invoke).toHaveBeenCalledWith('move_targets', { path: SOURCE });
    expect(screen.getByText(SOURCE)).toHaveClass('mono');
    expect(screen.getByText('48 GB')).toHaveClass('mono');
  });

  it('draws the targets as radios in a radiogroup, none checked at first', async () => {
    const { group } = await renderPanel([DATA, T7]);
    const radios = within(group).getAllByRole('radio');
    expect(radios).toHaveLength(2);
    for (const r of radios) expect(r).toHaveAttribute('aria-checked', 'false');
    expect(radio(/\/mnt\/data · ext4 · 812 GB free/)).toBeInTheDocument();
  });

  it('marks a target that fits with "Fits · N left after"', async () => {
    await renderPanel([DATA]);
    expect(radio(/mnt\/data/)).not.toHaveAttribute('aria-disabled');
    expect(screen.getByText('Fits · 764 GB left after')).toHaveClass('move-panel__fit--fits');
  });

  it('disables a target that is short and says by how much', async () => {
    await renderPanel([DATA, T7]);
    expect(radio(/T7/)).toHaveAttribute('aria-disabled', 'true');
    expect(screen.getByText("Doesn't fit · 17 GB short")).toHaveClass('move-panel__fit--short');
  });

  it('disables a vfat target the file is too large for', async () => {
    await renderPanel([STICK]);
    expect(radio(/STICK/)).toHaveAttribute('aria-disabled', 'true');
    expect(screen.getByText(/Doesn't fit · vfat holds no file over 4 GiB/)).toBeInTheDocument();
  });

  it('does not check a disabled target on click', async () => {
    await renderPanel([DATA, T7]);
    fireEvent.click(radio(/T7/));
    expect(radio(/T7/)).toHaveAttribute('aria-checked', 'false');
  });

  it('moves between targets with arrows, Home and End, skipping disabled ones', async () => {
    await renderPanel([DATA, T7, ARCHIVE, STICK]);
    const data = radio(/mnt\/data/);
    const archive = radio(/mnt\/archive/);
    // One tab stop: the first enabled target while none is checked.
    expect(data).toHaveAttribute('tabindex', '0');
    expect(radio(/T7/)).toHaveAttribute('tabindex', '-1');

    fireEvent.keyDown(data, { key: 'ArrowDown' });
    expect(archive).toHaveAttribute('aria-checked', 'true');
    expect(archive).toHaveFocus();
    expect(archive).toHaveAttribute('tabindex', '0');

    // Wraps past the disabled last target to the first.
    fireEvent.keyDown(archive, { key: 'ArrowDown' });
    expect(data).toHaveAttribute('aria-checked', 'true');
    expect(data).toHaveFocus();

    fireEvent.keyDown(data, { key: 'ArrowUp' });
    expect(archive).toHaveAttribute('aria-checked', 'true');

    fireEvent.keyDown(archive, { key: 'Home' });
    expect(data).toHaveAttribute('aria-checked', 'true');

    fireEvent.keyDown(data, { key: 'End' });
    expect(archive).toHaveAttribute('aria-checked', 'true');
    expect(archive).toHaveFocus();
    expect(radio(/STICK/)).toHaveAttribute('aria-checked', 'false');
  });

  it('checks the focused target on Space', async () => {
    await renderPanel([DATA]);
    fireEvent.keyDown(radio(/mnt\/data/), { key: ' ' });
    expect(radio(/mnt\/data/)).toHaveAttribute('aria-checked', 'true');
  });

  it('keeps Add move to plan disabled until a fitting target is checked, then queues it', async () => {
    const { onDone } = await renderPanel([DATA, T7]);
    const add = screen.getByRole('button', { name: 'Add move to plan' });
    expect(add).toBeDisabled();
    expect(screen.queryByRole('textbox', { name: 'Folder' })).not.toBeInTheDocument();

    fireEvent.click(radio(/T7/));
    expect(add).toBeDisabled();

    fireEvent.click(radio(/mnt\/data/));
    expect(radio(/mnt\/data/)).toHaveAttribute('aria-checked', 'true');
    expect(add).toBeEnabled();

    fireEvent.click(add);
    expect(getMoves()).toEqual([{ path: SOURCE, targetDir: '/mnt/data' }]);
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it('prefills Folder with the target mount point and queues the edited folder', async () => {
    await renderPanel([DATA, ARCHIVE]);
    fireEvent.click(radio(/mnt\/data/));
    const folder = screen.getByRole('textbox', { name: 'Folder' });
    expect(folder).toHaveValue('/mnt/data');

    fireEvent.change(folder, { target: { value: '/mnt/data/VMs/' } });
    fireEvent.click(screen.getByRole('button', { name: 'Add move to plan' }));
    expect(getMoves()).toEqual([{ path: SOURCE, targetDir: '/mnt/data/VMs' }]);
  });

  it('resets Folder when another target is checked', async () => {
    await renderPanel([DATA, ARCHIVE]);
    fireEvent.click(radio(/mnt\/data/));
    fireEvent.change(screen.getByRole('textbox', { name: 'Folder' }), {
      target: { value: '/mnt/data/VMs' },
    });
    fireEvent.click(radio(/mnt\/archive/));
    expect(screen.getByRole('textbox', { name: 'Folder' })).toHaveValue('/mnt/archive');
  });

  it('disables Add move to plan while Folder is empty', async () => {
    await renderPanel([DATA]);
    fireEvent.click(radio(/mnt\/data/));
    fireEvent.change(screen.getByRole('textbox', { name: 'Folder' }), { target: { value: '  ' } });
    expect(screen.getByRole('button', { name: 'Add move to plan' })).toBeDisabled();
  });

  it('shows the four exact command lines for the chosen folder', async () => {
    await renderPanel([DATA]);
    fireEvent.click(radio(/mnt\/data/));
    fireEvent.change(screen.getByRole('textbox', { name: 'Folder' }), {
      target: { value: '/mnt/data/VMs' },
    });
    const dst = '/mnt/data/VMs/ubuntu-24.04.qcow2';
    const lines = within(screen.getByRole('list', { name: 'Will run' }))
      .getAllByRole('listitem')
      .map((li) => li.textContent);
    expect(lines).toEqual([
      'cp --no-dereference --no-target-directory --no-clobber --sparse=auto ' +
        `--preserve=timestamps -- ${SOURCE} ${dst}`,
      `sync --data -- ${dst}`,
      `cmp --silent -- ${SOURCE} ${dst}`,
      `rm -- ${SOURCE}`,
    ]);
  });

  it('badges the panel Move, never as a Gate or admin', async () => {
    await renderPanel([DATA]);
    expect(screen.getByText('Move', { selector: '.move-panel__badge' })).toBeInTheDocument();
    expect(screen.queryByText(/gate|polkit|admin/i)).not.toBeInTheDocument();
  });

  it('says so when no Volume can take the file', async () => {
    answerTargets([]);
    render(<MovePanel item={item} onDone={vi.fn()} onCancel={vi.fn()} />);
    expect(await screen.findByText('No other Volume can take this file.')).toBeInTheDocument();
    expect(screen.queryByRole('radiogroup')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Add move to plan' })).toBeDisabled();
  });

  it('shows why the targets could not be listed', async () => {
    vi.mocked(invoke).mockRejectedValue('no Scan has run yet');
    render(<MovePanel item={item} onDone={vi.fn()} onCancel={vi.fn()} />);
    expect(await screen.findByRole('alert')).toHaveTextContent('no Scan has run yet');
  });

  it('calls onCancel on Cancel and queues nothing', async () => {
    const { onCancel, onDone } = await renderPanel([DATA]);
    fireEvent.click(radio(/mnt\/data/));
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(onDone).not.toHaveBeenCalled();
    expect(getMoves()).toEqual([]);
  });
});
