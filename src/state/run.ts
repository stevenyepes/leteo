import { useSyncExternalStore } from 'react';
import { type RunEvent, type RunReport, startRun } from '../lib/run';

export type RunState =
  | { phase: 'idle' }
  | { phase: 'running'; events: readonly RunEvent[] }
  | { phase: 'done'; events: readonly RunEvent[]; report: RunReport }
  | { phase: 'error'; events: readonly RunEvent[]; message: string };

/** Maximum recent Run events retained across all Steps. */
export const RUN_OUTPUT_LIMIT = 200;

let snapshot: RunState = { phase: 'idle' };
const listeners = new Set<() => void>();
let attempt = 0;
let eventBuffer: RunEvent[] = [];
let nextEvent = 0;

function appendEvent(event: RunEvent): readonly RunEvent[] {
  if (eventBuffer.length < RUN_OUTPUT_LIMIT) {
    eventBuffer.push(event);
  } else {
    eventBuffer[nextEvent] = event;
    nextEvent = (nextEvent + 1) % RUN_OUTPUT_LIMIT;
  }

  // Publish an immutable, chronologically ordered window for useSyncExternalStore.
  // Copying this fixed-size window stays constant per event, regardless of Run length.
  return eventBuffer.length < RUN_OUTPUT_LIMIT || nextEvent === 0
    ? eventBuffer.slice()
    : [...eventBuffer.slice(nextEvent), ...eventBuffer.slice(0, nextEvent)];
}

function publish(next: RunState): void {
  snapshot = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function getRun(): RunState {
  return snapshot;
}

export function useRun(): RunState {
  return useSyncExternalStore(subscribe, getRun, getRun);
}

/** Starts the Run for the reviewed selection and fingerprint. */
export function beginRun(selection: readonly string[], fingerprint: string): void {
  if (snapshot.phase === 'running') return;
  attempt += 1;
  const mine = attempt;
  eventBuffer = [];
  nextEvent = 0;
  publish({ phase: 'running', events: [] });
  startRun([...selection], fingerprint, (event) => {
    if (mine !== attempt || snapshot.phase !== 'running') return;
    publish({ phase: 'running', events: appendEvent(event) });
  }).then(
    (report) => {
      if (mine !== attempt || snapshot.phase !== 'running') return;
      publish({ phase: 'done', events: snapshot.events, report });
    },
    (reason: unknown) => {
      if (mine !== attempt || snapshot.phase !== 'running') return;
      const message = typeof reason === 'string' ? reason : String(reason);
      publish({ phase: 'error', events: snapshot.events, message });
    },
  );
}

/** Test helper: supersedes an in-flight Run and returns to idle. */
export function resetRun(): void {
  attempt += 1;
  eventBuffer = [];
  nextEvent = 0;
  publish({ phase: 'idle' });
}
