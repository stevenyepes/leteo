import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ScanItem, ScanReport } from '../lib/scan';
import type { Settings as SettingsData } from '../lib/settings';
import { getScan, loadCached, resetScan } from '../state/scan';
import {
  getProtectedPaths,
  getSelection,
  resetSelection,
  setProtectedPaths,
} from '../state/selection';
import { getSettingsState, resetSettings } from '../state/settings';
import { Settings } from './Settings';
import settingsTsx from './Settings.tsx?raw';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();

function settings(
  protectedPaths: string[],
  excludedPaths: string[] = [],
  agentCheckoutRoots: string[] = [],
  ignoredVolumes: string[] = [],
  disabledDetectors: string[] = [],
): SettingsData {
  return {
    staleAfterDays: 14,
    agentCheckoutRoots,
    scanStaleAfterHours: 24,
    protectedPaths,
    excludedPaths,
    ignoredVolumes,
    disabledDetectors,
  };
}

const DEFAULT_ROOT = '~/Projects/Agentic/projects/*/repos/*';

/*
 * A settings store behind the protected path, excluded path and agent checkout root
 * commands, the excluded list starting as `excluded`, the roots as `roots` and the
 * ignored Volumes as `ignored` and the disabled detectors as `disabled`. An add or a
 * Volume or detector toggle rejects with `addError` when it is set, the way the
 * backend rejects a path that does not exist; a remove rejects with `removeError` when
 * it is set, and a path that is not listed, as the backend does. When `hold` is set,
 * add and remove
 * wait for it before answering, so a test can act while a request is in flight.
 * `holdLoad` does the same for `get_settings`, which answers with the list it read
 * before waiting, or rejects with `loadError`.
 */
function mockSettings(
  initial: string[],
  {
    addError,
    disabled = [],
    excluded = [],
    hold,
    holdLoad,
    ignored = [],
    loadError,
    removeError,
    roots = [],
  }: {
    addError?: string;
    disabled?: string[];
    excluded?: string[];
    hold?: Promise<void>;
    holdLoad?: Promise<void>;
    ignored?: string[];
    loadError?: string;
    removeError?: string;
    roots?: string[];
  } = {},
) {
  let paths = [...initial];
  let excludedPaths = [...excluded];
  let agentRoots = [...roots];
  let ignoredVolumes = [...ignored];
  let disabledDetectors = [...disabled];
  let staleAfterDays = 14;
  let scanStaleAfterHours = 24;
  const current = () => ({
    ...settings(paths, excludedPaths, agentRoots, ignoredVolumes, disabledDetectors),
    staleAfterDays,
    scanStaleAfterHours,
  });
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    const path =
      typeof args === 'object' && args !== null && 'path' in args ? String(args.path) : '';
    const root =
      typeof args === 'object' && args !== null && 'root' in args ? String(args.root) : '';
    switch (cmd) {
      case 'get_settings': {
        const read = {
          ...settings(
            [...paths],
            [...excludedPaths],
            [...agentRoots],
            [...ignoredVolumes],
            [...disabledDetectors],
          ),
          staleAfterDays,
          scanStaleAfterHours,
        };
        await holdLoad;
        if (loadError) throw loadError;
        return read;
      }
      case 'add_protected_path':
        await hold;
        if (addError) throw addError;
        paths = [...paths, path];
        return current();
      case 'remove_protected_path':
        await hold;
        if (removeError) throw removeError;
        if (!paths.includes(path)) throw `${path} is not a protected path`;
        paths = paths.filter((p) => p !== path);
        return current();
      case 'add_excluded_path':
        await hold;
        if (addError) throw addError;
        excludedPaths = [...excludedPaths, path];
        return current();
      case 'remove_excluded_path':
        await hold;
        if (removeError) throw removeError;
        if (!excludedPaths.includes(path)) throw `${path} is not an excluded path`;
        excludedPaths = excludedPaths.filter((p) => p !== path);
        return current();
      case 'add_agent_checkout_root':
        await hold;
        if (addError) throw addError;
        agentRoots = [...agentRoots, root];
        return current();
      case 'remove_agent_checkout_root':
        await hold;
        if (removeError) throw removeError;
        if (!agentRoots.includes(root)) throw `${root} is not listed`;
        agentRoots = agentRoots.filter((r) => r !== root);
        return current();
      case 'set_volume_ignored': {
        await hold;
        if (addError) throw addError;
        const { uuid, ignored: on } = args as { uuid: string; ignored: boolean };
        ignoredVolumes = ignoredVolumes.filter((u) => u !== uuid);
        if (on) ignoredVolumes = [...ignoredVolumes, uuid];
        return current();
      }
      case 'set_detector_enabled': {
        await hold;
        if (addError) throw addError;
        const { id, enabled } = args as { id: string; enabled: boolean };
        disabledDetectors = disabledDetectors.filter((d) => d !== id);
        if (!enabled) disabledDetectors = [...disabledDetectors, id];
        return current();
      }
      case 'set_stale_after_days':
        await hold;
        if (addError) throw addError;
        staleAfterDays = (args as { days: number }).days;
        return current();
      case 'set_scan_stale_after_hours':
        await hold;
        if (addError) throw addError;
        scanStaleAfterHours = (args as { hours: number }).hours;
        return current();
      default:
        return defaultInvoke?.(cmd, args);
    }
  });
}

/* A promise the test resolves by hand, to keep a request in flight. */
function deferred() {
  let release = () => {};
  const promise = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { promise, release };
}

function calls(command: string) {
  return vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === command);
}

function panel() {
  return screen.getByRole('region', { name: 'Protected paths' });
}

function input() {
  return screen.getByRole('textbox', { name: 'Add a protected path' });
}

function excludedPanel() {
  return screen.getByRole('region', { name: 'Excluded paths' });
}

function excludedInput() {
  return screen.getByRole('textbox', { name: 'Add an excluded path' });
}

function excludedAddButton() {
  return within(excludedPanel()).getByRole('button', { name: 'Add' });
}

function rootsPanel() {
  return screen.getByRole('region', { name: 'Agent checkout roots' });
}

function rootsInput() {
  return screen.getByRole('textbox', { name: 'Add an Agent checkout root' });
}

function rootsAddButton() {
  return within(rootsPanel()).getByRole('button', { name: 'Add' });
}

function volumesPanel() {
  return screen.getByRole('region', { name: 'Volumes to ignore' });
}

function detectorsPanel() {
  return screen.getByRole('region', { name: 'Detectors' });
}

// The two detectors the shared `list_detectors` mock returns, in its order.
const DETECTOR_IDS = ['npm-cache', 'trash'];

// The two Volumes the shared `list_volumes` mock returns, the vfat one first.
const BOOT_UUID = '1A2B-3C4D';
const ROOT_UUID = '8c5e2f41-9a7b-4d3c-b1e0-6f2a3d4c5b6a';

