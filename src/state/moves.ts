import { useSyncExternalStore } from 'react';
import type { MoveRequest } from '../lib/run';
import { dropMoves, getQueuedMoves, publishMoves, subscribeMoves } from './moveQueue';
import { deselectPath } from './selection';

// The moves the user queued, keyed by `ScanItem.path`, each to the folder chosen for it.
// An Item is either moved or removed, never both: queueing a move unticks its removal here,
// and ticking removal in ./selection cancels its move. Moves are never pre-queued; the
// user opts in Item by Item, and a fresh Scan or cached load starts with none.

export { subscribeMoves };

/**
 * Queues the Item at `path` to move into `targetDir`, replacing a move already queued for
 * it, and unticks its removal.
 */
export function queueMove(path: string, targetDir: string): void {
  const next = new Map(getQueuedMoves());
  next.set(path, targetDir);
  publishMoves(next);
  deselectPath(path);
}

/** Cancels the move queued for `path`, if any. */
export function cancelMove(path: string): void {
  dropMoves([path]);
}

/** The queued moves as the Plan takes them, in the order they were first queued. */
export function getMoves(): MoveRequest[] {
  return [...getQueuedMoves()].map(([path, targetDir]) => ({ path, targetDir }));
}

/** The queued moves, `itemPath → targetDir`; a new Map after every change. */
export function useMoves(): ReadonlyMap<string, string> {
  return useSyncExternalStore(subscribeMoves, getQueuedMoves, getQueuedMoves);
}

/** Cancels every queued move. */
export function resetMoves(): void {
  publishMoves(new Map());
}
