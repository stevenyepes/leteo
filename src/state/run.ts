import { useSyncExternalStore } from 'react';
import {
  type Plan,
  type RunEvent,
  type RunReport,
  type StepId,
  type StepOutcome,
  startRun,
} from '../lib/run';

/** A Step's state on the Run screen; queued and running are derived, not sent by the backend. */
export type StepState =
  | { state: 'queued' }
  | { state: 'running' }
  | { state: 'finished'; outcome: StepOutcome; deletedBytes: number };

/**
 * `steps` is index-aligned with `plan.steps`; `events` is only the recent output window.
 * `dropped` counts events evicted from that window, so `events[i]` is event `dropped + i`.
 */
export type RunState =
  | { phase: 'idle' }
  | {
      phase: 'running';
      plan: Plan;
      startedAt: number;
      steps: readonly StepState[];
      events: readonly RunEvent[];
      dropped: number;
    }
  | {
      phase: 'done';
      plan: Plan;
      startedAt: number;
      steps: readonly StepState[];
      events: readonly RunEvent[];
      dropped: number;
      report: RunReport;
    }
  | {
      phase: 'error';
      plan: Plan;
      startedAt: number;
      steps: readonly StepState[];
      events: readonly RunEvent[];
      dropped: number;
      message: string;
    };

/** Maximum recent Run events retained across all Steps. */
export const RUN_OUTPUT_LIMIT = 200;

let snapshot: RunState = { phase: 'idle' };
const listeners = new Set<() => void>();
let attempt = 0;
let eventBuffer: RunEvent[] = [];
let nextEvent = 0;
let dropped = 0;
let stepIndex = new Map<StepId, number>();

function appendEvent(event: RunEvent): readonly RunEvent[] {
  if (eventBuffer.length < RUN_OUTPUT_LIMIT) {
    eventBuffer.push(event);
  } else {
    eventBuffer[nextEvent] = event;
    nextEvent = (nextEvent + 1) % RUN_OUTPUT_LIMIT;
    dropped += 1;
  }

  // Publish an immutable, chronologically ordered window for useSyncExternalStore.
  // Copying this fixed-size window stays constant per event, regardless of Run length.
  return eventBuffer.length < RUN_OUTPUT_LIMIT || nextEvent === 0
    ? eventBuffer.slice()
    : [...eventBuffer.slice(nextEvent), ...eventBuffer.slice(0, nextEvent)];
}

/** Applies `event` to `steps`, returning the same array when no Step state changes. */
function applyEvent(steps: readonly StepState[], event: RunEvent): readonly StepState[] {
  const index = stepIndex.get(event.step);
  const current = index === undefined ? undefined : steps[index];
  if (index === undefined || current === undefined) return steps;
  let next: StepState;
  if (event.kind === 'step-started' && current.state === 'queued') {
    next = { state: 'running' };
  } else if (event.kind === 'step-finished' && current.state !== 'finished') {
    // A Step that is never spawned sends step-finished without step-started.
    next = { state: 'finished', outcome: event.outcome, deletedBytes: event.deletedBytes };
  } else {
    return steps;
  }
  const updated = steps.slice();
  updated[index] = next;
  return updated;
}

/** Rebuilds `steps` from the report, which is authoritative for every Step it names. */
function finalSteps(steps: readonly StepState[], report: RunReport): readonly StepState[] {
  const updated = steps.slice();
  for (const result of report.steps) {
    const index = stepIndex.get(result.step);
    if (index === undefined) continue;
    updated[index] = {
      state: 'finished',
      outcome: result.outcome,
      deletedBytes: result.deletedBytes,
    };
  }
  return updated;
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

/** Starts the Run for the reviewed selection and Plan, checked against its fingerprint. */
export function beginRun(selection: readonly string[], plan: Plan): void {
  if (snapshot.phase === 'running') return;
  attempt += 1;
  const mine = attempt;
  eventBuffer = [];
  nextEvent = 0;
  dropped = 0;
  stepIndex = new Map(plan.steps.map((step, index) => [step.id, index]));
  publish({
    phase: 'running',
    plan,
    startedAt: Date.now(),
    steps: plan.steps.map((): StepState => ({ state: 'queued' })),
    events: [],
    dropped: 0,
  });
  startRun([...selection], plan.fingerprint, (event) => {
    if (mine !== attempt || snapshot.phase !== 'running') return;
    const events = appendEvent(event);
    publish({ ...snapshot, steps: applyEvent(snapshot.steps, event), events, dropped });
  }).then(
    (report) => {
      if (mine !== attempt || snapshot.phase !== 'running') return;
      publish({
        ...snapshot,
        phase: 'done',
        steps: finalSteps(snapshot.steps, report),
        report,
      });
    },
    (reason: unknown) => {
      if (mine !== attempt || snapshot.phase !== 'running') return;
      const message = typeof reason === 'string' ? reason : String(reason);
      publish({ ...snapshot, phase: 'error', message });
    },
  );
}

/** Test helper: supersedes an in-flight Run and returns to idle. */
export function resetRun(): void {
  attempt += 1;
  eventBuffer = [];
  nextEvent = 0;
  dropped = 0;
  stepIndex = new Map();
  publish({ phase: 'idle' });
}
