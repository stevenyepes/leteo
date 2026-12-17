import { useSyncExternalStore } from 'react';
import { authenticateListing } from './snapshots';

// The user's answer to a Run's pin check. Nothing is listed until they press Authenticate;
// a decision belongs to one Run: the finished Run by its `startedAt`, a History record by its id.

/** Which Run a decision is for: a finished Run's `startedAt`, or a History record's `id`. */
export type PinCheckKey = number | string;

export type PinCheckDecision = { run: PinCheckKey; decision: 'skipped' | 'authenticated' };

let snapshot: PinCheckDecision | null = null;
const listeners = new Set<() => void>();

function publish(next: PinCheckDecision | null): void {
  snapshot = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function getPinCheck(): PinCheckDecision | null {
  return snapshot;
}

export function usePinCheck(): PinCheckDecision | null {
  return useSyncExternalStore(subscribe, getPinCheck, getPinCheck);
}

/** The decision for the Run `key`; `null` when it was made for another. */
export function pinCheckFor(
  decision: PinCheckDecision | null,
  key: PinCheckKey,
): PinCheckDecision['decision'] | null {
  if (decision === null || decision.run !== key) return null;
  return decision.decision;
}

/** The user skipped the pin check: nothing is invoked. */
export function skipPinCheck(key: PinCheckKey): void {
  publish({ run: key, decision: 'skipped' });
}

/**
 * The user pressed Authenticate: records it, then lists the snapshots of the Run's Volume,
 * `volumeId`, through their Gate.
 */
export function authenticatePinCheck(key: PinCheckKey, volumeId: string): void {
  publish({ run: key, decision: 'authenticated' });
  authenticateListing(volumeId);
}

/** Forgets the decision for the Run `key`, so it waits on the user again; another's is kept. */
export function clearPinCheck(key: PinCheckKey): void {
  if (snapshot?.run === key) publish(null);
}

export function resetPinCheck(): void {
  publish(null);
}
