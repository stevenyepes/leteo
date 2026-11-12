import { invoke } from '@tauri-apps/api/core';
import { openUrl } from '@tauri-apps/plugin-opener';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import { getMoves, queueMove, resetMoves } from '../state/moves';
import { resetRun } from '../state/run';
import { loadCached, resetScan } from '../state/scan';
import { resetSelection } from '../state/selection';
import { LargeFiles } from './LargeFiles';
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

function scanItem(path: string, changes: Partial<ScanItem> = {}): ScanItem {
  return {
    path,
    category: 'large-files',
    safety: 'your-call',
    clean: { kind: 'remove-tree', path },
    sizeBytes: 2_000_000_000,
    staleness: { kind: 'unknown' },
    orphaned: false,
    project: null,
    detector: 'large-file',
    label: 'Large file',
    recurrenceTip: null,
    note: null,
    unavailable: null,
    preselected: false,
    protected: false,
    sizeComplete: true,
    command: `rm -rf --one-file-system -- ${path}`,
    ...changes,
  };
}

const ISO = '/home/u/isos/arch.iso';

const VM_IMAGES: readonly ScanItem[] = [
  scanItem('/home/u/vms/win11.qcow2', { detector: 'vm-image', label: 'VM image' }),
];

const MODELS: readonly ScanItem[] = [
  scanItem('/home/u/.cache/huggingface/hub/models--a--b', {
    detector: 'hugging-face',
    label: 'Hugging Face model',
  }),
  scanItem('/home/u/.ollama/models/blobs/sha256-1', { detector: 'ollama', label: 'Ollama model' }),
  scanItem('/var/lib/ollama/blobs/sha256-2', {
    detector: 'ollama-system',
    label: 'Ollama model',
  }),
  scanItem('/home/u/.lmstudio/models/c/d', { detector: 'lm-studio', label: 'LM Studio model' }),
];

const FILES: readonly ScanItem[] = [scanItem(ISO), scanItem('/home/u/Videos/film.mkv')];

const ALL: readonly ScanItem[] = [...VM_IMAGES, ...MODELS, ...FILES];

const DOTA = '/home/u/.local/share/Steam/steamapps/common/dota 2 beta';

// A Steam game as core serialises it: Leteo runs nothing, the user acts in Steam.
const GAME: ScanItem = scanItem(DOTA, {
  detector: 'steam-game',
  label: 'Steam game',
  safety: 'your-call',
  clean: {
    kind: 'in-steam',
    actions: [
      { label: 'Uninstall in Steam', url: 'steam://uninstall/570' },
      { label: 'Move in Steam', url: 'steam://open/storage' },
    ],
  },
  command: '',
  unavailable: 'Uninstall or move it in Steam.',
  game: { appid: 570, name: 'Dota 2', library: '/home/u/.local/share/Steam' },
});

const ACTIONS = GAME.clean.kind === 'in-steam' ? GAME.clean.actions : [];

function category(id: string, items: ScanItem[]): CategoryResult {
  return {
    id,
    category: 'large-files',
    label: id,
    items,
    readings: [],
    totalBytes: items.reduce((total, item) => total + item.sizeBytes, 0),
    error: null,
    denied: null,
  };
}

// One result per detector, as the Scan reports them.
function largeFiles(items: readonly ScanItem[]): CategoryResult[] {
  const byDetector = new Map<string, ScanItem[]>();
  for (const item of items) {
    byDetector.set(item.detector, [...(byDetector.get(item.detector) ?? []), item]);
  }
  return [...byDetector].map(([id, entries]) => category(id, entries));
}

const BUILD_OUTPUT: CategoryResult = {
  ...category('cargo-target', [
    scanItem('/home/u/code/a/target', {
      category: 'build-artifacts',
      safety: 'regenerates',
      detector: 'cargo-target',
      label: 'Rust build output',
    }),
  ]),
  category: 'build-artifacts',
};

