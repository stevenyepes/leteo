import { useSyncExternalStore } from 'react';
import { authenticateListing } from './snapshots';

// The user's answer to a Run's pin check. Nothing is listed until they press Authenticate;
// a decision belongs to one Run, keyed by its `startedAt`.

export type PinCheckDecision = { runStartedAt: number; decision: 'skipped' | 'authenticated' };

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

/** The decision for the Run that started at `startedAt`; `null` when it was made for another. */
export function pinCheckFor(
  decision: PinCheckDecision | null,
  startedAt: number,
): PinCheckDecision['decision'] | null {
  if (decision === null || decision.runStartedAt !== startedAt) return null;
  return decision.decision;
}

/** The user skipped the pin check: nothing is invoked. */
export function skipPinCheck(startedAt: number): void {
  publish({ runStartedAt: startedAt, decision: 'skipped' });
}

/** The user pressed Authenticate: records it, then lists the snapshots through their Gate. */
export function authenticatePinCheck(startedAt: number): void {
  publish({ runStartedAt: startedAt, decision: 'authenticated' });
  authenticateListing();
}

export function resetPinCheck(): void {
  publish(null);
}
