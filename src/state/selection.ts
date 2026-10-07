import { useSyncExternalStore } from 'react';
import type { CategoryResult, ScanItem, ScanReport } from '../lib/scan';

// The selected Items, keyed by `ScanItem.path`. Every change publishes a new Set, so
// `useSyncExternalStore` sees it by identity; a published Set is never mutated.

let selection: ReadonlySet<string> = new Set();
const listeners = new Set<() => void>();

function publish(next: ReadonlySet<string>): void {
  selection = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function isEmerald(item: ScanItem): boolean {
  return item.safety === 'regenerates';
}

export function getSelection(): ReadonlySet<string> {
  return selection;
}

export function useSelection(): ReadonlySet<string> {
  return useSyncExternalStore(subscribe, getSelection, getSelection);
}

/** Replaces the selection with the Items that are preselected AND emerald. */
export function seedSelection(report: ScanReport): void {
  const next = new Set<string>();
  for (const result of report.categories) {
    for (const item of result.items) {
      if (item.preselected && isEmerald(item)) next.add(item.path);
    }
  }
  publish(next);
}

/** Selects (on) or clears (off) every emerald Item of `result`; amber Items are untouched. */
export function setCategorySelected(result: CategoryResult, on: boolean): void {
  const next = new Set(selection);
  for (const item of result.items) {
    if (!isEmerald(item)) continue;
    if (on) next.add(item.path);
    else next.delete(item.path);
  }
  publish(next);
}

/** The per-Item opt-in later screens use; the only way an amber Item is selected. */
export function setItemSelected(item: ScanItem, on: boolean): void {
  const next = new Set(selection);
  if (on) next.add(item.path);
  else next.delete(item.path);
  publish(next);
}

/** Test helper: empties the store. */
export function resetSelection(): void {
  publish(new Set());
}
