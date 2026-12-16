import { useSyncExternalStore } from 'react';
import type { GateSkipReason } from '../lib/run';
import { listSnapshots, type SnapshotsView } from '../lib/snapshots';
import { getScan, mergeCategory, onReportReplaced, removeCategory } from './scan';

// The snapshots listing behind its Gate. Nothing is listed until the user presses
// Authenticate; a completed Scan or a cached load sends it back to idle.

export type SnapshotsState =
  | { phase: 'idle' }
  /** Authenticate was pressed and `list_snapshots` is in flight. */
  | { phase: 'listing' }
  /** Listed, with the snapper Category placed on the Volume `volumeId`. */
  | { phase: 'listed'; view: SnapshotsView; volumeId: string }
  /** Nothing was listed: the user skipped the Gate, or the backend skipped it. Not an error. */
  | { phase: 'skipped'; reason: GateSkipReason }
  | { phase: 'failed'; message: string };

/** Why no snapshot has a size: quotas are off on every filesystem. */
export const QUOTAS_OFF = 'Sizes need btrfs quotas, which Leteo does not enable.';
/** Why no snapshot has a size: there is no qgroup reading, or it failed. */
export const QUOTAS_UNREAD = 'Leteo could not read the btrfs quotas, so sizes are not shown.';
/** Why the snapshot sizes may be stale: btrfs marks its qgroup numbers inconsistent. */
export const QUOTAS_INCONSISTENT =
  'btrfs marks its quota numbers inconsistent, so sizes may be stale.';

// The id core gives the Snapshots Category's result (`SNAPSHOTS_CATEGORY_ID`).
const SNAPSHOTS_CATEGORY_ID = 'snapper';

let snapshot: SnapshotsState = { phase: 'idle' };
const listeners = new Set<() => void>();
// Bumped by every listing and by resetSnapshots; only the latest listing may land.
let attempt = 0;

function publish(next: SnapshotsState): void {
  snapshot = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function getSnapshots(): SnapshotsState {
  return snapshot;
}

export function useSnapshots(): SnapshotsState {
  return useSyncExternalStore(subscribe, getSnapshots, getSnapshots);
}

/** The user skipped the Gate: nothing is invoked. Only from idle. */
export function skipListing(): void {
  if (snapshot.phase !== 'idle') return;
  publish({ phase: 'skipped', reason: 'by-you' });
}

/**
 * The user pressed Authenticate: lists the snapshots of the Volume `volumeId` through
 * `listSnapshots` from ../lib/snapshots. The earlier listing's Category leaves the held Scan
 * report at once, as the backend drops it from its stored Scan; only a snapper listing merges
 * one back, and only into a held report of that Volume. Refused while a listing is in flight; a
 * reply that lands after a reset is ignored.
 */
export function authenticateListing(volumeId: string): void {
  if (snapshot.phase === 'listing') return;
  attempt += 1;
  const mine = attempt;
  removeCategory(SNAPSHOTS_CATEGORY_ID);
  publish({ phase: 'listing' });
  listSnapshots(volumeId).then(
    (outcome) => {
      if (mine !== attempt) return;
      if (outcome.state === 'skipped') {
        publish({ phase: 'skipped', reason: outcome.reason });
        return;
      }
      if (outcome.view.source === 'snapper' && getScan().report?.volume.uuid === volumeId) {
        mergeCategory(outcome.view.category);
      }
      publish({ phase: 'listed', view: outcome.view, volumeId });
    },
    (reason: unknown) => {
      if (mine !== attempt) return;
      const message = typeof reason === 'string' ? reason : String(reason);
      publish({ phase: 'failed', message });
    },
  );
}

/** Back to idle, superseding any listing in flight. */
export function resetSnapshots(): void {
  attempt += 1;
  publish({ phase: 'idle' });
}

onReportReplaced(resetSnapshots);
