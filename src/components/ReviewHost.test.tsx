import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Plan } from '../lib/run';
import type { ScanItem, ScanReport } from '../lib/scan';
import { getQueuedMoves } from '../state/moveQueue';
import { queueMove, resetMoves } from '../state/moves';
import { beginRun, resetRun } from '../state/run';
import { loadCached, resetScan } from '../state/scan';
import { getSelection, resetSelection, setItemSelected } from '../state/selection';
import { Header } from './Header';
import { ReviewProvider, useReviewHost } from './ReviewHost';
import type { VolumeOption } from './VolumePicker';

const volume: VolumeOption = {
  id: 'volume-uuid',
  mountPoint: '/data',
  fsType: 'ext4',
  encrypted: false,
  used: '20 GB',
  free: '30 GB',
};
const defaultInvoke = vi.mocked(invoke).getMockImplementation();

function scanItem(path: string, sizeBytes: number): ScanItem {
  return {
    path,
    category: 'build-artifacts',
    safety: 'regenerates',
    clean: { kind: 'remove-tree', path },
    sizeBytes,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'cargo-target',
    label: path,
    recurrenceTip: null,
    note: null,
    unavailable: null,
    preselected: false,
    protected: false,
    sizeComplete: true,
    command: `rm -- ${path}`,
  };
}

const first = scanItem('/data/a', 1_000_000);
const second = scanItem('/data/b', 2_000_000);
const big = scanItem('/data/vm.qcow2', 5_000_000);
const report: ScanReport = {
  volume: {
    uuid: volume.id,
    fsType: 'ext4',
    encrypted: false,
    sizeBytes: 100_000_000,
    usedBytes: 50_000_000,
    availBytes: 50_000_000,
    mounts: [{ target: '/data', fsroot: '/', subvolume: null, options: ['rw'] }],
    containsHome: false,
  },
  categories: [
    {
      id: 'cargo-target',
      category: 'build-artifacts',
      label: 'Cargo target',
      items: [first, second, big],
      readings: [],
      totalBytes: 8_000_000,
      error: null,
      denied: null,
    },
  ],
  denied: [],
  unclaimedBytes: 0,
  durationMs: 1,
  scannedAt: Math.floor(Date.now() / 1000),
  snapperConfigured: false,
  pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
};

function step(id: number, path: string, sizeBytes: number): Plan['steps'][number] {
  return {
    id,
    title: path,
    category: 'build-artifacts',
    itemIds: [id],
    itemPaths: [path],
    display: `rm -- ${path}`,
    kind: { kind: 'user-command', argv: ['rm', '--', path] },
    needsRoot: false,
    expectedBytes: sizeBytes,
    dependsOn: [],
  };
}

// Serves the report and a Plan of whatever is selected, so a rebuild drops what was left out.
async function loadReport() {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'load_cached_scan') return { report, staleAfterSecs: 86_400, staleAfterDays: 14 };
    if (cmd === 'build_plan') {
      const { selection, moves } = args as { selection: string[]; moves: { path: string }[] };
      const steps = [
        ...selection.map((path, index) => step(index + 1, path, 1)),
        ...moves.map((move, index) => ({
          ...step(selection.length + index + 1, move.path, 1),
          kind: { kind: 'move' as const, source: move.path, destination: '/mnt/x', argvs: [] },
        })),
      ];
      return { steps, fingerprint: `${steps.length}`.padEnd(16, '0') };
    }
    if (cmd === 'start_run') return new Promise(() => {});
    return defaultInvoke?.(cmd, args);
  });
  await act(async () => loadCached(volume.id));
  act(() => resetSelection());
}

function Screen({ title = 'Large files & games' }: { title?: string }) {
  const host = useReviewHost();
  return (
    <>
      <Header title={title} />
      <button type="button" onClick={() => host.openPaths(['/data/b'])}>
        Retry
      </button>
    </>
  );
}

function renderHost(props: { volume?: VolumeOption; onStartRun?: () => void } = { volume }) {
  const onOpenChange = vi.fn();
  const view = render(
    <ReviewProvider volume={props.volume} onStartRun={props.onStartRun} onOpenChange={onOpenChange}>
      <Screen />
    </ReviewProvider>,
  );
  return { ...view, onOpenChange };
}