const DAY_SECS = 86_400;
const SCANNED_AT = 1_700_000_000;

/* An emerald Item last used 10 days before SCANNED_AT: pre-selected under 7 days, not 14. */
const aged: ScanItem = {
  path: '/home/u/q/target',
  category: 'build-artifacts',
  safety: 'regenerates',
  clean: { kind: 'remove-tree', path: '/home/u/q/target' },
  sizeBytes: 2048,
  staleness: { kind: 'explicit', at: SCANNED_AT - 10 * DAY_SECS },
  orphaned: false,
  project: null,
  detector: 'cargo-target',
  label: 'Cargo target',
  recurrenceTip: null,
  note: null,
  unavailable: null,
  preselected: false,
  protected: false,
  sizeComplete: true,
  command: 'rm -rf --one-file-system -- /home/u/q/target',
};

const heldReport: ScanReport = {
  volume: {
    uuid: ROOT_UUID,
    fsType: 'btrfs',
    encrypted: false,
    sizeBytes: 500_000_000_000,
    usedBytes: 200_000_000_000,
    availBytes: 275_000_000_000,
    mounts: [{ target: '/', fsroot: '/', subvolume: null, options: ['rw'] }],
    containsHome: true,
  },
  categories: [
    {
      id: 'cargo-target',
      category: 'build-artifacts',
      label: 'Cargo target',
      items: [aged],
      readings: [],
      totalBytes: 2048,
      error: null,
      denied: null,
    },
  ],
  denied: [],
  unclaimedBytes: 0,
  durationMs: 1,
  scannedAt: SCANNED_AT,
  snapperConfigured: false,
  pins: { pinned: {}, unknown: {}, unknownAnyTool: [] },
};

/* Holds `heldReport` in the scan store through a cached load, judged under 14 days. */
async function holdReport() {
  const fallback = vi.mocked(invoke).getMockImplementation();
  vi.mocked(invoke).mockImplementation(async (cmd, args) =>
    cmd === 'load_cached_scan'
      ? { report: heldReport, staleAfterSecs: 24 * 3600, staleAfterDays: 14 }
      : fallback?.(cmd, args),
  );
  loadCached(ROOT_UUID);
  await waitFor(() => expect(getScan().report).not.toBeNull());
}

function heldPreselected(): boolean | undefined {
  return getScan().report?.categories[0]?.items[0]?.preselected;
}

function scanPanel() {
  return screen.getByRole('region', { name: 'Scan' });
}

const UNLOCK_NOTE = 'Items under a removed path stay locked until the next Scan.';

function addButton() {
  return within(panel()).getByRole('button', { name: 'Add' });
}

async function listedPaths(region = panel()): Promise<string[]> {
  const list = await within(region).findByRole('list');
  return within(list)
    .queryAllByRole('listitem')
    .map((item) => item.querySelector('code')?.textContent ?? '');
}

