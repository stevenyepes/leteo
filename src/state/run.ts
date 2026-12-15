import { useSyncExternalStore } from 'react';
import {
  answerGate,
  type GateDecision,
  type MoveRequest,
  type Plan,
  type Reconciliation,
  type RunEvent,
  type RunReport,
  type StepId,
  type StepOutcome,
  startRun,
} from '../lib/run';
import type { Volume } from '../lib/volumes';
import { pathOfKey } from './itemKey';
import { dropMoves } from './moveQueue';
import { beginScan, getScan } from './scan';
import { markRemovedInLastRun } from './selection';

/**
 * A Step's state on the Run screen; queued, waiting and running are derived from events, not
 * sent by the backend. `waiting` is a Gate waiting on the user's decision.
 */
export type StepState =
  | { state: 'queued' }
  | { state: 'waiting'; launch: string[]; commands: string[][]; timeoutSecs: number }
  | { state: 'running' }
  | { state: 'finished'; outcome: StepOutcome; deletedBytes: number };

/** The interim figures of a `settling` event while btrfs settles after the last Step. */
export interface Settling {
  reconciliation: Reconciliation;
  /** Unix seconds by which the final reading is taken. */
  settleBy: number;
  commitSecs: number;
  /** `commitSecs` plus the margin; the most the wait lasts. */
  deadlineSecs: number;
}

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
      /** The held Scan report's Volume when the Run began; null when none was held. */
      volume: Volume | null;
      /** The held Scan report's `snapperConfigured` when the Run began; false when none was held. */
      snapperConfigured: boolean;
      steps: readonly StepState[];
      events: readonly RunEvent[];
      dropped: number;
      /** The latest `settling` event's figures; null until one arrives. Never in `events`. */
      settling: Settling | null;
    }
  | {
      phase: 'done';
      plan: Plan;
      startedAt: number;
      /** The held Scan report's Volume when the Run began; null when none was held. */
      volume: Volume | null;
      /** The held Scan report's `snapperConfigured` when the Run began; false when none was held. */
      snapperConfigured: boolean;
      steps: readonly StepState[];
      events: readonly RunEvent[];
      dropped: number;
      report: RunReport;
    }
  | {
      phase: 'error';
      plan: Plan;
      startedAt: number;
      /** The held Scan report's Volume when the Run began; null when none was held. */
      volume: Volume | null;
      /** The held Scan report's `snapperConfigured` when the Run began; false when none was held. */
      snapperConfigured: boolean;
      steps: readonly StepState[];
      events: readonly RunEvent[];
      dropped: number;
      message: string;
    };

/** The user's answer to the waiting Gate: `failed` when the IPC rejects or refuses it. */
export type GateAnswer =
  | { status: 'idle' }
  | { status: 'pending'; step: StepId; decision: GateDecision }
  | { status: 'accepted'; step: StepId; decision: GateDecision }
  | { status: 'failed'; step: StepId; decision: GateDecision; message: string };

/** The failure message when `answer_gate` resolves `false`. */
export const GATE_ANSWER_REFUSED = 'The Run is no longer waiting on this Gate.';

/** Maximum recent Run events retained across all Steps. */
export const RUN_OUTPUT_LIMIT = 200;

