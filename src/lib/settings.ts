import { invoke } from '@tauri-apps/api/core';

/** The user's settings, as `get_settings` reports them. */
export interface Settings {
  /** Days without use after which a regenerable Item counts as stale. */
  staleAfterDays: number;
  agentCheckoutRoots: string[];
  /** Hours after which a cached Scan is shown as stale. */
  scanStaleAfterHours: number;
  /** Paths never deleted; absolute and normalised by the backend. */
  protectedPaths: string[];
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isFiniteNumber(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value);
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((v) => typeof v === 'string');
}

/** Whether `value` has the shape of Settings in every field. */
export function isSettings(value: unknown): value is Settings {
  return (
    isRecord(value) &&
    isFiniteNumber(value.staleAfterDays) &&
    isStringArray(value.agentCheckoutRoots) &&
    isFiniteNumber(value.scanStaleAfterHours) &&
    isStringArray(value.protectedPaths)
  );
}

function checked(value: unknown, command: string): Settings {
  if (!isSettings(value)) throw new Error(`${command} returned settings of an unexpected shape`);
  return value;
}

export async function getSettings(): Promise<Settings> {
  return checked(await invoke<unknown>('get_settings'), 'get_settings');
}

/** Protects `path`; the backend validates it and checks it exists. Returns the new Settings. */
export async function addProtectedPath(path: string): Promise<Settings> {
  return checked(await invoke<unknown>('add_protected_path', { path }), 'add_protected_path');
}

/** Stops protecting `path`. Returns the new Settings. */
export async function removeProtectedPath(path: string): Promise<Settings> {
  return checked(await invoke<unknown>('remove_protected_path', { path }), 'remove_protected_path');
}

/**
 * The reason `input` cannot be added to `existing`, as UI copy; `null` when it can.
 * A mirror of the backend's checks, for immediate feedback only: the backend re-validates,
 * and alone checks that the path exists.
 */
export function validateProtectedPath(input: string, existing: readonly string[]): string | null {
  const trimmed = input.trim();
  if (trimmed === '') return 'Type a path';
  if (!trimmed.startsWith('/')) return 'Type an absolute path';
  // Drops repeated `/`, `.` components and a trailing `/`, as the backend does.
  const components = trimmed.split('/').filter((c) => c !== '' && c !== '.');
  if (components.includes('..')) return 'A protected path cannot contain ..';
  const path = `/${components.join('/')}`;
  if (existing.includes(path)) return `${path} is already protected`;
  return null;
}

function componentsOf(path: string): string[] {
  return path.split('/').filter((c) => c !== '');
}

/**
 * The first entry of `entries` that `path` equals, lies under, or holds; `null` when none
 * does. A mirror of core's `protecting_entry`: it compares whole components, never string
 * prefixes, so `/home/u/workbench` is not under `/home/u/work`. Display and selection only;
 * the Run's preflight is the guard.
 */
export function protectingEntry(path: string, entries: readonly string[]): string | null {
  const own = componentsOf(path);
  for (const entry of entries) {
    const other = componentsOf(entry);
    const shorter = own.length <= other.length ? own : other;
    const longer = shorter === own ? other : own;
    if (shorter.every((component, i) => component === longer[i])) return entry;
  }
  return null;
}