describe('ReviewProvider and the Plan tray', () => {
  afterEach(() => {
    vi.mocked(invoke).mockImplementation(defaultInvoke ?? vi.fn());
    vi.mocked(invoke).mockClear();
    act(() => {
      resetRun();
      resetScan();
      resetSelection();
      resetMoves();
    });
  });

  it('shows the Plan, moves included, in every header it is under', async () => {
    await loadReport();
    act(() => {
      setItemSelected(first, true);
      queueMove(big.path, '/mnt/archive');
    });
    renderHost();
    const tray = screen.getByRole('banner');
    expect(tray).toHaveTextContent('Plan2 Items · 6.0 MB');
    expect(within(tray).getByText('2 Items · 6.0 MB')).toHaveClass('mono');
    expect(within(tray).getByRole('button', { name: 'Review plan' })).toBeEnabled();
  });

  it('disables Review plan with a reason when nothing is selected', async () => {
    await loadReport();
    renderHost();
    const button = screen.getByRole('button', { name: 'Review plan' });
    expect(button).toHaveAttribute('aria-disabled', 'true');
    expect(button).toHaveAccessibleDescription(
      'Nothing is selected yet. Scan a Volume and choose Items to build a Plan.',
    );
    expect(screen.getByRole('banner')).toHaveTextContent('Plan0 Items · 0 B');
  });

  it('disables Review plan while a Run is running', async () => {
    await loadReport();
    act(() => setItemSelected(first, true));
    act(() => beginRun([first.path], [], { steps: [], fingerprint: '0'.repeat(16) }));
    renderHost();
    expect(screen.getByRole('button', { name: 'Review plan' })).toHaveAccessibleDescription(
      'A Run is already running.',
    );
  });

  it('opens the review sheet over the screen, and makes the screen inert under it', async () => {
    await loadReport();
    act(() => {
      setItemSelected(first, true);
      queueMove(big.path, '/mnt/archive');
    });
    const { container, onOpenChange } = renderHost();
    fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
    const dialog = await screen.findByRole('dialog', { name: /2 Steps on \/data/ });
    expect(invoke).toHaveBeenCalledWith('build_plan', {
      selection: [first.path],
      moves: [{ path: big.path, targetDir: '/mnt/archive' }],
    });
    expect(onOpenChange).toHaveBeenCalledExactlyOnceWith(true);
    expect(container.querySelector('.review-host')).toHaveAttribute('inert');
    expect(screen.getByRole('button', { name: 'Review plan', hidden: true })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
    fireEvent.keyDown(dialog, { key: 'Escape' });
    expect(onOpenChange).toHaveBeenLastCalledWith(false);
    expect(container.querySelector('.review-host')).not.toHaveAttribute('inert');
  });

  it('returns focus to the control that opened the sheet, else to the tray', async () => {
    await loadReport();
    act(() => setItemSelected(first, true));
    renderHost();
    const retry = screen.getByRole('button', { name: 'Retry' });
    act(() => retry.focus());
    fireEvent.click(retry);
    expect(invoke).toHaveBeenCalledWith('build_plan', { selection: ['/data/b'], moves: [] });
    fireEvent.keyDown(await screen.findByRole('dialog'), { key: 'Escape' });
    expect(document.activeElement).toBe(retry);

    act(() => (document.activeElement as HTMLElement).blur());
    fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
    fireEvent.keyDown(await screen.findByRole('dialog'), { key: 'Escape' });
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Review plan' }));
  });

  it('carries a Step left out in the sheet into the selection and the moves', async () => {
    await loadReport();
    act(() => {
      setItemSelected(first, true);
      setItemSelected(second, true);
      queueMove(big.path, '/mnt/archive');
    });
    renderHost();
    fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(screen.getByRole('button', { name: `Leave out Step 1: ${first.path}` }));
    expect([...getSelection()]).toEqual([second.path]);
    await screen.findByRole('dialog', { name: /2 Steps on \/data/ });
    fireEvent.click(screen.getByRole('button', { name: `Leave out Step 2: ${big.path}` }));
    expect(getQueuedMoves().size).toBe(0);
    expect(document.querySelector('.plan-tray')).toHaveTextContent('Plan1 Item · 2.0 MB');
  });

  it('starts the Run with the reviewed selection and moves, then closes', async () => {
    await loadReport();
    act(() => {
      setItemSelected(first, true);
      queueMove(big.path, '/mnt/archive');
    });
    const onStartRun = vi.fn();
    renderHost({ volume, onStartRun });
    fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
    await screen.findByRole('list', { name: 'Steps, in Run order' });
    fireEvent.click(screen.getByRole('button', { name: 'Start run' }));
    expect(invoke).toHaveBeenCalledWith(
      'start_run',
      expect.objectContaining({
        selection: [first.path],
        moves: [{ path: big.path, targetDir: '/mnt/archive' }],
      }),
    );
    expect(onStartRun).toHaveBeenCalledOnce();
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('closes the review when the shown Volume changes', async () => {
    await loadReport();
    act(() => setItemSelected(first, true));
    const { rerender, onOpenChange } = renderHost();
    fireEvent.click(screen.getByRole('button', { name: 'Review plan' }));
    await screen.findByRole('dialog');
    rerender(
      <ReviewProvider volume={{ ...volume, id: 'other' }} onOpenChange={onOpenChange}>
        <Screen />
      </ReviewProvider>,
    );
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(onOpenChange).toHaveBeenLastCalledWith(false);
  });

  it('shows no Plan tray on a screen rendered with no host', () => {
    render(<Header title="Alone" />);
    expect(screen.queryByRole('button', { name: 'Review plan' })).toBeNull();
    expect(screen.queryByText('Plan')).toBeNull();
  });
});
