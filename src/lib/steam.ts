/**
 * Hands a Steam game over to Steam itself, through `steam://` URLs. The URLs are built
 * only here, from a validated appid or a fixed string, never taken from Item data.
 * Neither URL has been verified against a real Steam client; the storage URL mirrors
 * core's `STEAM_MOVE_URL` (`crates/leteo-core/src/domain/clean_method.rs`).
 *
 * `openUrl` is called with the URL alone: the capability's `steam://*` scope names no
 * app, so a second `openWith` argument would be refused.
 */
import { invoke } from '@tauri-apps/api/core';
import { openUrl } from '@tauri-apps/plugin-opener';

/** Steam's storage manager; the same URL as core's `STEAM_MOVE_URL`. */
const STEAM_STORAGE_URL = 'steam://open/storage';

/** The largest Steam appid, a u32. */
const MAX_APPID = 4294967295;

/** Digits only: no sign, no leading zero, no fraction, no exponent. */
const APPID_PATTERN = /^[1-9][0-9]*$/;

function isAppid(value: unknown): value is number {
  return (
    typeof value === 'number' &&
    Number.isInteger(value) &&
    value >= 1 &&
    value <= MAX_APPID &&
    APPID_PATTERN.test(String(value))
  );
}

/** Opens Steam's storage manager, where a game is moved to another library. */
export async function openSteamStorage(): Promise<void> {
  await openUrl(STEAM_STORAGE_URL);
}

/** Asks Steam to uninstall the game `appid`; rejects before opening anything if it is not a valid appid. */
export async function uninstallInSteam(appid: number): Promise<void> {
  if (!isAppid(appid)) {
    throw new Error(`not a Steam appid: ${String(appid)}`);
  }
  await openUrl(`steam://uninstall/${appid}`);
}

/** Whether a Steam client is installed, natively or as a Flatpak. */
export async function isSteamInstalled(): Promise<boolean> {
  const value = await invoke<unknown>('steam_installed');
  if (typeof value !== 'boolean') {
    throw new Error('steam_installed returned a value that is not a boolean');
  }
  return value;
}