function report(categories: CategoryResult[]): ScanReport {
  return {
    volume: {
      uuid: volume.id,
      fsType: 'ext4',
      encrypted: false,
      sizeBytes: 1_000_000_000_000,
      usedBytes: 600_000_000_000,
      availBytes: 300_000_000_000,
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

// Serves `scan` as the Volume's cached Scan and loads it, which seeds the selection;
// `steamInstalled`, when given, answers `steam_installed` in place of the default.
async function loadReport(scan: ScanReport, steamInstalled?: () => Promise<boolean>) {
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === 'load_cached_scan')
      return { report: scan, staleAfterSecs: 24 * HOUR_SECS, staleAfterDays: 14 };
    if (cmd === 'steam_installed' && steamInstalled) return steamInstalled();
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

function rowsUnder(section: string): HTMLElement[] {
  return within(screen.getByRole('list', { name: section })).getAllByRole('listitem');
}

function steamButtons(): HTMLElement[] {
  return within(row(DOTA)).getAllByRole('button', { name: / Dota 2 in Steam$/ });
}

// Waits until the screen has asked whether Steam is installed and taken the answer.
async function steamAsked() {
  await waitFor(() => expect(vi.mocked(invoke)).toHaveBeenCalledWith('steam_installed'));
  await act(async () => {});
}

describe('LargeFiles', () => {
  afterEach(() => {
    act(() => {
      resetScan();
      resetSelection();
      resetMoves();
      resetRun();
    });
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
    vi.mocked(openUrl).mockClear();
    navigate.mockClear();
  });

  it('shows the title of the rail entry', () => {
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    expect(
      screen.getByRole('heading', { level: 1, name: 'Large files & games' }),
    ).toBeInTheDocument();
  });

  it('groups VM images, AI models and the largest unclaimed files by Section', async () => {
    await loadReport(report(largeFiles(ALL)));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Section' }));
    expect(rowsUnder('VM images')).toEqual(VM_IMAGES.map((item) => row(item.path)));
    expect(rowsUnder('AI models')).toEqual(
      expect.arrayContaining(MODELS.map((item) => row(item.path))),
    );
    expect(rowsUnder('AI models')).toHaveLength(MODELS.length);
    expect(rowsUnder('Largest unclaimed files')).toEqual(
      expect.arrayContaining(FILES.map((item) => row(item.path))),
    );
    expect(rowsUnder('Largest unclaimed files')).toHaveLength(FILES.length);
    expect(screen.queryByRole('heading', { name: 'Other' })).not.toBeInTheDocument();
  });

  it('starts with no row ticked', async () => {
    await loadReport(report(largeFiles(ALL)));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    const table = screen.getByRole('region', { name: 'Large files & games' });
    const toggles = within(table).getAllByRole('button', { name: /^(Include|Exclude) / });
    expect(toggles).toHaveLength(ALL.length);
    for (const toggle of toggles) {
      expect(toggle).toHaveAttribute('aria-pressed', 'false');
      expect(toggle).not.toBeChecked();
    }
  });

  it('leaves every amber row unticked on Select all, and says so', async () => {
    await loadReport(report(largeFiles(ALL)));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    const selectAll = screen.getByRole('button', { name: 'Select all' });
    expect(selectAll).toHaveAccessibleDescription(/amber Items? left out — tick them one by one/);
    fireEvent.click(selectAll);
    for (const item of ALL) {
      expect(row(item.path)).toHaveClass('category-table__row--decision');
      expect(toggleOf(item.path)).toHaveAttribute('aria-pressed', 'false');
    }
  });

  it('shows the exact command of a large file verbatim', async () => {
    await loadReport(report(largeFiles(ALL)));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    expect(
      within(row(ISO)).getByText(`rm -rf --one-file-system -- ${ISO}`, { exact: true }),
    ).toBeInTheDocument();
  });

  it('offers Move… on VM image and unclaimed file rows, and none on AI model rows', async () => {
    await loadReport(report(largeFiles(ALL)));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    for (const item of [...VM_IMAGES, ...FILES]) {
      expect(
        within(row(item.path)).getByRole('button', { name: `Move ${item.path}` }),
      ).toHaveTextContent('Move…');
    }
    for (const item of MODELS) {
      expect(within(row(item.path)).queryByRole('button', { name: /^Move / })).toBeNull();
    }
    expect(screen.getAllByRole('button', { name: /^Move / })).toHaveLength(
      VM_IMAGES.length + FILES.length,
    );
  });

  it('opens the Move panel for the row on Move…, and queues nothing by itself', async () => {
    await loadReport(report(largeFiles(ALL)));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    expect(screen.queryByRole('region', { name: 'Move' })).toBeNull();
    const move = screen.getByRole('button', { name: `Move ${ISO}` });
    expect(move).toHaveAttribute('aria-expanded', 'false');
    fireEvent.click(move);
    const panel = screen.getByRole('region', { name: 'Move' });
    expect(within(panel).getByText(ISO)).toBeInTheDocument();
    expect(
      await within(panel).findByRole('radiogroup', { name: 'Target Volume' }),
    ).toBeInTheDocument();
    expect(vi.mocked(invoke)).toHaveBeenCalledWith('move_targets', { path: ISO });
    expect(move).toHaveAttribute('aria-expanded', 'true');
    for (const radio of within(panel).getAllByRole('radio')) {
      expect(radio).toHaveAttribute('aria-checked', 'false');
    }
    expect(getMoves()).toEqual([]);
  });

  it('closes the Move panel on Cancel without queueing a move', async () => {
    await loadReport(report(largeFiles(ALL)));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: `Move ${ISO}` }));
    const panel = screen.getByRole('region', { name: 'Move' });
    await within(panel).findByRole('radiogroup', { name: 'Target Volume' });
    fireEvent.click(within(panel).getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('region', { name: 'Move' })).toBeNull();
    expect(getMoves()).toEqual([]);
    expect(screen.getByRole('button', { name: `Move ${ISO}` })).toHaveFocus();
  });

  it('queues the move on Add move to plan, closes the panel and shows it on the row', async () => {
    await loadReport(report(largeFiles(ALL)));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: `Move ${ISO}` }));
    const panel = screen.getByRole('region', { name: 'Move' });
    fireEvent.click(await within(panel).findByRole('radio', { name: /^\/mnt\/archive/ }));
    fireEvent.click(within(panel).getByRole('button', { name: 'Add move to plan' }));
    expect(getMoves()).toEqual([{ path: ISO, targetDir: '/mnt/archive' }]);
    expect(screen.queryByRole('region', { name: 'Move' })).toBeNull();
    expect(within(row(ISO)).getByText('Queued to /mnt/archive')).toBeInTheDocument();
    expect(within(row(ISO)).queryByRole('button', { name: `Move ${ISO}` })).toBeNull();
  });

  it('cancels a queued move from its row', async () => {
    await loadReport(report(largeFiles(ALL)));
    act(() => queueMove(ISO, '/mnt/archive'));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    fireEvent.click(within(row(ISO)).getByRole('button', { name: `Cancel the move of ${ISO}` }));
    expect(getMoves()).toEqual([]);
    expect(within(row(ISO)).getByRole('button', { name: `Move ${ISO}` })).toHaveFocus();
  });

  it('offers no Move… on a row whose Item is unavailable or protected', async () => {
    const gone = scanItem('/home/u/isos/gone.iso', { unavailable: 'in use by qemu' });
    const kept = scanItem('/home/u/isos/kept.iso', { protected: true });
    await loadReport(report(largeFiles([...ALL, gone, kept])));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('button', { name: `Move ${gone.path}` })).toBeDisabled();
    expect(screen.getByRole('button', { name: `Move ${kept.path}` })).toBeDisabled();
  });

  it("lists a Steam game under Steam games, in core's order, with its toggle disabled", async () => {
    await loadReport(report(largeFiles([...ALL, GAME])));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Section' }));
    expect(screen.getByRole('heading', { name: 'Steam games' })).toBeInTheDocument();
    expect(rowsUnder('Steam games')).toEqual([row(DOTA)]);
    expect(steamButtons().map((button) => button.textContent)).toEqual(
      ACTIONS.map((action) => action.label),
    );
    expect(steamButtons().map((button) => button.getAttribute('aria-label'))).toEqual([
      'Uninstall Dota 2 in Steam',
      'Move Dota 2 in Steam',
    ]);
    for (const button of steamButtons()) expect(button).toHaveClass('button--secondary');
    expect(toggleOf(DOTA)).toBeDisabled();
  });

  it('opens exactly the URL core lists for each Steam button', async () => {
    await loadReport(report(largeFiles([GAME])));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    await steamAsked();
    const buttons = steamButtons();
    expect(buttons).toHaveLength(ACTIONS.length);
    for (const [i, action] of ACTIONS.entries()) {
      vi.mocked(openUrl).mockClear();
      await act(async () => fireEvent.click(buttons[i]));
      expect(vi.mocked(openUrl)).toHaveBeenCalledTimes(1);
      expect(vi.mocked(openUrl)).toHaveBeenCalledWith(action.url);
    }
    expect(within(row(DOTA)).queryByRole('alert')).toBeNull();
  });

  it('disables the Steam buttons with a cyan hint when Steam is not installed', async () => {
    await loadReport(report(largeFiles([GAME])), async () => false);
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    await waitFor(() => {
      for (const button of steamButtons()) expect(button).toBeDisabled();
    });
    const hint = within(row(DOTA)).getByText(/^Steam isn't installed\./);
    expect(hint).toHaveClass('large-files__steam-hint');
    for (const button of steamButtons()) {
      expect(button.getAttribute('aria-describedby')?.split(' ')).toContain(hint.id);
      expect(button).toHaveAccessibleDescription(hint.textContent ?? '');
      fireEvent.click(button);
    }
    await act(async () => {});
    expect(vi.mocked(openUrl)).not.toHaveBeenCalled();
  });

  it.each([
    ['is installed', async () => true],
    ['cannot be asked', async (): Promise<boolean> => Promise.reject(new Error('no answer'))],
  ])('keeps the Steam buttons enabled when Steam %s', async (_, answer) => {
    await loadReport(report(largeFiles([GAME])), answer);
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    await steamAsked();
    for (const button of steamButtons()) {
      expect(button).toBeEnabled();
      expect(button).not.toHaveAttribute('aria-describedby');
    }
    expect(within(row(DOTA)).queryByText(/Steam isn't installed/)).toBeNull();
  });

  it('shows an alert on the row when Steam cannot be opened', async () => {
    vi.mocked(openUrl).mockRejectedValueOnce(new Error('xdg-open failed'));
    await loadReport(report(largeFiles([GAME])));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    await steamAsked();
    await act(async () =>
      fireEvent.click(within(row(DOTA)).getByRole('button', { name: 'Move Dota 2 in Steam' })),
    );
    const alert = within(row(DOTA)).getByRole('alert');
    expect(alert).toHaveTextContent(/^Couldn't open Steam/);
    expect(alert).toHaveClass('large-files__steam-error');
  });

  it.each([
    ['null', { game: null }],
    ['missing', { game: undefined }],
  ])('offers no Steam buttons on a Steam game whose game is %s', async (_, changes) => {
    await loadReport(report(largeFiles([{ ...GAME, ...changes }])));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    await steamAsked();
    expect(within(row(DOTA)).queryAllByRole('button', { name: /in Steam$/ })).toEqual([]);
  });

  it('shows its own empty state for a Scan without large files', async () => {
    await loadReport(report([category('large-file', []), BUILD_OUTPUT]));
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('heading', { name: 'No large files found' })).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Large files & games' })).not.toBeInTheDocument();
  });

  it('shows the no-Scan hint without a Scan of this Volume', () => {
    render(<LargeFiles volume={volume} onNavigate={navigate} />);
    expect(screen.getByRole('heading', { name: 'No Scan yet' })).toBeInTheDocument();
    expect(
      screen.getByText(
        'Scan this Volume from the Overview to see its VM images, AI models and largest files.',
      ),
    ).toBeInTheDocument();
  });
});
