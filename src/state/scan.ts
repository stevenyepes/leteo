import { useSyncExternalStore } from 'react';
import {
  type CategoryResult,
  cancelScan,
  DEFAULT_SCAN_STALE_AFTER_SECS,
  type FoundSoFar,
  isCachedScan,
  loadCachedScan,
  preselectedAt,
  type ScanProgress,
  type ScanReport,
  startScan,
} from '../lib/scan';
import { mergeFound } from './scanProgress';
import {
  clearRemovedInLastRun,
  keepSelectionWithin,
  rememberedChoicesReady,
  reseedSelectionDelta,
  seedSelection,
} from './selection';

// The Scan session. It lives above Overview, so it survives rail navigation. Every change
// publishes a new snapshot, so `useSyncExternalStore` sees it by identity; a published
// snapshot is never mutated.

export type ScanRun =
  | { phase: 'idle' }
  | {
      phase: 'scanning';
      volumeId: string;
      progress: ScanProgress | null;
      /** Every early finding so far, merged by id: display only, never Plan input. */
      found: readonly FoundSoFar[];
    }
  | {
      /**
       * The Scan was cancelled. What its progress showed is kept here, marked incomplete: never
       * Plan input, never cached, and it replaces no report. A completed report held from before
       * stays as it was.
       */
      phase: 'cancelled';
      volumeId: string;
      progress: ScanProgress | null;
      found: readonly FoundSoFar[];
    }
  | { phase: 'error'; volumeId: string; message: string };

export interface ScanSnapshot {
  run: ScanRun;
  /** The latest completed Scan's report, of any Volume; at most one is kept. */
  report: ScanReport | null;
  /**
   * Seconds after `report.scannedAt` at which it is shown as stale; set by each cached load
   * and by applyStaleAfterSecs.
   */
  staleAfterSecs: number;
  /**
   * Whether `report` was loaded from the cache rather than completed by a Scan this session.
   * Rust holds no last Scan for a cached report, so nothing that needs one may be offered.
   */
  fromCache: boolean;
}

const initial: ScanSnapshot = {
  run: { phase: 'idle' },
  report: null,
  staleAfterSecs: DEFAULT_SCAN_STALE_AFTER_SECS,
  fromCache: false,
};

let snapshot: ScanSnapshot = initial;
const listeners = new Set<() => void>();

// Bumped by every Scan attempt and by resetScan; only the latest attempt may land.
let attempt = 0;
// Bumped by every cached load and by resetScan; only the latest load may land. Kept apart
// from `attempt` so a load never supersedes a running Scan.
let load = 0;

// The pre-selection threshold last given to applyStaleAfterDays, and how many thresholds of
// each kind have been applied. A Scan or load notes the counts when it starts; one that moved
// by the time it lands means a threshold applied in between, which it must not overwrite.
let appliedDays: number | null = null;
let daysApplied = 0;
let secsApplied = 0;

// Run whenever the held report is replaced wholesale: a Scan completes, a cached load lands, or
// resetScan. A Scan that is cancelled, fails or is refused replaces nothing. A store derived from the report registers here instead of being
// imported, so this module never imports it back.
const replacedHooks = new Set<() => void>();

/** Registers `hook` to run whenever the held report is replaced wholesale. */
export function onReportReplaced(hook: () => void): void {
  replacedHooks.add(hook);
}

function reportReplaced(): void {
  for (const hook of replacedHooks) hook();
}