describe('Settings', () => {
  afterEach(() => {
    act(() => resetScan());
    resetSelection();
    resetSettings();
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
  });

  it('lists the protected paths loaded on mount', async () => {
    mockSettings(['/home/u/work', '/srv/backups']);
    render(<Settings />);

    expect(screen.getByRole('heading', { level: 1, name: 'Settings' })).toBeInTheDocument();
    expect(
      within(panel()).getByRole('heading', { level: 2, name: 'Protected paths' }),
    ).toBeInTheDocument();
    expect(
      within(panel()).getByText('Never deleted, whatever a detector finds inside.'),
    ).toBeInTheDocument();
    await waitFor(async () =>
      expect(await listedPaths()).toEqual(['/home/u/work', '/srv/backups']),
    );
    expect(calls('get_settings')).toHaveLength(1);
    expect(screen.getByText('/home/u/work').tagName).toBe('CODE');
    expect(screen.getByRole('button', { name: 'Remove /home/u/work' })).toBeInTheDocument();
  });

  it('shows a load error on the message line', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'get_settings') throw 'cannot read settings.json: unexpected end of input';
      return defaultInvoke?.(cmd, args);
    });
    render(<Settings />);

    const message = await screen.findByText('Cannot read settings.json: unexpected end of input');
    expect(input()).toHaveAttribute('aria-describedby', message.id);
  });

  it('adds a valid absolute path through add_protected_path and lists it', async () => {
    mockSettings(['/home/u/work']);
    render(<Settings />);
    await screen.findByText('/home/u/work');

    fireEvent.change(input(), { target: { value: '/home/u/notes' } });
    expect(input()).toHaveAttribute('aria-invalid', 'false');
    expect(addButton()).toBeEnabled();
    fireEvent.click(addButton());

    await waitFor(async () =>
      expect(await listedPaths()).toEqual(['/home/u/work', '/home/u/notes']),
    );
    expect(calls('add_protected_path')).toEqual([
      ['add_protected_path', { path: '/home/u/notes' }],
    ]);
    expect(input()).toHaveValue('');
  });

  it('applies the loaded, added and removed lists to the selection store', async () => {
    mockSettings(['/home/u/work']);
    render(<Settings />);
    await waitFor(() => expect(getProtectedPaths()).toEqual(['/home/u/work']));

    fireEvent.change(input(), { target: { value: '/home/u/notes' } });
    fireEvent.click(addButton());
    await waitFor(() => expect(getProtectedPaths()).toEqual(['/home/u/work', '/home/u/notes']));

    fireEvent.click(screen.getByRole('button', { name: 'Remove /home/u/work' }));
    await waitFor(() => expect(getProtectedPaths()).toEqual(['/home/u/notes']));
  });

  it('refuses a relative path before calling the backend', async () => {
    mockSettings([]);
    render(<Settings />);
    await waitFor(() => expect(calls('get_settings')).toHaveLength(1));

    fireEvent.change(input(), { target: { value: 'work/x' } });

    const message = screen.getByText('Type an absolute path');
    expect(input()).toHaveAttribute('aria-invalid', 'true');
    expect(input()).toHaveAttribute('aria-describedby', message.id);
    expect(addButton()).toBeDisabled();
    fireEvent.submit(input());
    expect(calls('add_protected_path')).toHaveLength(0);
  });

  it('disables Add while the input is empty, without an error', async () => {
    mockSettings([]);
    render(<Settings />);
    await waitFor(() => expect(calls('get_settings')).toHaveLength(1));

    expect(addButton()).toBeDisabled();
    expect(input()).toHaveAttribute('aria-invalid', 'false');
    expect(screen.queryByText('Type a path')).not.toBeInTheDocument();
  });

  it('shows the backend rejection and leaves the list unchanged', async () => {
    mockSettings(['/home/u/work'], { addError: '/home/u/missing does not exist' });
    render(<Settings />);
    await screen.findByText('/home/u/work');

    fireEvent.change(input(), { target: { value: '/home/u/missing' } });
    fireEvent.click(addButton());

    expect(await screen.findByText('/home/u/missing does not exist')).toBeInTheDocument();
    expect(input()).toHaveAttribute('aria-invalid', 'true');
    expect(input()).toHaveValue('/home/u/missing');
    expect(await listedPaths()).toEqual(['/home/u/work']);
  });

  it('removes a path through remove_protected_path', async () => {
    mockSettings(['/home/u/work', '/srv/backups']);
    render(<Settings />);

    fireEvent.click(await screen.findByRole('button', { name: 'Remove /home/u/work' }));

    await waitFor(() => expect(screen.queryByText('/home/u/work')).not.toBeInTheDocument());
    expect(calls('remove_protected_path')).toEqual([
      ['remove_protected_path', { path: '/home/u/work' }],
    ]);
    expect(await listedPaths()).toEqual(['/srv/backups']);
  });

  it('says a removed path unlocks its Items at the next Scan, only after a remove', async () => {
    mockSettings(['/home/u/work', '/srv/backups']);
    render(<Settings />);
    await screen.findByText('/home/u/work');
    expect(screen.queryByText(UNLOCK_NOTE)).not.toBeInTheDocument();

    fireEvent.change(input(), { target: { value: '/home/u/notes' } });
    fireEvent.click(addButton());
    await waitFor(async () =>
      expect(await listedPaths()).toEqual(['/home/u/work', '/srv/backups', '/home/u/notes']),
    );
    expect(screen.queryByText(UNLOCK_NOTE)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Remove /home/u/work' }));

    expect(await within(panel()).findByRole('status')).toHaveTextContent(UNLOCK_NOTE);
    expect(input()).toHaveAttribute('aria-invalid', 'false');
  });

  it('keeps the note away from a failed remove, which shows its ruby message', async () => {
    mockSettings(['/home/u/work'], { removeError: 'cannot write settings.json' });
    render(<Settings />);

    fireEvent.click(await screen.findByRole('button', { name: 'Remove /home/u/work' }));

    expect(await screen.findByText('Cannot write settings.json')).toBeInTheDocument();
    expect(screen.queryByText(UNLOCK_NOTE)).not.toBeInTheDocument();
    expect(await listedPaths()).toEqual(['/home/u/work']);
  });

  it('shows a backend rejection in sentence case, leaving a leading path as it is', async () => {
    mockSettings([], { addError: 'type an absolute path' });
    render(<Settings />);
    await waitFor(() => expect(calls('get_settings')).toHaveLength(1));

    fireEvent.change(input(), { target: { value: '/home/u/x' } });
    fireEvent.click(addButton());

    expect(await screen.findByText('Type an absolute path')).toBeInTheDocument();
    expect(screen.queryByText('type an absolute path')).not.toBeInTheDocument();
  });

  it('sends one remove for a double click, without a spurious rejection', async () => {
    const { promise, release } = deferred();
    mockSettings(['/home/u/work', '/srv/backups'], { hold: promise });
    render(<Settings />);

    const remove = await screen.findByRole('button', { name: 'Remove /home/u/work' });
    fireEvent.click(remove);
    fireEvent.click(remove);
    expect(remove).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Remove /srv/backups' })).toBeDisabled();
    release();

    await waitFor(async () => expect(await listedPaths()).toEqual(['/srv/backups']));
    expect(calls('remove_protected_path')).toHaveLength(1);
    expect(screen.queryByText(/is not a protected path/)).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Remove /srv/backups' })).toBeEnabled();
  });

  it('disables every Remove button while an add is in flight', async () => {
    const { promise, release } = deferred();
    mockSettings(['/home/u/work', '/srv/backups'], { hold: promise });
    render(<Settings />);
    await screen.findByText('/home/u/work');

    fireEvent.change(input(), { target: { value: '/home/u/notes' } });
    fireEvent.click(addButton());

    for (const path of ['/home/u/work', '/srv/backups']) {
      expect(screen.getByRole('button', { name: `Remove ${path}` })).toBeDisabled();
    }
    fireEvent.click(screen.getByRole('button', { name: 'Remove /home/u/work' }));
    release();

    await waitFor(async () =>
      expect(await listedPaths()).toEqual(['/home/u/work', '/srv/backups', '/home/u/notes']),
    );
    expect(calls('remove_protected_path')).toHaveLength(0);
    expect(screen.getByRole('button', { name: 'Remove /home/u/work' })).toBeEnabled();
  });

  it('keeps an add that lands before the mount load answers', async () => {
    const { promise, release } = deferred();
    mockSettings(['/home/u/work'], { holdLoad: promise });
    render(<Settings />);

    fireEvent.change(input(), { target: { value: '/home/u/notes' } });
    fireEvent.click(addButton());
    await waitFor(() => expect(getProtectedPaths()).toEqual(['/home/u/work', '/home/u/notes']));
    release();
    await act(() => promise);

    expect(await listedPaths()).toEqual(['/home/u/work', '/home/u/notes']);
    expect(getProtectedPaths()).toEqual(['/home/u/work', '/home/u/notes']);
  });

  it('shows a list applied elsewhere while its own load is in flight', async () => {
    const { promise, release } = deferred();
    mockSettings(['/home/u/work'], { holdLoad: promise });
    render(<Settings />);

    // The Overview's own fetch answering first, with the list as it is now.
    act(() => setProtectedPaths(['/home/u/work', '/srv/backups']));
    release();
    await act(() => promise);

    expect(await listedPaths()).toEqual(['/home/u/work', '/srv/backups']);
    expect(getProtectedPaths()).toEqual(['/home/u/work', '/srv/backups']);
  });

  it('hides a mount load failure that lands after an add', async () => {
    const { promise, release } = deferred();
    mockSettings([], { holdLoad: promise, loadError: 'cannot read settings.json' });
    render(<Settings />);

    fireEvent.change(input(), { target: { value: '/home/u/notes' } });
    fireEvent.click(addButton());
    await waitFor(async () => expect(await listedPaths()).toEqual(['/home/u/notes']));
    release();
    await act(() => promise);

    expect(screen.queryByText('Cannot read settings.json')).not.toBeInTheDocument();
    expect(input()).toHaveAttribute('aria-invalid', 'false');
  });

  it('lists the excluded paths loaded on mount, in mono, under the Protected paths', async () => {
    mockSettings(['/home/u/work'], { excluded: ['/home/u/Videos', '/var/lib/docker'] });
    render(<Settings />);

    expect(
      within(excludedPanel()).getByRole('heading', { level: 2, name: 'Excluded paths' }),
    ).toBeInTheDocument();
    expect(
      within(excludedPanel()).getByText(
        'Scans skip these entirely, so nothing under them is measured or offered.',
      ),
    ).toBeInTheDocument();
    await waitFor(async () =>
      expect(await listedPaths(excludedPanel())).toEqual(['/home/u/Videos', '/var/lib/docker']),
    );
    expect(screen.getByText('/var/lib/docker').tagName).toBe('CODE');
    expect(calls('get_settings')).toHaveLength(1);
    // Both panels sit in the left column, Protected paths first.
    const column = panel().parentElement;
    expect(excludedPanel().parentElement).toBe(column);
    expect(panel().compareDocumentPosition(excludedPanel())).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  });

  it('adds an excluded path through add_excluded_path and shows the returned Settings', async () => {
    mockSettings(['/home/u/work'], { excluded: ['/home/u/Videos'] });
    render(<Settings />);
    await screen.findByText('/home/u/Videos');

    fireEvent.change(excludedInput(), { target: { value: '/home/u/Music' } });
    expect(excludedInput()).toHaveAttribute('aria-invalid', 'false');
    expect(excludedAddButton()).toBeEnabled();
    fireEvent.click(excludedAddButton());

    await waitFor(async () =>
      expect(await listedPaths(excludedPanel())).toEqual(['/home/u/Videos', '/home/u/Music']),
    );
    expect(calls('add_excluded_path')).toEqual([['add_excluded_path', { path: '/home/u/Music' }]]);
    expect(calls('add_protected_path')).toHaveLength(0);
    expect(getSettingsState().settings?.excludedPaths).toEqual(['/home/u/Videos', '/home/u/Music']);
    expect(excludedInput()).toHaveValue('');
    expect(await listedPaths()).toEqual(['/home/u/work']);
  });

  it('removes an excluded path through remove_excluded_path', async () => {
    mockSettings(['/home/u/work'], { excluded: ['/home/u/Videos', '/var/lib/docker'] });
    render(<Settings />);

    fireEvent.click(await screen.findByRole('button', { name: 'Remove /home/u/Videos' }));

    await waitFor(() => expect(screen.queryByText('/home/u/Videos')).not.toBeInTheDocument());
    expect(calls('remove_excluded_path')).toEqual([
      ['remove_excluded_path', { path: '/home/u/Videos' }],
    ]);
    expect(calls('remove_protected_path')).toHaveLength(0);
    expect(await listedPaths(excludedPanel())).toEqual(['/var/lib/docker']);
    expect(getSettingsState().settings?.excludedPaths).toEqual(['/var/lib/docker']);
    // The unlock note belongs to protected paths only.
    expect(screen.queryByText(UNLOCK_NOTE)).not.toBeInTheDocument();
  });

  it.each([
    ['work/x', 'Type an absolute path'],
    ['/home/u/../x', 'An excluded path cannot contain ..'],
    ['/', 'Excluding / would skip the whole Volume'],
    ['/home/u/Videos/', '/home/u/Videos is already excluded'],
  ])('refuses the excluded path %s as typed: %s', async (typed, copy) => {
    mockSettings([], { excluded: ['/home/u/Videos'] });
    render(<Settings />);
    await screen.findByText('/home/u/Videos');

    fireEvent.change(excludedInput(), { target: { value: typed } });

    const message = within(excludedPanel()).getByText(copy);
    expect(excludedInput()).toHaveAttribute('aria-invalid', 'true');
    expect(excludedInput()).toHaveAttribute('aria-describedby', message.id);
    expect(excludedAddButton()).toBeDisabled();
    fireEvent.submit(excludedInput());
    expect(calls('add_excluded_path')).toHaveLength(0);
    // The Protected paths field is left alone.
    expect(input()).toHaveAttribute('aria-invalid', 'false');
  });

  it('shows an excluded-path backend error in its own panel, sentence-cased', async () => {
    mockSettings([], { addError: 'cannot write settings.json' });
    render(<Settings />);
    await waitFor(() => expect(calls('get_settings')).toHaveLength(1));

    fireEvent.change(excludedInput(), { target: { value: '/home/u/Music' } });
    fireEvent.click(excludedAddButton());

    const message = await within(excludedPanel()).findByText('Cannot write settings.json');
    expect(excludedInput()).toHaveAttribute('aria-describedby', message.id);
    expect(excludedInput()).toHaveAttribute('aria-invalid', 'true');
    expect(within(panel()).queryByText('Cannot write settings.json')).not.toBeInTheDocument();
    expect(await listedPaths(excludedPanel())).toEqual([]);
  });

  it('shows a failed excluded-path remove on the panel message line', async () => {
    mockSettings([], { excluded: ['/home/u/Videos'], removeError: 'cannot write settings.json' });
    render(<Settings />);

    fireEvent.click(await screen.findByRole('button', { name: 'Remove /home/u/Videos' }));

    expect(
      await within(excludedPanel()).findByText('Cannot write settings.json'),
    ).toBeInTheDocument();
    expect(await listedPaths(excludedPanel())).toEqual(['/home/u/Videos']);
  });

  it('lists the Agent checkout roots under the Excluded paths, the default tagged', async () => {
    mockSettings([], { roots: [DEFAULT_ROOT, '/srv/agents/*'] });
    render(<Settings />);

    expect(
      within(rootsPanel()).getByRole('heading', { level: 2, name: 'Agent checkout roots' }),
    ).toBeInTheDocument();
    expect(
      within(rootsPanel()).getByText('Globs. Checkouts that match get the Agent checkout badge.'),
    ).toBeInTheDocument();
    await waitFor(async () =>
      expect(await listedPaths(rootsPanel())).toEqual([DEFAULT_ROOT, '/srv/agents/*']),
    );
    const [first, second] = within(rootsPanel()).getAllByRole('listitem');
    expect(within(first).getByText('default')).toBeInTheDocument();
    expect(within(second).queryByText('default')).not.toBeInTheDocument();
    // No checkout count and no exists / not-found status.
    expect(within(rootsPanel()).queryByText(/\d+ checkouts?|exists|not found/i)).toBeNull();
    expect(rootsPanel().parentElement).toBe(excludedPanel().parentElement);
    expect(excludedPanel().compareDocumentPosition(rootsPanel())).toBe(
      Node.DOCUMENT_POSITION_FOLLOWING,
    );
  });

  it('adds a root through add_agent_checkout_root and shows the returned Settings', async () => {
    mockSettings([], { roots: [DEFAULT_ROOT] });
    render(<Settings />);
    await screen.findByText(DEFAULT_ROOT);

    fireEvent.change(rootsInput(), { target: { value: '  /srv/agents/*/repos/*  ' } });
    expect(rootsInput()).toHaveAttribute('aria-invalid', 'false');
    expect(rootsAddButton()).toBeEnabled();
    fireEvent.click(rootsAddButton());

    await waitFor(async () =>
      expect(await listedPaths(rootsPanel())).toEqual([DEFAULT_ROOT, '/srv/agents/*/repos/*']),
    );
    expect(calls('add_agent_checkout_root')).toEqual([
      ['add_agent_checkout_root', { root: '/srv/agents/*/repos/*' }],
    ]);
    expect(calls('add_excluded_path')).toHaveLength(0);
    expect(getSettingsState().settings?.agentCheckoutRoots).toEqual([
      DEFAULT_ROOT,
      '/srv/agents/*/repos/*',
    ]);
    expect(rootsInput()).toHaveValue('');
  });

  it('removes a root through remove_agent_checkout_root', async () => {
    mockSettings([], { roots: [DEFAULT_ROOT, '/srv/agents/*'] });
    render(<Settings />);

    fireEvent.click(await screen.findByRole('button', { name: 'Remove /srv/agents/*' }));

    await waitFor(async () => expect(await listedPaths(rootsPanel())).toEqual([DEFAULT_ROOT]));
    expect(calls('remove_agent_checkout_root')).toEqual([
      ['remove_agent_checkout_root', { root: '/srv/agents/*' }],
    ]);
    expect(getSettingsState().settings?.agentCheckoutRoots).toEqual([DEFAULT_ROOT]);
  });

  it('removes the default root like any other, leaving the list empty', async () => {
    mockSettings([], { roots: [DEFAULT_ROOT] });
    render(<Settings />);

    fireEvent.click(await screen.findByRole('button', { name: `Remove ${DEFAULT_ROOT}` }));

    await waitFor(() => expect(screen.queryByText(DEFAULT_ROOT)).not.toBeInTheDocument());
    expect(calls('remove_agent_checkout_root')).toEqual([
      ['remove_agent_checkout_root', { root: DEFAULT_ROOT }],
    ]);
    expect(await listedPaths(rootsPanel())).toEqual([]);
    expect(within(rootsPanel()).queryByText('default')).not.toBeInTheDocument();
    expect(getSettingsState().settings?.agentCheckoutRoots).toEqual([]);
  });

  it.each([
    ['foo*', 'Type a path starting with / or ~/'],
    ['~', 'Type a path starting with / or ~/'],
    ['~/foo*', '* must be a whole path component'],
    ['/srv/../agents/*', 'An agent checkout root cannot contain ..'],
    [`${DEFAULT_ROOT}/`, `${DEFAULT_ROOT} is already listed`],
  ])('refuses the root %s as typed: %s', async (typed, copy) => {
    mockSettings([], { roots: [DEFAULT_ROOT] });
    render(<Settings />);
    await screen.findByText(DEFAULT_ROOT);

    fireEvent.change(rootsInput(), { target: { value: typed } });

    const message = within(rootsPanel()).getByText(copy);
    expect(rootsInput()).toHaveAttribute('aria-invalid', 'true');
    expect(rootsInput()).toHaveAttribute('aria-describedby', message.id);
    expect(rootsAddButton()).toBeDisabled();
    fireEvent.submit(rootsInput());
    expect(calls('add_agent_checkout_root')).toHaveLength(0);
    expect(excludedInput()).toHaveAttribute('aria-invalid', 'false');
  });

  it('shows an agent-root backend error in its own panel, sentence-cased', async () => {
    mockSettings([], { addError: 'cannot write settings.json' });
    render(<Settings />);
    await waitFor(() => expect(calls('get_settings')).toHaveLength(1));

    fireEvent.change(rootsInput(), { target: { value: '~/agents/*' } });
    fireEvent.click(rootsAddButton());

    const message = await within(rootsPanel()).findByText('Cannot write settings.json');
    expect(rootsInput()).toHaveAttribute('aria-describedby', message.id);
    expect(within(excludedPanel()).queryByText('Cannot write settings.json')).toBeNull();
    expect(await listedPaths(rootsPanel())).toEqual([]);
  });

  it('lists every detected Volume as a checkbox, ignored ones included and checked', async () => {
    mockSettings([], { ignored: [BOOT_UUID] });
    render(<Settings />);

    expect(
      within(volumesPanel()).getByRole('heading', { level: 2, name: 'Volumes to ignore' }),
    ).toBeInTheDocument();
    const boot = await within(volumesPanel()).findByRole('checkbox', {
      name: 'Ignore /boot · vfat',
    });
    const root = within(volumesPanel()).getByRole('checkbox', { name: 'Ignore / · btrfs' });
    await waitFor(() => expect(boot).toBeChecked());
    expect(root).not.toBeChecked();
    expect(within(volumesPanel()).getAllByRole('checkbox')).toEqual([boot, root]);
    for (const box of [boot, root]) {
      expect(box.tagName).toBe('INPUT');
      expect(box).toHaveAttribute('type', 'checkbox');
    }
    expect(within(volumesPanel()).getByText('LUKS · 1.9 TB')).toBeInTheDocument();
    expect(calls('list_volumes')).toHaveLength(1);
    // The right column, beside the path lists.
    expect(volumesPanel().parentElement).not.toBe(excludedPanel().parentElement);
  });

  it('ignores a Volume through set_volume_ignored and shows the returned Settings', async () => {
    mockSettings([]);
    render(<Settings />);
    const root = await screen.findByRole('checkbox', { name: 'Ignore / · btrfs' });
    await waitFor(() => expect(root).toBeEnabled());

    fireEvent.click(root);

    await waitFor(() => expect(root).toBeChecked());
    expect(calls('set_volume_ignored')).toEqual([
      ['set_volume_ignored', { uuid: ROOT_UUID, ignored: true }],
    ]);
    expect(getSettingsState().settings?.ignoredVolumes).toEqual([ROOT_UUID]);
    expect(screen.getByRole('checkbox', { name: 'Ignore /boot · vfat' })).not.toBeChecked();
  });

  it('un-ignores a Volume through set_volume_ignored', async () => {
    mockSettings([], { ignored: [BOOT_UUID] });
    render(<Settings />);
    const boot = await screen.findByRole('checkbox', { name: 'Ignore /boot · vfat' });
    await waitFor(() => expect(boot).toBeChecked());

    fireEvent.click(boot);

    await waitFor(() => expect(boot).not.toBeChecked());
    expect(calls('set_volume_ignored')).toEqual([
      ['set_volume_ignored', { uuid: BOOT_UUID, ignored: false }],
    ]);
    expect(getSettingsState().settings?.ignoredVolumes).toEqual([]);
  });

  it('lists an ignored Volume that is not mounted, so it can be un-ignored', async () => {
    mockSettings([], { ignored: ['0000-AAAA'] });
    render(<Settings />);

    const gone = await screen.findByRole('checkbox', { name: 'Ignore 0000-AAAA · not mounted' });
    expect(gone).toBeChecked();
    expect(within(volumesPanel()).getAllByRole('checkbox')).toHaveLength(3);

    fireEvent.click(gone);

    await waitFor(() =>
      expect(screen.queryByRole('checkbox', { name: /0000-AAAA/ })).not.toBeInTheDocument(),
    );
    expect(calls('set_volume_ignored')).toEqual([
      ['set_volume_ignored', { uuid: '0000-AAAA', ignored: false }],
    ]);
  });

  it('sends one toggle at a time and keeps the stored state on a failure', async () => {
    const gate = deferred();
    mockSettings([], { hold: gate.promise, addError: 'cannot write settings.json' });
    render(<Settings />);
    const root = await screen.findByRole('checkbox', { name: 'Ignore / · btrfs' });
    await waitFor(() => expect(root).toBeEnabled());

    fireEvent.click(root);
    fireEvent.click(screen.getByRole('checkbox', { name: 'Ignore /boot · vfat' }));
    expect(calls('set_volume_ignored')).toHaveLength(1);
    await act(async () => gate.release());

    expect(
      await within(volumesPanel()).findByText('Cannot write settings.json'),
    ).toBeInTheDocument();
    expect(root).not.toBeChecked();
    expect(getSettingsState().settings?.ignoredVolumes).toEqual([]);
  });

  it('says so when the Volumes cannot be detected', async () => {
    mockSettings([]);
    const settingsInvoke = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'list_volumes') throw 'findmnt failed';
      return settingsInvoke?.(cmd, args);
    });
    render(<Settings />);

    expect(await within(volumesPanel()).findByText('Findmnt failed')).toBeInTheDocument();
    expect(within(volumesPanel()).queryAllByRole('checkbox')).toHaveLength(0);
  });

  it('lists one native switch per detector, named by its label, on unless disabled', async () => {
    mockSettings([], { disabled: ['trash'] });
    render(<Settings />);

    expect(
      within(detectorsPanel()).getByRole('heading', { level: 2, name: 'Detectors' }),
    ).toBeInTheDocument();
    const trash = await within(detectorsPanel()).findByRole('switch', { name: 'Trash' });
    const switches = within(detectorsPanel()).getAllByRole('switch');
    expect(switches).toHaveLength(DETECTOR_IDS.length);
    for (const toggle of switches) {
      expect(toggle.tagName).toBe('INPUT');
      expect(toggle).toHaveAttribute('type', 'checkbox');
      expect(toggle).toHaveAccessibleName(/\S/);
    }
    const npm = within(detectorsPanel()).getByRole('switch', { name: 'npm cache' });
    await waitFor(() => expect(npm).toBeEnabled());
    expect(npm).toBeChecked();
    expect(npm).toHaveAttribute('aria-checked', 'true');
    expect(trash).not.toBeChecked();
    expect(trash).toHaveAttribute('aria-checked', 'false');
    expect(calls('list_detectors')).toHaveLength(1);
    // The right column, under the Volumes.
    expect(detectorsPanel().parentElement).toBe(volumesPanel().parentElement);
    expect(volumesPanel().compareDocumentPosition(detectorsPanel())).toBe(
      Node.DOCUMENT_POSITION_FOLLOWING,
    );
  });

  it('lists the container and VM detectors by label, two of one word apart by id', async () => {
    const listed = [
      { id: 'docker', label: 'Docker', category: 'containers', safety: 'your-call' },
      { id: 'podman', label: 'Podman', category: 'containers', safety: 'your-call' },
      {
        id: 'libvirt-session',
        label: 'libvirt image',
        category: 'containers',
        safety: 'your-call',
      },
      {
        id: 'libvirt-system',
        label: 'libvirt system image',
        category: 'containers',
        safety: 'your-call',
      },
    ];
    mockSettings([], { disabled: ['libvirt-system'] });
    const answer = vi.mocked(invoke).getMockImplementation();
    vi.mocked(invoke).mockImplementation(async (cmd, args) =>
      cmd === 'list_detectors' ? listed : answer?.(cmd, args),
    );
    render(<Settings />);

    const off = await within(detectorsPanel()).findByRole('switch', {
      name: 'libvirt system image',
    });
    expect(within(detectorsPanel()).getAllByRole('switch')).toHaveLength(listed.length);
    const on = within(detectorsPanel()).getByRole('switch', { name: 'libvirt image' });
    await waitFor(() => expect(on).toBeChecked());
    expect(off).not.toBeChecked();
    fireEvent.click(on);
    await waitFor(() =>
      expect(calls('set_detector_enabled')).toEqual([
        ['set_detector_enabled', { id: 'libvirt-session', enabled: false }],
      ]),
    );
  });

  it('turns a detector off through set_detector_enabled and shows the returned Settings', async () => {
    mockSettings([]);
    render(<Settings />);
    const npm = await screen.findByRole('switch', { name: 'npm cache' });
    await waitFor(() => expect(npm).toBeEnabled());
    expect(npm).toBeChecked();

    fireEvent.click(npm);

    await waitFor(() => expect(npm).not.toBeChecked());
    expect(calls('set_detector_enabled')).toEqual([
      ['set_detector_enabled', { id: 'npm-cache', enabled: false }],
    ]);
    expect(getSettingsState().settings?.disabledDetectors).toEqual(['npm-cache']);
    expect(screen.getByRole('switch', { name: 'Trash' })).toBeChecked();
  });

  it('keeps a detector toggle whose reply lands before an earlier add of an excluded path', async () => {
    mockSettings([]);
    // The add is written at once, as the backend does, but its reply is held back.
    const stored = vi.mocked(invoke).getMockImplementation();
    const gate = deferred();
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      const reply = await stored?.(cmd, args);
      if (cmd === 'add_excluded_path') await gate.promise;
      return reply;
    });
    render(<Settings />);
    const npm = await screen.findByRole('switch', { name: 'npm cache' });
    await waitFor(() => expect(npm).toBeEnabled());

    fireEvent.change(excludedInput(), { target: { value: '/home/u/Music' } });
    fireEvent.click(excludedAddButton());
    await waitFor(() => expect(calls('add_excluded_path')).toHaveLength(1));
    fireEvent.click(npm);
    await waitFor(() => expect(npm).not.toBeChecked());
    await act(async () => gate.release());

    await waitFor(() => expect(excludedInput()).toHaveValue(''));
    expect(npm).not.toBeChecked();
    expect(getSettingsState().settings?.disabledDetectors).toEqual(['npm-cache']);
  });

  it('turns a disabled detector back on through set_detector_enabled', async () => {
    mockSettings([], { disabled: ['trash'] });
    render(<Settings />);
    const trash = await screen.findByRole('switch', { name: 'Trash' });
    await waitFor(() => expect(trash).toBeEnabled());

    fireEvent.click(trash);

    await waitFor(() => expect(trash).toBeChecked());
    expect(calls('set_detector_enabled')).toEqual([
      ['set_detector_enabled', { id: 'trash', enabled: true }],
    ]);
    expect(getSettingsState().settings?.disabledDetectors).toEqual([]);
  });

  it('sends one detector toggle at a time and keeps the stored state on a failure', async () => {
    const gate = deferred();
    mockSettings([], { hold: gate.promise, addError: 'cannot write settings.json' });
    render(<Settings />);
    const npm = await screen.findByRole('switch', { name: 'npm cache' });
    await waitFor(() => expect(npm).toBeEnabled());

    fireEvent.click(npm);
    fireEvent.click(screen.getByRole('switch', { name: 'Trash' }));
    expect(calls('set_detector_enabled')).toHaveLength(1);
    await act(async () => gate.release());

    expect(
      await within(detectorsPanel()).findByText('Cannot write settings.json'),
    ).toBeInTheDocument();
    expect(npm).toBeChecked();
    expect(getSettingsState().settings?.disabledDetectors).toEqual([]);
  });

  it('marks each detector by its safety colour only', async () => {
    mockSettings([]);
    render(<Settings />);
    const npm = await screen.findByRole('switch', { name: 'npm cache' });
    const trash = screen.getByRole('switch', { name: 'Trash' });

    const dot = (toggle: HTMLElement) =>
      toggle.closest('li')?.querySelector('.detector-list__dot') ?? null;
    expect(dot(npm)).toHaveClass('detector-list__dot--regenerates');
    expect(dot(trash)).toHaveClass('detector-list__dot--your-call');
    expect(dot(npm)).toHaveAttribute('aria-hidden', 'true');
  });

  it('shows both thresholds as labelled number fields with their unit and default', async () => {
    mockSettings([]);
    render(<Settings />);
    const hours = await screen.findByLabelText('Scan cache age');
    const days = screen.getByLabelText('Pre-selection staleness');
    await waitFor(() => expect(hours).toHaveValue(24));
    expect(days).toHaveValue(14);

    for (const field of [hours, days]) {
      expect(field).toHaveAttribute('type', 'number');
      expect(field).toHaveAttribute('min', '1');
      const label = scanPanel().querySelector(`label[for="${field.id}"]`);
      expect(label).not.toBeNull();
    }
    expect(hours).toHaveAttribute('max', '8760');
    expect(days).toHaveAttribute('max', '3650');
    expect(within(scanPanel()).getByText('hours')).toBeInTheDocument();
    expect(within(scanPanel()).getByText('default 24 h')).toBeInTheDocument();
    expect(within(scanPanel()).getByText('days')).toBeInTheDocument();
    expect(within(scanPanel()).getByText('default 14 days')).toBeInTheDocument();
    expect(
      screen.getByRole('region', { name: 'Detectors' }).compareDocumentPosition(scanPanel()),
    ).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  });

  it('sets the Scan cache age through set_scan_stale_after_hours and applies it', async () => {
    mockSettings([]);
    render(<Settings />);
    const hours = await screen.findByLabelText('Scan cache age');
    await waitFor(() => expect(hours).toBeEnabled());

    fireEvent.change(hours, { target: { value: '48' } });
    fireEvent.submit(hours);

    await waitFor(() => expect(getSettingsState().settings?.scanStaleAfterHours).toBe(48));
    expect(calls('set_scan_stale_after_hours')).toEqual([
      ['set_scan_stale_after_hours', { hours: 48 }],
    ]);
    expect(hours).toHaveValue(48);
    expect(hours).toHaveAttribute('aria-invalid', 'false');
    expect(getScan().staleAfterSecs).toBe(48 * 3600);
  });

  it('sets the Pre-selection staleness through set_stale_after_days when the field is left', async () => {
    mockSettings([]);
    render(<Settings />);
    const days = await screen.findByLabelText('Pre-selection staleness');
    await waitFor(() => expect(days).toBeEnabled());

    fireEvent.change(days, { target: { value: '30' } });
    fireEvent.blur(days);

    await waitFor(() => expect(getSettingsState().settings?.staleAfterDays).toBe(30));
    expect(calls('set_stale_after_days')).toEqual([['set_stale_after_days', { days: 30 }]]);
    expect(days).toHaveValue(30);
  });

  it('refuses an out-of-range or fractional threshold without invoking', async () => {
    mockSettings([]);
    render(<Settings />);
    const hours = await screen.findByLabelText('Scan cache age');
    const days = screen.getByLabelText('Pre-selection staleness');
    await waitFor(() => expect(hours).toBeEnabled());

    fireEvent.change(hours, { target: { value: '8761' } });
    fireEvent.submit(hours);
    fireEvent.blur(hours);
    expect(hours).toHaveAttribute('aria-invalid', 'true');
    const hoursMessage = within(scanPanel()).getByText('Type a number of hours from 1 to 8760');
    expect(hours).toHaveAttribute('aria-describedby', hoursMessage.id);

    for (const value of ['0', '1.5', '3651']) {
      fireEvent.change(days, { target: { value } });
      fireEvent.submit(days);
      expect(days).toHaveAttribute('aria-invalid', 'true');
    }
    expect(
      within(scanPanel()).getByText('Type a number of days from 1 to 3650'),
    ).toBeInTheDocument();

    expect(calls('set_scan_stale_after_hours')).toEqual([]);
    expect(calls('set_stale_after_days')).toEqual([]);
    expect(getSettingsState().settings?.staleAfterDays).toBe(14);
  });

  it('shows a threshold backend error and keeps the stored value', async () => {
    mockSettings([], { addError: 'cannot write settings.json' });
    render(<Settings />);
    const days = await screen.findByLabelText('Pre-selection staleness');
    await waitFor(() => expect(days).toBeEnabled());

    fireEvent.change(days, { target: { value: '7' } });
    fireEvent.submit(days);

    expect(await within(scanPanel()).findByText('Cannot write settings.json')).toBeInTheDocument();
    expect(days).toHaveAttribute('aria-invalid', 'true');
    expect(getSettingsState().settings?.staleAfterDays).toBe(14);
  });

  it('saves a number committed while a save is in flight once that save settles', async () => {
    const gate = deferred();
    mockSettings([], { hold: gate.promise });
    render(<Settings />);
    const days = await screen.findByLabelText('Pre-selection staleness');
    await waitFor(() => expect(days).toBeEnabled());

    fireEvent.change(days, { target: { value: '7' } });
    fireEvent.submit(days);
    await waitFor(() => expect(calls('set_stale_after_days')).toHaveLength(1));
    fireEvent.change(days, { target: { value: '70' } });
    fireEvent.submit(days);
    expect(calls('set_stale_after_days')).toHaveLength(1);

    await act(async () => gate.release());
    await waitFor(() => expect(getSettingsState().settings?.staleAfterDays).toBe(70));
    expect(calls('set_stale_after_days')).toEqual([
      ['set_stale_after_days', { days: 7 }],
      ['set_stale_after_days', { days: 70 }],
    ]);
    expect(days).toHaveValue(70);
  });

  it('re-applies a days change to the held report without starting a Scan', async () => {
    mockSettings([]);
    await holdReport();
    render(<Settings />);
    const days = await screen.findByLabelText('Pre-selection staleness');
    await waitFor(() => expect(days).toBeEnabled());
    expect(heldPreselected()).toBe(false);
    expect(getSelection().has(aged.path)).toBe(false);

    fireEvent.change(days, { target: { value: '7' } });
    fireEvent.submit(days);
    await waitFor(() => expect(heldPreselected()).toBe(true));
    expect(getSelection().has(aged.path)).toBe(true);

    fireEvent.change(days, { target: { value: '14' } });
    fireEvent.submit(days);
    await waitFor(() => expect(heldPreselected()).toBe(false));
    expect(getSelection().has(aged.path)).toBe(false);

    expect(calls('set_stale_after_days')).toEqual([
      ['set_stale_after_days', { days: 7 }],
      ['set_stale_after_days', { days: 14 }],
    ]);
    expect(calls('start_scan')).toEqual([]);
    expect(calls('rescan_category')).toEqual([]);
  });

  it('names every control on the screen, each toggle showing its stored state', async () => {
    mockSettings(['/home/u/keep'], {
      excluded: ['/home/u/skip'],
      roots: [DEFAULT_ROOT],
      ignored: [BOOT_UUID],
      disabled: ['trash'],
    });
    render(<Settings />);
    await within(volumesPanel()).findAllByRole('checkbox');
    await waitFor(() =>
      expect(within(detectorsPanel()).getAllByRole('switch')).toHaveLength(DETECTOR_IDS.length),
    );
    await waitFor(() => expect(screen.getByLabelText('Scan cache age')).toHaveValue(24));

    for (const role of ['button', 'textbox', 'spinbutton', 'checkbox', 'switch'] as const) {
      const controls = screen.getAllByRole(role);
      expect(controls.length, role).toBeGreaterThan(0);
      for (const control of controls) expect(control).toHaveAccessibleName(/\S/);
    }

    // Only the boot Volume is ignored; the mock lists it first.
    const boxes = screen.getAllByRole('checkbox');
    expect(boxes).toHaveLength(2);
    await waitFor(() => expect(boxes[0]).toBeChecked());
    boxes.forEach((box, i) => {
      expect(box.tagName).toBe('INPUT');
      expect(box).toHaveAttribute('type', 'checkbox');
      expect((box as HTMLInputElement).checked).toBe(i === 0);
    });

    const switches = screen.getAllByRole('switch');
    await waitFor(() => expect(switches[0]).toBeEnabled());
    switches.forEach((toggle, i) => {
      expect(toggle.tagName).toBe('INPUT');
      expect(toggle).toHaveAttribute('type', 'checkbox');
      expect((toggle as HTMLInputElement).checked).toBe(DETECTOR_IDS[i] !== 'trash');
    });

    for (const field of screen.getAllByRole('spinbutton')) {
      const label = document.querySelector(`label[for="${field.id}"]`);
      expect(label).not.toBeNull();
      expect(field).toHaveAccessibleName(label?.textContent ?? '');
    }
  });

  it('offers no schedule or notification, and says changes apply from the next Scan', async () => {
    mockSettings(['/home/u/keep'], { excluded: ['/home/u/skip'], roots: [DEFAULT_ROOT] });
    const { container } = render(<Settings />);
    await within(volumesPanel()).findAllByRole('checkbox');
    await waitFor(() =>
      expect(within(detectorsPanel()).getAllByRole('switch')).toHaveLength(DETECTOR_IDS.length),
    );

    const banned = /schedul|notif/i;
    expect(container.textContent).not.toMatch(banned);
    // Names come from text or attributes (aria-label, title, placeholder, …).
    for (const element of container.querySelectorAll('*')) {
      for (const attribute of element.attributes) expect(attribute.value).not.toMatch(banned);
    }

    const note = within(screen.getByRole('banner')).getByText('Applies from the next Scan');
    expect(note).toHaveClass('page-header__hint');
  });

  it('styles through the stylesheet only: no style props and no Tauri import', () => {
    expect(settingsTsx).not.toBe('');
    expect(settingsTsx).not.toMatch(/style=/);
    expect(settingsTsx).not.toMatch(/@tauri-apps/);
  });
});

