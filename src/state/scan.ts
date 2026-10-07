import { useSyncExternalStore } from 'react';
import { cancelScan, type ScanProgress, type ScanReport, startScan } from '../lib/scan';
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
}

let snapshot: ScanSnapshot = { run: { phase: 'idle' }, report: null };
const listeners = new Set<() => void>();

// Bumped by every Scan attempt and by resetScan; only the latest attempt may land.
let attempt = 0;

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
        publish({ run: { phase: 'idle' }, report: outcome.report });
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

/** Calls cancelScan(); a `false` or a rejection is ignored. */
export function stopScan(): void {
  // The running Scan settles as `cancelled` on its own; nothing to do with the answer.
  cancelScan().catch(() => {});
}

/** Test helper: back to idle with no report, and supersedes any attempt in flight. */
export function resetScan(): void {
  attempt += 1;
  publish({ run: { phase: 'idle' }, report: null });
}
