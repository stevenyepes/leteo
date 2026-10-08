import { useSyncExternalStore } from 'react';
import {
  cancelScan,
  DEFAULT_SCAN_STALE_AFTER_SECS,
  isCachedScan,
  loadCachedScan,
  type ScanProgress,
  type ScanReport,
  startScan,
} from '../lib/scan';
import { seedSelection } from './selection';

// The Scan session. It lives above Overview, so it survives rail navigation. Every change
// publishes a new snapshot, so `useSyncExternalStore` sees it by identity; a published
// snapshot is never mutated.

export type ScanRun =
  | { phase: 'idle' }
  | { phase: 'scanning'; volumeId: string; progress: ScanProgress | null }
  | { phase: 'error'; volumeId: string; message: string };

export interface ScanSnapshot {
  run: ScanRun;
  /** The latest completed Scan's report, of any Volume; at most one is kept. */
  report: ScanReport | null;
  /** Seconds after `report.scannedAt` at which it is shown as stale; set by each cached load. */
  staleAfterSecs: number;
}

const initial: ScanSnapshot = {
  run: { phase: 'idle' },
  report: null,
  staleAfterSecs: DEFAULT_SCAN_STALE_AFTER_SECS,
};

let snapshot: ScanSnapshot = initial;
const listeners = new Set<() => void>();

// Bumped by every Scan attempt and by resetScan; only the latest attempt may land.
let attempt = 0;
// Bumped by every cached load and by resetScan; only the latest load may land. Kept apart
// from `attempt` so a load never supersedes a running Scan.
let load = 0;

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

export function getScan(): ScanSnapshot {
  return snapshot;
}

export function useScan(): ScanSnapshot {
  return useSyncExternalStore(subscribe, getScan, getScan);
}

/** No-op while a Scan runs. Starts `startScan(volumeId, …)` from ../lib/scan. */
export function beginScan(volumeId: string): void {
  if (snapshot.run.phase === 'scanning') return;
  attempt += 1;
  const mine = attempt;
  publish({ ...snapshot, run: { phase: 'scanning', volumeId, progress: null } });
  startScan(volumeId, (progress) => {
    if (mine !== attempt || snapshot.run.phase !== 'scanning') return;
    publish({ ...snapshot, run: { phase: 'scanning', volumeId, progress } });
  }).then(
    (outcome) => {
      if (mine !== attempt) return;
      if (outcome.outcome === 'completed') {
        publish({ ...snapshot, run: { phase: 'idle' }, report: outcome.report });
        seedSelection(outcome.report);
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
 * Scan of an unexpected shape change nothing.
 */
export function loadCached(volumeId: string): void {
  load += 1;
  const mine = load;
  loadCachedScan(volumeId).then(
    (cached) => {
      if (mine !== load || cached === null) return;
      if (snapshot.run.phase === 'scanning' && snapshot.run.volumeId === volumeId) return;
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
        seedSelection(cached.report);
      } catch (error: unknown) {
        console.error('[leteo] discarding the cached Scan:', error);
        return;
      }
      publish({ ...snapshot, report: cached.report, staleAfterSecs: cached.staleAfterSecs });
    },
    (reason: unknown) => {
      // A corrupt or unreadable cache only means there is nothing to show yet.
      console.error('[leteo] could not load the cached Scan:', reason);
    },
  );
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
  publish({ ...initial });
}
