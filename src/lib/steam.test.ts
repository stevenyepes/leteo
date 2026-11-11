import { invoke } from '@tauri-apps/api/core';
import { openUrl } from '@tauri-apps/plugin-opener';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { isSteamInstalled, openSteamStorage, uninstallInSteam } from './steam';

afterEach(() => {
  vi.mocked(openUrl).mockClear();
});

describe('uninstallInSteam', () => {
  it('opens the uninstall URL for the appid, with no second argument', async () => {
    await uninstallInSteam(570);
    expect(openUrl).toHaveBeenCalledTimes(1);
    expect(vi.mocked(openUrl).mock.calls[0]).toEqual(['steam://uninstall/570']);
  });

  it('accepts the largest appid', async () => {
    await uninstallInSteam(4294967295);
    expect(vi.mocked(openUrl).mock.calls).toEqual([['steam://uninstall/4294967295']]);
  });

  it.each<[string, unknown]>([
    ['NaN', Number.NaN],
    ['Infinity', Number.POSITIVE_INFINITY],
    ['-1', -1],
    ['0', 0],
    ['1.5', 1.5],
    ['1e21', 1e21],
    ['4294967296', 4294967296],
    ["'570'", '570'],
    ["'570/../x'", '570/../x'],
    ["''", ''],
  ])('rejects %s without opening anything', async (_, appid) => {
    await expect(uninstallInSteam(appid as number)).rejects.toThrow(Error);
    expect(openUrl).not.toHaveBeenCalled();
  });

  it('propagates a failure to open the URL', async () => {
    vi.mocked(openUrl).mockRejectedValueOnce(new Error('x'));
    await expect(uninstallInSteam(570)).rejects.toThrow('x');
  });
});

describe('openSteamStorage', () => {
  it("opens Steam's storage manager, with no second argument", async () => {
    await openSteamStorage();
    expect(vi.mocked(openUrl).mock.calls).toEqual([['steam://open/storage']]);
  });

  it('propagates a failure to open the URL', async () => {
    vi.mocked(openUrl).mockRejectedValueOnce(new Error('x'));
    await expect(openSteamStorage()).rejects.toThrow('x');
  });
});

describe('isSteamInstalled', () => {
  it('asks the steam_installed command', async () => {
    await expect(isSteamInstalled()).resolves.toBe(true);
    expect(invoke).toHaveBeenLastCalledWith('steam_installed');
  });

  it('passes false through', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(false);
    await expect(isSteamInstalled()).resolves.toBe(false);
  });

  it('rejects an answer that is not a boolean', async () => {
    vi.mocked(invoke).mockResolvedValueOnce('yes');
    await expect(isSteamInstalled()).rejects.toThrow(Error);
  });
});
