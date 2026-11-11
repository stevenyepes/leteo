import { useSyncExternalStore } from 'react';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';
import { getSettings, protectingEntry } from '../lib/settings';
import { ambiguousPaths } from './categoryTable';
import { dropMoves, keepMovesWhere } from './moveQueue';

// The selected Items, keyed by `ScanItem.path`. Every change publishes a new Set, so
// `useSyncExternalStore` sees it by identity; a published Set is never mutated.
//
// The store also holds the current protected paths. `ScanItem.protected` was marked when
// the Scan ran (D138); the current list applies on top of it, so a path protected since
// is neither selected nor counted as reclaimable. Display and selection only: the Run's
// preflight is the guard.
//
// Every list applied bumps a generation, and a fetch applies its answer only if the
// generation is still the one it started under, so it never overwrites a newer list.
//
// Ticking an Item's removal cancels any move queued for it in ./moves, which in turn
// unticks removal when a move is queued: an Item is moved or removed, never both.

let selection: ReadonlySet<string> = new Set();
let protectedPaths: readonly string[] = [];
let protectedGeneration = 0;
const listeners = new Set<() => void>();

function publish(next: ReadonlySet<string>): void {
  selection = next;
  for (const listener of listeners) listener();
}

/** Calls `listener` after every publish; returns the unsubscribe. */
export function subscribeSelection(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function isEmerald(item: ScanItem): boolean {
  return item.safety === 'regenerates';
}

/**
 * Whether `item` may be selected at all: a protected Item never is, whatever its colour,
 * whether the Scan marked it or a path protected since covers it; nor is an unavailable
 * one, such as an Item whose cleaning tool is not installed.
 */
function isSelectable(item: ScanItem): boolean {
  return (
    !item.protected &&
    item.unavailable === null &&
    protectingEntry(item.path, protectedPaths) === null
  );
}

export function getSelection(): ReadonlySet<string> {
  return selection;
}

export function useSelection(): ReadonlySet<string> {
  return useSyncExternalStore(subscribeSelection, getSelection, getSelection);
}

export function getProtectedPaths(): readonly string[] {
  return protectedPaths;
}

export function useProtectedPaths(): readonly string[] {
  return useSyncExternalStore(subscribeSelection, getProtectedPaths, getProtectedPaths);
}

/**
 * Counts the protected lists applied. A fetch reads it before it starts and drops its
 * answer if it has moved by the time the answer lands.
 */
export function protectedPathsGeneration(): number {
  return protectedGeneration;
}

/**
 * Replaces the protected paths and drops every selected path, and every queued move, one of
 * them covers.
 */
export function setProtectedPaths(paths: readonly string[]): void {
  protectedGeneration += 1;
  const listChanged =
    paths.length !== protectedPaths.length || paths.some((path, i) => path !== protectedPaths[i]);
  protectedPaths = paths;
  keepMovesWhere((path) => protectingEntry(path, paths) === null);
  const next = new Set([...selection].filter((path) => protectingEntry(path, paths) === null));
  if (next.size !== selection.size) publish(next);
  else if (listChanged) publish(selection);
}

/**
 * Fetches the protected paths from the settings. On failure, or when a newer list was
 * applied while the fetch was in flight, keeps the current list.
 */
export async function refreshProtectedPaths(): Promise<void> {
  const started = protectedGeneration;
  try {
    const settings = await getSettings();
    if (protectedGeneration === started) setProtectedPaths(settings.protectedPaths);
  } catch (reason: unknown) {
    console.error('[leteo] could not load the protected paths:', reason);
  }
}

/**
 * Replaces the selection with the Items that are preselected AND emerald AND not protected
 * AND not unavailable, leaving out a path several Items share, which would opt every one
 * of them in. Every queued move is cancelled and none is queued: moves are never pre-queued.
 */
export function seedSelection(report: ScanReport): void {
  keepMovesWhere(() => false);
  const shared = ambiguousPaths(report);
  const next = new Set<string>();
  for (const result of report.categories) {
    for (const item of result.items) {
      if (item.preselected && isEmerald(item) && isSelectable(item) && !shared.has(item.path)) {
        next.add(item.path);
      }
    }
  }
  publish(next);
}

/**
 * Applies a re-computed `preselected` to the selection, touching only the Items whose flag
 * flipped from `before` to `after` (matched by result id and path): one flipped on is added
 * under the same filters as `seedSelection`, so never amber, protected, unavailable or
 * shared; one flipped off is removed. Every other Item keeps the user's choice. A fresh
 * Scan or a cached load uses `seedSelection` instead.
 */
export function reseedSelectionDelta(before: ScanReport, after: ScanReport): void {
  const was = new Map<string, boolean>();
  for (const result of before.categories) {
    for (const item of result.items) was.set(`${result.id}\0${item.path}`, item.preselected);
  }
  const shared = ambiguousPaths(after);
  const next = new Set(selection);
  for (const result of after.categories) {
    for (const item of result.items) {
      const prior = was.get(`${result.id}\0${item.path}`);
      if (prior === undefined || prior === item.preselected) continue;
      if (!item.preselected) next.delete(item.path);
      else if (isEmerald(item) && isSelectable(item) && !shared.has(item.path)) {
        next.add(item.path);
      }
    }
  }
  if (next.size !== selection.size || [...next].some((path) => !selection.has(path))) {
    publish(next);
  }
}

/**
 * Drops every selected path, and every queued move, that no Item of `report` has, or whose
 * Item is now protected or unavailable; nothing is added. Publishes only when a path was
 * dropped.
 */
export function keepSelectionWithin(report: ScanReport): void {
  const present = new Set<string>();
  const unselectable = new Set<string>();
  for (const result of report.categories) {
    for (const item of result.items) {
      present.add(item.path);
      if (!isSelectable(item)) unselectable.add(item.path);
    }
  }
  const keep = (path: string): boolean => present.has(path) && !unselectable.has(path);
  keepMovesWhere(keep);
  const next = new Set([...selection].filter(keep));
  if (next.size !== selection.size) publish(next);
}

/**
 * Selects (on) or clears (off) every emerald Item of `result`; amber Items are untouched,
 * and protected or unavailable ones are cleared but never selected. Selecting an Item
 * cancels its queued move.
 */
export function setCategorySelected(result: CategoryResult, on: boolean): void {
  setItemsSelected(result.items, on);
}

/**
 * Selects (on) or clears (off) the emerald Items among `items`, which may span several
 * results; amber Items are untouched, and protected or unavailable ones are cleared but
 * never selected. Selecting an Item cancels its queued move.
 */
export function setItemsSelected(items: readonly ScanItem[], on: boolean): void {
  const next = new Set(selection);
  const selected: string[] = [];
  for (const item of items) {
    if (!isEmerald(item)) continue;
    if (!on) next.delete(item.path);
    else if (isSelectable(item)) {
      next.add(item.path);
      selected.push(item.path);
    }
  }
  dropMoves(selected);
  publish(next);
}

/**
 * The per-Item opt-in later screens use; the only way an amber Item is selected. Opting a
 * protected or unavailable Item in leaves the selection as it is; clearing one still
 * removes it. Opting an Item in cancels its queued move.
 */
export function setItemSelected(item: ScanItem, on: boolean): void {
  if (on && !isSelectable(item)) return;
  const next = new Set(selection);
  if (on) {
    next.add(item.path);
    dropMoves([item.path]);
  } else next.delete(item.path);
  publish(next);
}

/** Unticks the removal of `path`, as queueing a move does; publishes only if it was ticked. */
export function deselectPath(path: string): void {
  if (!selection.has(path)) return;
  const next = new Set(selection);
  next.delete(path);
  publish(next);
}

/**
 * Test helper: empties the store, the protected paths included. It bumps the generation
 * rather than zeroing it, so a fetch still in flight from before is dropped.
 */
export function resetSelection(): void {
  protectedGeneration += 1;
  protectedPaths = [];
  publish(new Set());
}
