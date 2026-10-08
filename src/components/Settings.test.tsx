import { invoke } from '@tauri-apps/api/core';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Settings as SettingsData } from '../lib/settings';
import { getProtectedPaths, resetSelection, setProtectedPaths } from '../state/selection';
import { Settings } from './Settings';
import settingsTsx from './Settings.tsx?raw';

const defaultInvoke = vi.mocked(invoke).getMockImplementation();

function settings(protectedPaths: string[]): SettingsData {
  return {
    staleAfterDays: 14,
    agentCheckoutRoots: [],
    scanStaleAfterHours: 24,
    protectedPaths,
  };
}

/*
 * A settings store behind the three commands. `add` rejects with `addError` when it
 * is set, the way the backend rejects a path that does not exist; `remove` rejects
 * with `removeError` when it is set, and a path that is not listed, as the backend
 * does. When `hold` is set, add and remove
 * wait for it before answering, so a test can act while a request is in flight.
 * `holdLoad` does the same for `get_settings`, which answers with the list it read
 * before waiting, or rejects with `loadError`.
 */
function mockSettings(
  initial: string[],
  {
    addError,
    hold,
    holdLoad,
    loadError,
    removeError,
  }: {
    addError?: string;
    hold?: Promise<void>;
    holdLoad?: Promise<void>;
    loadError?: string;
    removeError?: string;
  } = {},
) {
  let paths = [...initial];
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    const path =
      typeof args === 'object' && args !== null && 'path' in args ? String(args.path) : '';
    switch (cmd) {
      case 'get_settings': {
        const read = [...paths];
        await holdLoad;
        if (loadError) throw loadError;
        return settings(read);
      }
      case 'add_protected_path':
        await hold;
        if (addError) throw addError;
        paths = [...paths, path];
        return settings(paths);
      case 'remove_protected_path':
        await hold;
        if (removeError) throw removeError;
        if (!paths.includes(path)) throw `${path} is not a protected path`;
        paths = paths.filter((p) => p !== path);
        return settings(paths);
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

const UNLOCK_NOTE = 'Items under a removed path stay locked until the next Scan.';

function addButton() {
  return within(panel()).getByRole('button', { name: 'Add' });
}

async function listedPaths(): Promise<string[]> {
  const list = await within(panel()).findByRole('list');
  return within(list)
    .queryAllByRole('listitem')
    .map((item) => item.querySelector('code')?.textContent ?? '');
}

describe('Settings', () => {
  afterEach(() => {
    resetSelection();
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

  it('styles through the stylesheet only: no style props and no Tauri import', () => {
    expect(settingsTsx).not.toBe('');
    expect(settingsTsx).not.toMatch(/style=/);
    expect(settingsTsx).not.toMatch(/@tauri-apps/);
  });
});
