import { invoke } from '@tauri-apps/api/core';
import { describe, expect, it, vi } from 'vitest';
import {
  addProtectedPath,
  getSettings,
  isSettings,
  protectingEntry,
  removeProtectedPath,
  type Settings,
  validateProtectedPath,
} from './settings';

const settings: Settings = {
  staleAfterDays: 14,
  agentCheckoutRoots: ['~/Projects/Agentic/projects/*/repos/*'],
  scanStaleAfterHours: 24,
  protectedPaths: ['/home/u/work'],
};

describe('getSettings', () => {
  it('calls the get_settings command and returns the Settings', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(settings);
    await expect(getSettings()).resolves.toEqual(settings);
    expect(invoke).toHaveBeenLastCalledWith('get_settings');
  });

  it('throws on a payload of an unexpected shape', async () => {
    vi.mocked(invoke).mockResolvedValueOnce({ staleAfterDays: 14 });
    await expect(getSettings()).rejects.toThrow();
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('settings.json is corrupt');
    await expect(getSettings()).rejects.toBe('settings.json is corrupt');
  });
});

describe('addProtectedPath', () => {
  it('calls add_protected_path with the path and returns the new Settings', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(settings);
    await expect(addProtectedPath('/home/u/work')).resolves.toEqual(settings);
    expect(invoke).toHaveBeenLastCalledWith('add_protected_path', { path: '/home/u/work' });
  });

  it('throws on a payload of an unexpected shape', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(null);
    await expect(addProtectedPath('/home/u/work')).rejects.toThrow();
  });

  it('propagates a rejection from the command', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('/home/u/work does not exist');
    await expect(addProtectedPath('/home/u/work')).rejects.toBe('/home/u/work does not exist');
  });
});

describe('removeProtectedPath', () => {
  it('calls remove_protected_path with the path and returns the new Settings', async () => {
    const after = { ...settings, protectedPaths: [] };
    vi.mocked(invoke).mockResolvedValueOnce(after);
    await expect(removeProtectedPath('/home/u/work')).resolves.toEqual(after);
    expect(invoke).toHaveBeenLastCalledWith('remove_protected_path', { path: '/home/u/work' });
  });

  it('throws on a payload of an unexpected shape', async () => {
    vi.mocked(invoke).mockResolvedValueOnce({ ...settings, protectedPaths: [7] });
    await expect(removeProtectedPath('/home/u/work')).rejects.toThrow();
  });
});

describe('isSettings', () => {
  it('accepts well-formed Settings', () => {
    expect(isSettings(settings)).toBe(true);
    expect(isSettings({ ...settings, protectedPaths: [] })).toBe(true);
  });

  it.each([
    ['null', null],
    ['an array', [settings]],
    ['a missing protectedPaths', { ...settings, protectedPaths: undefined }],
    ['a non-string protected path', { ...settings, protectedPaths: [1] }],
    ['a non-array agentCheckoutRoots', { ...settings, agentCheckoutRoots: 'x' }],
    ['a string staleAfterDays', { ...settings, staleAfterDays: '14' }],
    ['a non-finite scanStaleAfterHours', { ...settings, scanStaleAfterHours: Number.NaN }],
  ])('rejects %s', (_, value) => {
    expect(isSettings(value)).toBe(false);
  });
});

describe('validateProtectedPath', () => {
  const existing = ['/home/u/work'];

  it.each([
    ['', 'Type a path'],
    ['   ', 'Type a path'],
    ['work/x', 'Type an absolute path'],
    ['~/x', 'Type an absolute path'],
    ['/a/../b', 'A protected path cannot contain ..'],
    ['/a/..', 'A protected path cannot contain ..'],
    ['/home/u/work/', '/home/u/work is already protected'],
    [' /home/u//work/./ ', '/home/u/work is already protected'],
  ])('refuses %j', (input, message) => {
    expect(validateProtectedPath(input, existing)).toBe(message);
  });

  it.each(['/home/u/work2', '/home/u/workbench', '/a/..b', '/srv/data'])('accepts %j', (input) => {
    expect(validateProtectedPath(input, existing)).toBeNull();
  });

  it('accepts a path when nothing is protected yet', () => {
    expect(validateProtectedPath('/home/u/work', [])).toBeNull();
  });
});

describe('protectingEntry', () => {
  const entries = ['/srv/data', '/home/u/work'];

  it('returns the entry a path equals', () => {
    expect(protectingEntry('/home/u/work', entries)).toBe('/home/u/work');
  });

  it('returns the entry a path lies under', () => {
    expect(protectingEntry('/home/u/work/x/y', entries)).toBe('/home/u/work');
  });

  it('returns the entry a path holds', () => {
    expect(protectingEntry('/home/u', entries)).toBe('/home/u/work');
    expect(protectingEntry('/', entries)).toBe('/srv/data');
  });

  it('compares whole components, never string prefixes', () => {
    expect(protectingEntry('/home/u/workbench', entries)).toBeNull();
    expect(protectingEntry('/home/u/workbench/x', entries)).toBeNull();
    expect(protectingEntry('/home/u/wor', entries)).toBeNull();
    expect(protectingEntry('/home/v', entries)).toBeNull();
  });

  it('ignores a trailing or repeated slash', () => {
    expect(protectingEntry('/home/u//work/', entries)).toBe('/home/u/work');
  });

  it('returns null for an empty list', () => {
    expect(protectingEntry('/home/u/work', [])).toBeNull();
  });
});
