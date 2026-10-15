import { invoke } from '@tauri-apps/api/core';
import type { Category, Safety } from './scan';

/** The user's settings, as `get_settings` reports them. */
export interface Settings {
  /** Days without use after which a regenerable Item counts as stale. */
  staleAfterDays: number;
  agentCheckoutRoots: string[];
  /** Hours after which a cached Scan is shown as stale. */
  scanStaleAfterHours: number;
  /** Paths never deleted; absolute and normalised by the backend. */
  protectedPaths: string[];
  /** Paths a Scan never enters; absolute and normalised by the backend. */
  excludedPaths: string[];
  /** UUIDs of the Volumes hidden from the picker and never scanned. */
  ignoredVolumes: string[];
  /** Ids of the detectors turned off; a detector not listed is on. */
  disabledDetectors: string[];
}

/** One detector, as `list_detectors` reports it: what it finds and how safe that is. */
export interface DetectorInfo {
  id: string;
  label: string;
  category: Category;
  safety: Safety;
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
    isStringArray(value.protectedPaths) &&
    isStringArray(value.excludedPaths) &&
    isStringArray(value.ignoredVolumes) &&
    isStringArray(value.disabledDetectors)
  );
}

/** Whether `value` has the shape of a DetectorInfo. */
export function isDetectorInfo(value: unknown): value is DetectorInfo {
  return (
    isRecord(value) &&
    typeof value.id === 'string' &&
    typeof value.label === 'string' &&
    typeof value.category === 'string' &&
    (value.safety === 'regenerates' || value.safety === 'your-call')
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

/** Excludes `path` from every Scan; the backend validates it. Returns the new Settings. */
export async function addExcludedPath(path: string): Promise<Settings> {
  return checked(await invoke<unknown>('add_excluded_path', { path }), 'add_excluded_path');
}

/** Stops excluding `path`. Returns the new Settings. */
export async function removeExcludedPath(path: string): Promise<Settings> {
  return checked(await invoke<unknown>('remove_excluded_path', { path }), 'remove_excluded_path');
}

/** Adds the agent checkout root `root`; the backend validates it. Returns the new Settings. */
export async function addAgentCheckoutRoot(root: string): Promise<Settings> {
  return checked(
    await invoke<unknown>('add_agent_checkout_root', { root }),
    'add_agent_checkout_root',
  );
}

/** Removes the agent checkout root `root`, the default included. Returns the new Settings. */
export async function removeAgentCheckoutRoot(root: string): Promise<Settings> {
  return checked(
    await invoke<unknown>('remove_agent_checkout_root', { root }),
    'remove_agent_checkout_root',
  );
}

/** Ignores the Volume whose UUID is `uuid`, or stops ignoring it. Returns the new Settings. */
export async function setVolumeIgnored(uuid: string, ignored: boolean): Promise<Settings> {
  return checked(
    await invoke<unknown>('set_volume_ignored', { uuid, ignored }),
    'set_volume_ignored',
  );
}

/** Turns the detector `id` on or off. Returns the new Settings. */
export async function setDetectorEnabled(id: string, enabled: boolean): Promise<Settings> {
  return checked(
    await invoke<unknown>('set_detector_enabled', { id, enabled }),
    'set_detector_enabled',
  );
}

/** Sets the days without use after which an Item counts as stale. Returns the new Settings. */
export async function setStaleAfterDays(days: number): Promise<Settings> {
  return checked(await invoke<unknown>('set_stale_after_days', { days }), 'set_stale_after_days');
}

/** Sets the hours after which a cached Scan is shown as stale. Returns the new Settings. */
export async function setScanStaleAfterHours(hours: number): Promise<Settings> {
  return checked(
    await invoke<unknown>('set_scan_stale_after_hours', { hours }),
    'set_scan_stale_after_hours',
  );
}

/** Every detector, in the order a Scan runs them, then `cache-remainder`. */
export async function listDetectors(): Promise<DetectorInfo[]> {
  const value = await invoke<unknown>('list_detectors');
  if (!Array.isArray(value) || !value.every(isDetectorInfo)) {
    throw new Error('list_detectors returned detectors of an unexpected shape');
  }
  return value;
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

/*
 * `trimmed` rebuilt from its components, as core's `normalise` does: repeated `/`,
 * `.` components and a trailing `/` are dropped, a leading `/` is kept.
 */
function normalised(trimmed: string): string {
  const components = trimmed.split('/').filter((c) => c !== '' && c !== '.');
  const joined = components.join('/');
  return trimmed.startsWith('/') ? `/${joined}` : joined;
}

/**
 * The reason `input` cannot be added to the excluded paths `existing`, in the core's
 * lower-case `ExcludedPathError` copy; `null` when it can. Feedback only: the backend
 * re-validates. Existence is not required.
 */
export function validateExcludedPath(input: string, existing: readonly string[]): string | null {
  const trimmed = input.trim();
  if (trimmed === '') return 'type a path';
  if (!trimmed.startsWith('/')) return 'type an absolute path';
  const path = normalised(trimmed);
  if (componentsOf(path).includes('..')) return 'an excluded path cannot contain ..';
  if (path === '/') return 'excluding / would skip the whole Volume';
  if (existing.includes(path)) return `${path} is already excluded`;
  return null;
}

/**
 * The reason `input` cannot be added to the agent checkout roots `existing`, in the
 * core's lower-case `AgentRootError` copy; `null` when it can. A root starts with `/` or
 * `~/`, names a folder below either, and uses `*` only as a whole component. Feedback
 * only: the backend re-validates.
 */
export function validateAgentCheckoutRoot(
  input: string,
  existing: readonly string[],
): string | null {
  const trimmed = input.trim();
  if (trimmed === '') return 'type a path';
  if (!(trimmed.startsWith('/') || trimmed.startsWith('~/'))) {
    return 'type a path starting with / or ~/';
  }
  const root = normalised(trimmed);
  if (root === '/' || root === '~') return 'a checkout root must name a folder below / or ~';
  const components = componentsOf(root);
  if (components.includes('..')) return 'an agent checkout root cannot contain ..';
  if (components.some((c) => c !== '*' && c.includes('*'))) {
    return '* must be a whole path component';
  }
  // Stored roots may have been edited by hand, so they are compared normalised.
  if (existing.some((stored) => normalised(stored.trim()) === root)) {
    return `${root} is already listed`;
  }
  return null;
}

/** Whether `value` is a whole number from 1 to `max`, the range core accepts. */
function inRange(value: number, max: number): boolean {
  return Number.isInteger(value) && value >= 1 && value <= max;
}

/** The core's copy when `days` is outside 1 to 3650 or not a whole number; `null` otherwise. */
export function validateStaleAfterDays(days: number): string | null {
  return inRange(days, 3650) ? null : 'type a number of days from 1 to 3650';
}

/** The core's copy when `hours` is outside 1 to 8760 or not a whole number; `null` otherwise. */
export function validateScanStaleAfterHours(hours: number): string | null {
  return inRange(hours, 8760) ? null : 'type a number of hours from 1 to 8760';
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