describe('Remembered choices', () => {
  const choices = [
    { key: '/home/u/a/target\0cargo-target\0Cargo target', chosen: false, seenAt: 1_700_000_000 },
    { key: '/home/u/b/target\0cargo-target\0Cargo target', chosen: true, seenAt: 1_700_000_000 },
  ];

  function remembered(forget: () => Promise<unknown> = async () => null): void {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'load_remembered_choices') return choices;
      if (cmd === 'forget_remembered_choices') return forget();
      return defaultInvoke?.(cmd, args);
    });
  }

  function rememberedPanel() {
    return screen.getByRole('region', { name: 'Remembered choices' });
  }

  function forgetButton() {
    return within(rememberedPanel()).getByRole('button', { name: 'Forget remembered choices' });
  }

  afterEach(() => {
    act(() => resetScan());
    resetSelection();
    resetSettings();
    if (defaultInvoke) vi.mocked(invoke).mockImplementation(defaultInvoke);
    vi.mocked(invoke).mockClear();
  });

  it('counts the remembered choices loaded from disk', async () => {
    remembered();
    render(<Settings />);
    await waitFor(() => expect(rememberedPanel()).toHaveTextContent('2 choices remembered'));
    expect(within(rememberedPanel()).getByText('2').className).toBe('remembered-choices__number');
    expect(forgetButton()).toBeEnabled();
  });

  it('disables Forget when nothing is remembered', async () => {
    render(<Settings />);
    await waitFor(() => expect(rememberedPanel()).toHaveTextContent('0 choices remembered'));
    expect(forgetButton()).toBeDisabled();
  });

  it('forgets every choice and says the next Scan starts from the pre-selection', async () => {
    remembered();
    render(<Settings />);
    await waitFor(() => expect(forgetButton()).toBeEnabled());
    fireEvent.click(forgetButton());
    expect(
      await within(rememberedPanel()).findByText(
        'Forgotten. The next Scan starts from the pre-selection.',
      ),
    ).toBeInTheDocument();
    expect(rememberedPanel()).toHaveTextContent('0 choices remembered');
    expect(calls('forget_remembered_choices')).toHaveLength(1);
    expect(calls('save_remembered_choices')).toHaveLength(0);
  });

  it('shows a failure to forget on the ruby message line', async () => {
    remembered(async () => {
      throw 'read-only file system';
    });
    render(<Settings />);
    await waitFor(() => expect(forgetButton()).toBeEnabled());
    fireEvent.click(forgetButton());
    expect(await within(rememberedPanel()).findByText('Read-only file system')).toBeInTheDocument();
    expect(
      within(rememberedPanel()).queryByText(
        'Forgotten. The next Scan starts from the pre-selection.',
      ),
    ).not.toBeInTheDocument();
  });
});