let snapshot: RunState = { phase: 'idle' };
const listeners = new Set<() => void>();
let attempt = 0;
let eventBuffer: RunEvent[] = [];
let nextEvent = 0;
let dropped = 0;
let stepIndex = new Map<StepId, number>();
let gateAnswer: GateAnswer = { status: 'idle' };
let answerAttempt = 0;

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
function applyEvent(
  steps: readonly StepState[],
  event: Exclude<RunEvent, { kind: 'settling' }>,
): readonly StepState[] {
  const index = stepIndex.get(event.step);
  const current = index === undefined ? undefined : steps[index];
  if (index === undefined || current === undefined) return steps;
  let next: StepState;
  if (event.kind === 'gate-waiting' && current.state === 'queued') {
    next = {
      state: 'waiting',
      launch: event.launch,
      commands: event.commands,
      timeoutSecs: event.timeoutSecs,
    };
  } else if (
    event.kind === 'step-started' &&
    (current.state === 'queued' || current.state === 'waiting')
  ) {
    next = { state: 'running' };
  } else if (event.kind === 'step-finished' && current.state !== 'finished') {
    // A Step that is never spawned, or a skipped Gate, sends step-finished without step-started.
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

function notify(): void {
  for (const listener of listeners) listener();
}

function publish(next: RunState): void {
  snapshot = next;
  notify();
}

function publishGateAnswer(next: GateAnswer): void {
  gateAnswer = next;
  notify();
}

/** Returns to idle and supersedes any answer still in flight, without notifying. */
function clearGateAnswer(): void {
  answerAttempt += 1;
  gateAnswer = { status: 'idle' };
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

export function getGateAnswer(): GateAnswer {
  return gateAnswer;
}

export function useGateAnswer(): GateAnswer {
  return useSyncExternalStore(subscribe, getGateAnswer, getGateAnswer);
}

/**
 * Sends the user's `decision` for the Gate waiting at `step`. A reply that lands after a newer
 * answer, a new waiting Gate or a new Run is ignored.
 */
export function answerGateDecision(step: StepId, decision: GateDecision): void {
  answerAttempt += 1;
  const mine = answerAttempt;
  publishGateAnswer({ status: 'pending', step, decision });
  answerGate(step, decision).then(
    (accepted) => {
      if (mine !== answerAttempt) return;
      publishGateAnswer(
        accepted
          ? { status: 'accepted', step, decision }
          : { status: 'failed', step, decision, message: GATE_ANSWER_REFUSED },
      );
    },
    (reason: unknown) => {
      if (mine !== answerAttempt) return;
      const message = typeof reason === 'string' ? reason : String(reason);
      publishGateAnswer({ status: 'failed', step, decision, message });
    },
  );
}

/**
 * Starts the Run for the reviewed selection, queued moves and Plan, checked against its
 * fingerprint. When the Run ends, the move of each Move Step that ended `done` is dropped
 * from the queue, so a second Review does not re-add it; a move whose Step failed, stopped
 * or was skipped stays queued, and so does every move of a Run that errors or is
 * superseded. Likewise each selected Item whose Steps all ended `done` is deselected and
 * marked removed in last Run (./selection) until the next Scan of its Volume; every other
 * Item stays selected. `approveGates` is the Review sheet's approval of every gated Step
 * (D285).
 */
export function beginRun(
  selection: readonly string[],
  moves: readonly MoveRequest[],
  plan: Plan,
  approveGates = false,
): void {
  if (snapshot.phase === 'running') return;
  attempt += 1;
  const mine = attempt;
  eventBuffer = [];
  nextEvent = 0;
  dropped = 0;
  stepIndex = new Map(plan.steps.map((step, index) => [step.id, index]));
  clearGateAnswer();
  // Captured once: switching Volume or replacing the Scan later leaves the Run's own unchanged.
  const held = getScan().report;
  publish({
    phase: 'running',
    plan,
    startedAt: Date.now(),
    volume: held?.volume ?? null,
    snapperConfigured: held?.snapperConfigured ?? false,
    steps: plan.steps.map((): StepState => ({ state: 'queued' })),
    events: [],
    dropped: 0,
    settling: null,
  });
  startRun(
    [...selection],
    [...moves],
    plan.fingerprint,
    (event) => {
      if (mine !== attempt || snapshot.phase !== 'running') return;
      if (event.kind === 'settling') {
        // Interim figures, not output: they never enter the window or move `dropped`.
        const { kind: _, ...settling } = event;
        publish({ ...snapshot, settling });
        return;
      }
      const events = appendEvent(event);
      if (event.kind === 'gate-waiting') clearGateAnswer();
      publish({ ...snapshot, steps: applyEvent(snapshot.steps, event), events, dropped });
    },
    approveGates,
  ).then(
    (report) => {
      if (mine !== attempt || snapshot.phase !== 'running') return;
      const { settling: _, ...ended } = snapshot;
      publish({
        ...ended,
        phase: 'done',
        steps: finalSteps(ended.steps, report),
        report,
      });
      dropMoves(movedSources(plan, report));
      if (held !== null) markRemovedInLastRun(held, removedKeys(selection, plan, report));
    },
    (reason: unknown) => {
      if (mine !== attempt || snapshot.phase !== 'running') return;
      const message = typeof reason === 'string' ? reason : String(reason);
      const { settling: _, ...ended } = snapshot;
      publish({ ...ended, phase: 'error', message });
    },
  );
}

/** The sources of `plan`'s Move Steps whose result in `report` is `done`. */
function movedSources(plan: Plan, report: RunReport): string[] {
  const done = new Set(
    report.steps.filter((result) => result.outcome.outcome === 'done').map(({ step }) => step),
  );
  return plan.steps.flatMap((step) =>
    step.kind.kind === 'move' && done.has(step.id) ? [step.kind.source] : [],
  );
}

/**
 * The keys of `selection` whose removal is done: at least one removal Step of `plan` names
 * the key's path, and every such Step ended `done` in `report`. Steps name Items by path
 * only, so Items that share a path (qualified keys) count as removed only when every Step
 * at that path is done.
 */
function removedKeys(selection: readonly string[], plan: Plan, report: RunReport): string[] {
  const done = new Set(
    report.steps.filter((result) => result.outcome.outcome === 'done').map(({ step }) => step),
  );
  // Path → whether every removal Step naming it ended done.
  const byPath = new Map<string, boolean>();
  for (const step of plan.steps) {
    if (step.kind.kind === 'move') continue;
    for (const path of step.itemPaths) {
      byPath.set(path, (byPath.get(path) ?? true) && done.has(step.id));
    }
  }
  return selection.filter((key) => byPath.get(pathOfKey(key)) === true);
}

/**
 * Starts a Scan of the Volume the ended Run was on, through beginScan, which does nothing
 * while a Scan runs. Returns that Volume's id, or null, starting nothing, while no Run has
 * ended or the Run held no Volume.
 */
export function rescanAfterRun(): string | null {
  if (snapshot.phase !== 'done' && snapshot.phase !== 'error') return null;
  const volume = snapshot.volume;
  if (volume === null) return null;
  beginScan(volume.uuid);
  return volume.uuid;
}

/** Test helper: supersedes an in-flight Run and returns to idle. */
export function resetRun(): void {
  attempt += 1;
  eventBuffer = [];
  nextEvent = 0;
  dropped = 0;
  stepIndex = new Map();
  clearGateAnswer();
  publish({ phase: 'idle' });
}