function publish(next: ScanSnapshot): void {
  snapshot = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The threshold applied since the count was `since`; `null` when none was. */
function daysAppliedSince(since: number): number | null {
  return daysApplied === since ? null : appliedDays;
}

/**
 * `held` with `preselected` re-computed on every Item under `staleAfterDays`, judged at its
 * `scannedAt` as core does, and never on a protected Item. Returns `held` itself when no flag
 * changes, so an unchanged report keeps its identity.
 */
function withPreselection(held: ScanReport, staleAfterDays: number): ScanReport {
  let changed = false;
  const categories = held.categories.map((result) => {
    let resultChanged = false;
    const items = result.items.map((item) => {
      const preselected = !item.protected && preselectedAt(item, held.scannedAt, staleAfterDays);
      if (preselected === item.preselected) return item;
      resultChanged = true;
      return { ...item, preselected };
    });
    if (!resultChanged) return result;
    changed = true;
    return { ...result, items };
  });
  return changed ? { ...held, categories } : held;
}

export function getScan(): ScanSnapshot {
  return snapshot;
}

export function useScan(): ScanSnapshot {
  return useSyncExternalStore(subscribe, getScan, getScan);
}

/**
 * No-op while a Scan runs. Starts `startScan(volumeId, …)` from ../lib/scan. Only a completed
 * Scan runs the onReportReplaced hooks; one that is cancelled or fails leaves them unrun. A
 * completed Scan ends the removed-in-last-Run marks of its Volume, then seeds the selection,
 * the user's remembered choices included, once they have loaded. A cancelled one keeps its
 * last progress and early findings as the `cancelled` phase; they never reach the report or
 * the selection.
 */
export function beginScan(volumeId: string): void {
  if (snapshot.run.phase === 'scanning') return;
  attempt += 1;
  const mine = attempt;
  const daysAtStart = daysApplied;
  publish({ ...snapshot, run: { phase: 'scanning', volumeId, progress: null, found: [] } });
  // The seed waits for the remembered choices, loaded once at startup.
  Promise.all([
    startScan(volumeId, (progress) => {
      if (mine !== attempt || snapshot.run.phase !== 'scanning') return;
      const found = mergeFound(snapshot.run.found, progress.found);
      publish({ ...snapshot, run: { phase: 'scanning', volumeId, progress, found } });
    }),
    rememberedChoicesReady(),
  ]).then(
    ([outcome]) => {
      if (mine !== attempt) return;
      if (outcome.outcome === 'completed') {
        // Core judged `preselected` under the threshold read when the Scan began.
        const days = daysAppliedSince(daysAtStart);
        const done = days === null ? outcome.report : withPreselection(outcome.report, days);
        reportReplaced();
        publish({ ...snapshot, run: { phase: 'idle' }, report: done, fromCache: false });
        // The fresh Scan measures what the last Run left, so its removal marks end here.
        clearRemovedInLastRun(done.volume.uuid);
        seedSelection(done);
      } else if (snapshot.run.phase === 'scanning') {
        const { progress, found } = snapshot.run;
        publish({ ...snapshot, run: { phase: 'cancelled', volumeId, progress, found } });
      } else {
        publish({ ...snapshot, run: { phase: 'idle' } });
      }
    },
    (reason: unknown) => {
      if (mine !== attempt) return;
      const message = typeof reason === 'string' ? reason : String(reason);
      publish({ ...snapshot, run: { phase: 'error', volumeId, message } });
    },
  );
}

/**
 * Loads the cached last Scan of `volumeId` through `loadCachedScan` from ../lib/scan. It is
 * dropped if a later load or resetScan came first, a Scan of that Volume is running, or the
 * store already holds a report of that Volume at least as new. `null`, a rejection and a
 * Scan of an unexpected shape change nothing. The cached `preselected` flags are re-computed
 * under the answer's `staleAfterDays` before the selection is seeded, once the remembered
 * choices have loaded; a threshold applied
 * while the load was in flight wins over the answer's, for both thresholds.
 */
export function loadCached(volumeId: string): void {
  load += 1;
  const mine = load;
  const daysAtStart = daysApplied;
  const secsAtStart = secsApplied;
  // The seed waits for the remembered choices, loaded once at startup.
  Promise.all([loadCachedScan(volumeId), rememberedChoicesReady()]).then(
    ([cached]) => {
      if (mine !== load || cached === null) return;
      if (snapshot.run.phase === 'scanning' && snapshot.run.volumeId === volumeId) return;
      let report: ScanReport;
      try {
        // loadCachedScan already checks the shape; a throw here still must not publish.
        if (!isCachedScan(cached)) throw new Error('unexpected shape');
        const held = snapshot.report;
        if (
          held !== null &&
          held.volume.uuid === cached.report.volume.uuid &&
          held.scannedAt >= cached.report.scannedAt
        ) {
          return;
        }
        const days = daysAppliedSince(daysAtStart) ?? cached.staleAfterDays;
        report = withPreselection(cached.report, days);
        seedSelection(report);
      } catch (error: unknown) {
        console.error('[leteo] discarding the cached Scan:', error);
        return;
      }
      const staleAfterSecs =
        secsApplied === secsAtStart ? cached.staleAfterSecs : snapshot.staleAfterSecs;
      reportReplaced();
      publish({ ...snapshot, report, staleAfterSecs, fromCache: true });
    },
    (reason: unknown) => {
      // A corrupt or unreadable cache only means there is nothing to show yet.
      console.error('[leteo] could not load the cached Scan:', reason);
    },
  );
}

/**
 * Re-applies a changed pre-selection threshold to the held report without rescanning: every
 * Item's `preselected` is re-computed as of the report's `scannedAt`, the selection follows
 * only the flags that flipped, and the new report is published. With no report held it
 * publishes nothing; a Scan or load in flight still lands under `days`.
 */
export function applyStaleAfterDays(days: number): void {
  daysApplied += 1;
  appliedDays = days;
  const held = snapshot.report;
  if (held === null) return;
  const next = withPreselection(held, days);
  if (next === held) return;
  publish({ ...snapshot, report: next });
  reseedSelectionDelta(held, next);
}

/**
 * Upserts `result` into the held report by Category id: it replaces the Category with the
 * same id, or else is appended. Selected paths the report no longer has, or whose Item is now
 * protected or unavailable, are deselected; nothing is newly selected. With no report held it does nothing. A fresh Scan or a cached
 * load replaces the report, merged Categories included.
 */
export function mergeCategory(result: CategoryResult): void {
  const held = snapshot.report;
  if (held === null) return;
  const present = held.categories.some((existing) => existing.id === result.id);
  const categories = present
    ? held.categories.map((existing) => (existing.id === result.id ? result : existing))
    : [...held.categories, result];
  const next = { ...held, categories };
  publish({ ...snapshot, report: next });
  keepSelectionWithin(next);
}

/**
 * Takes the Category whose id is `id` out of the held report; its selected paths are
 * deselected. A report without it, or no report, is left as it is.
 */
export function removeCategory(id: string): void {
  const held = snapshot.report;
  if (held === null || !held.categories.some((result) => result.id === id)) return;
  const next = { ...held, categories: held.categories.filter((result) => result.id !== id) };
  publish({ ...snapshot, report: next });
  keepSelectionWithin(next);
}

/** Publishes a changed staleness threshold, in seconds, without loading anything. */
export function applyStaleAfterSecs(secs: number): void {
  secsApplied += 1;
  if (secs === snapshot.staleAfterSecs) return;
  publish({ ...snapshot, staleAfterSecs: secs });
}

/** Calls cancelScan(); a `false` or a rejection is ignored. */
export function stopScan(): void {
  // The running Scan settles as `cancelled` on its own; nothing to do with the answer.
  cancelScan().catch(() => {});
}

/** Test helper: back to the first-run state, and supersedes any attempt or load in flight. */
export function resetScan(): void {
  attempt += 1;
  load += 1;
  appliedDays = null;
  reportReplaced();
  publish({ ...initial });
}
