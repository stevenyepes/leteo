import { useSyncExternalStore } from 'react';
import { type DetectorInfo, getSettings, listDetectors, type Settings } from '../lib/settings';

// The webview's one copy of the Settings, shared by every screen that reads them. Every
// change publishes a new snapshot, so `useSyncExternalStore` sees it by identity; a published
// snapshot is never mutated.
//
// Every write replaces the copy with the Settings the command returned. A load bumps the
// generation when it starts, as does every write that lands, and applies its Settings only if
// the generation is still the one it started under, so it never overwrites a newer copy (D145).
// Writes are ordered apart from loads: each takes a sequence number before its command is
// sent, and its reply lands only if no later-sent write's reply landed first, so replies
// that arrive out of order, even from different panels, never roll the copy back.

export interface SettingsState {
  status: 'idle' | 'loading' | 'ready' | 'error';
  /** The last Settings loaded or written; kept through a later failed load. */
  settings: Settings | null;
  /** Every detector, in the order a Scan runs them; they never change while the app runs. */
  detectors: DetectorInfo[];
  /** Why the last load failed, while `status` is `error`. */
  error?: string;
}

const initial: SettingsState = { status: 'idle', settings: null, detectors: [] };

let state: SettingsState = initial;
const listeners = new Set<() => void>();

// Bumped by every load, write and reset; only Settings fetched under the latest may land.
let generation = 0;
// Bumped by every load and reset; only the latest load may publish its detectors. Kept apart
// from `generation` so a write does not drop the detectors of a load in flight.
let load = 0;
// The last sequence handed to a write, and the sequence of the last write that landed.
let writeSent = 0;
let writeLanded = 0;

function publish(next: SettingsState): void {
  state = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function getSettingsState(): SettingsState {
  return state;
}

export function useSettings(): SettingsState {
  return useSyncExternalStore(subscribe, getSettingsState, getSettingsState);
}

/**
 * Loads the Settings and the detectors. A failure of either sets the error state and keeps
 * what was held before; Settings that land after a later write or load are dropped.
 */
export async function refreshSettings(): Promise<void> {
  generation += 1;
  load += 1;
  const started = generation;
  const mine = load;
  publish({ status: 'loading', settings: state.settings, detectors: state.detectors });
  const [loaded, listed] = await Promise.allSettled([getSettings(), listDetectors()]);
  if (mine !== load) return;
  const detectors = listed.status === 'fulfilled' ? listed.value : state.detectors;
  if (started !== generation) {
    // A write landed while this was in flight; its Settings are newer than these.
    publish({ ...state, detectors });
    return;
  }
  const settings = loaded.status === 'fulfilled' ? loaded.value : state.settings;
  const failure =
    loaded.status === 'rejected' ? loaded : listed.status === 'rejected' ? listed : null;
  if (failure === null) {
    publish({ status: 'ready', settings, detectors });
    return;
  }
  const reason: unknown = failure.reason;
  console.error('[leteo] could not load the settings:', reason);
  const error = typeof reason === 'string' ? reason : String(reason);
  publish({ status: 'error', settings, detectors, error });
}

/** Numbers a write; take it before sending the command and pass it to replaceSettings. */
export function beginSettingsWrite(): number {
  writeSent += 1;
  return writeSent;
}

/**
 * Holds `settings`, the Settings the write numbered `seq` returned, superseding any load in
 * flight. Returns false, changing nothing, when a write sent after it already landed.
 */
export function replaceSettings(settings: Settings, seq: number): boolean {
  if (seq <= writeLanded) return false;
  writeLanded = seq;
  generation += 1;
  publish({ status: 'ready', settings, detectors: state.detectors });
  return true;
}

/** Test helper: back to the first-run state, and supersedes any load in flight. */
export function resetSettings(): void {
  generation += 1;
  load += 1;
  publish({ ...initial });
}
