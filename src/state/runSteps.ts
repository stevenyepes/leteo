import { formatBytes } from '../lib/format';
import type {
  GateSkipReason,
  MoveStage,
  NotRunReason,
  Reconciliation,
  Step,
  StepOutcome,
} from '../lib/run';
import { describeResult } from './review';
import type { RunState, StepState } from './run';

/** The polite announcer on the Run screen changes its text at most once per this interval. */
export const RUN_ANNOUNCE_INTERVAL_MS = 1500;

/** The semantic tone a Step row is drawn in; `live` is cyan. */
export type StepTone = 'live' | 'safe' | 'error' | 'decision' | 'inert';

/** Which glyph sits in the Step row's disc. */
export type StepGlyph =
  | 'ring-dashed'
  | 'ring-spin'
  | 'check'
  | 'cross'
  | 'skip'
  | 'pause'
  | 'dash'
  | 'stop'
  | 'lock';

/** One key per distinct label on the Run screen. */
export type StepStateKey =
  | 'queued'
  | 'running'
  | 'done'
  | 'failed'
  | 'skipped'
  | 'in-use'
  | 'not-run'
  | 'stopped'
  | 'gate'
  | 'waiting';

export interface StepView {
  key: StepStateKey;
  label: string;
  tone: StepTone;
  glyph: StepGlyph;
  detail?: string;
}

function failedDetail(exitCode: number | null, signal: number | null): string {
  if (exitCode !== null) return `exit ${exitCode}`;
  if (signal !== null) return `signal ${signal}`;
  return 'could not start';
}

/** A Move stage's name at the start of a sentence. */
export const MOVE_STAGE: Record<MoveStage, string> = {
  copy: 'Copy',
  sync: 'Sync',
  verify: 'Verify',
  remove: 'Remove',
};

/**
 * What a failed or stopped Move left behind; the destination is never deleted (D267).
 * At `remove`, `rm` may have unlinked the source before it ended, so the source is
 * not promised to be kept (D269).
 */
function moveLeft(stage: MoveStage, destination: string): string {
  const source = stage === 'remove' ? 'the source may already be removed' : 'source kept';
  return `${source}; copy left at ${destination}`;
}

/** The last component of `path`, or `path` itself when it has none. */
function baseName(path: string): string {
  const trimmed = path.replace(/\/+$/, '');
  return trimmed.slice(trimmed.lastIndexOf('/') + 1) || path;
}

/** The folder holding `path`; `/` for a path directly under the root. */
function parentDir(path: string): string {
  const trimmed = path.replace(/\/+$/, '');
  const slash = trimmed.lastIndexOf('/');
  return slash > 0 ? trimmed.slice(0, slash) : '/';
}

/** "Move <file name> to <target folder>", for a Move Step. */
export function moveSummary(source: string, destination: string): string {
  return `Move ${baseName(source)} to ${parentDir(destination)}`;
}

/** Why a Gate was skipped, as the detail after "Skipped". */
export const GATE_SKIPPED: Record<GateSkipReason, string> = {
  'by-you': 'by you',
  'polkit-dismissed': 'you dismissed the polkit dialog',
  'polkit-denied': 'polkit denied or could not ask',
  'helper-missing': 'needs the installed package: leteo-bin from the AUR, or the .deb or .rpm',
  'timed-out': 'timed out waiting for your answer; nothing ran',
  stopped: 'Run stopped while waiting for your answer; nothing ran',
};

function describeNotRun(reason: NotRunReason): StepView {
  switch (reason.kind) {
    case 'depends-on':
      return {
        key: 'not-run',
        label: 'Not run',
        tone: 'inert',
        glyph: 'dash',
        detail: `depends on Step ${reason.step}`,
      };
    case 'stopped':
      return {
        key: 'not-run',
        label: 'Not run',
        tone: 'inert',
        glyph: 'dash',
        detail: 'Run stopped',
      };
    case 'gate-not-available-yet':
      // Only Runs from before Gates could run report this; kept so their outcomes still render.
      return {
        key: 'gate',
        label: 'Not available yet',
        tone: 'inert',
        glyph: 'lock',
        detail: 'Needs administrator rights; arrives in a later release.',
      };
    default: {
      const exhaustive: never = reason;
      return exhaustive;
    }
  }
}

function describeOutcome(outcome: StepOutcome): StepView {
  switch (outcome.outcome) {
    case 'done':
      return { key: 'done', label: 'Done', tone: 'safe', glyph: 'check' };
    case 'failed':
      return {
        key: 'failed',
        label: 'Failed',
        tone: 'error',
        glyph: 'cross',
        detail: failedDetail(outcome.exitCode, outcome.signal),
      };
    case 'skipped': {
      // Never the preflight's own tone: a skipped Step is inert even when the reason is an error.
      const result = describeResult(outcome.preflight);
      return {
        key: 'skipped',
        label: 'Skipped',
        tone: 'inert',
        glyph: 'skip',
        detail: result.detail ? `${result.label} · ${result.detail}` : result.label,
      };
    }
    case 'in-use':
      return {
        key: 'in-use',
        label: 'In use',
        tone: 'decision',
        glyph: 'pause',
        detail: `${outcome.comm} (PID ${outcome.pid}) in ${outcome.cwd}`,
      };
    case 'not-run':
      return describeNotRun(outcome.reason);
    case 'stopped':
      return {
        key: 'stopped',
        label: 'Stopped',
        tone: 'error',
        glyph: 'stop',
        detail: 'Stopped by you',
      };
    case 'gate-skipped':
      // A dismissed or denied polkit dialog is the user's choice, never a failure (D11).
      return {
        key: 'skipped',
        label: 'Skipped',
        tone: 'inert',
        glyph: 'skip',
        detail: GATE_SKIPPED[outcome.reason],
      };
    case 'move-failed':
      return {
        key: 'failed',
        label: 'Failed',
        tone: 'error',
        glyph: 'cross',
        detail: `${MOVE_STAGE[outcome.stage]} failed (${failedDetail(outcome.exitCode, outcome.signal)}) — ${moveLeft(outcome.stage, outcome.destination)}`,
      };
    case 'move-stopped':
      return {
        key: 'stopped',
        label: 'Stopped',
        tone: 'error',
        glyph: 'stop',
        detail: `Stopped by you during ${outcome.stage} — ${moveLeft(outcome.stage, outcome.destination)}`,
      };
    default: {
      const exhaustive: never = outcome;
      return exhaustive;
    }
  }
}

const RUN_ENDED: StepView = {
  key: 'not-run',
  label: 'Not run',
  tone: 'inert',
  glyph: 'dash',
  detail: 'Run ended before this Step',
};

/**
 * Maps a Step and its state on the Run screen to its label, tone, glyph and detail. Once
 * `runEnded` is set, a Step still queued, waiting or running never ran: the Run failed before it.
 */
export function describeStep(step: Step, state: StepState, runEnded = false): StepView {
  const moveDetail =
    step.kind.kind === 'move'
      ? { detail: moveSummary(step.kind.source, step.kind.destination) }
      : {};
  switch (state.state) {
    case 'queued':
      if (runEnded) return RUN_ENDED;
      return step.needsRoot
        ? {
            key: 'queued',
            label: 'Queued',
            tone: 'inert',
            glyph: 'lock',
            detail: 'needs admin rights',
          }
        : { key: 'queued', label: 'Queued', tone: 'inert', glyph: 'ring-dashed', ...moveDetail };
    case 'waiting':
      return runEnded
        ? RUN_ENDED
        : { key: 'waiting', label: 'Waiting on you', tone: 'decision', glyph: 'lock' };
    case 'running':
      return runEnded
        ? RUN_ENDED
        : { key: 'running', label: 'Running', tone: 'live', glyph: 'ring-spin', ...moveDetail };
    case 'finished':
      return describeOutcome(state.outcome);
    default: {
      const exhaustive: never = state;
      return exhaustive;
    }
  }
}

/**
 * The Reconciliation bar's segment widths as fractions of
 * `max(deletedBytes, gained + pending)`. Negative and null readings draw at width 0; when
 * nothing was deleted both are 0, never `NaN`.
 */
export function reconciliationShares(r: Reconciliation): { gained: number; pending: number } {
  if (r.deletedBytes <= 0) return { gained: 0, pending: 0 };
  const gained = Math.max(0, r.gainedBytes ?? 0);
  const pending = Math.max(0, r.notYetReturnedBytes ?? 0);
  const whole = Math.max(r.deletedBytes, gained + pending);
  return { gained: gained / whole, pending: pending / whole };
}

/**
 * A missing reading says so, never `0`. Gained space is signed and never clamped: a Volume
 * that lost space during the Run shows a minus.
 */
export function signedBytes(bytes: number | null): string {
  if (bytes === null) return 'not measured';
  return `${bytes >= 0 ? '+' : '−'}${formatBytes(Math.abs(bytes))}`;
}

/** The Reconciliation bar's `aria-label`: all three readings and both hints, as the panel shows them. */
export function reconciliationLabel(r: Reconciliation): string {
  const pending =
    r.notYetReturnedBytes === null ? 'not measured' : formatBytes(r.notYetReturnedBytes);
  let label = `Deleted ${formatBytes(r.deletedBytes)}; free space gained ${signedBytes(r.gainedBytes)}; not yet returned ${pending}`;
  if (r.mayStillBeSettling) label += '; may still be settling';
  if (r.mayBeCompressed) label += `; ${COMPRESSED_LABEL}`;
  return label;
}

/** The `aria-label` clause for a Run whose Deleted may count compressed data uncompressed (D219). */
export const COMPRESSED_LABEL =
  'Deleted is the uncompressed size, so part of not yet returned may be compression';

/** The Run screen's line under the Reconciliation bar when the Volume compresses (D219). */
export const COMPRESSED_NOTE =
  'This btrfs Volume compresses what it writes. Deleted is the uncompressed size and Free space gained is what the disk got back, so part of Not yet returned may be compression, not space still to come.';

/** History's hint under a Run's Steps when its Volume compressed (D219). */
export const COMPRESSED_HINT =
  'Deleted is the uncompressed size on this compressed btrfs Volume, so part of Not yet returned may be compression, not space still to come.';

/** The Run screen's status pill text. */
export type RunOutcome =
  | 'No Run yet'
  | 'Running'
  | 'Waiting on you'
  | 'Failed'
  | 'Stopped'
  | 'Incomplete'
  | 'Settling'
  | 'Finished';

/**
 * A Step outcome always wins on a done Run (Failed > Stopped > Incomplete), and an all-Done Run
 * is Finished whatever `mayStillBeSettling` says (D165). Settling now means the live btrfs wait
 * before the final reading (D275): a running Run that has a `settling` figure. A Step waiting
 * at its Gate still wins: the Run is waiting on the user.
 */
export function runOutcome(run: RunState): RunOutcome {
  switch (run.phase) {
    case 'idle':
      return 'No Run yet';
    case 'running':
      if (run.steps.some((step) => step.state === 'waiting')) return 'Waiting on you';
      return run.settling !== null ? 'Settling' : 'Running';
    case 'error':
      return 'Failed';
    case 'done': {
      const outcomes = run.report.steps.map((step) => step.outcome.outcome);
      if (outcomes.includes('failed') || outcomes.includes('move-failed')) return 'Failed';
      if (outcomes.includes('stopped') || outcomes.includes('move-stopped')) return 'Stopped';
      if (outcomes.some((outcome) => outcome !== 'done')) return 'Incomplete';
      return 'Finished';
    }
  }
}

/**
 * Whole seconds left until the final reading at `settleBy` (Unix seconds), rounded up and
 * never below 0, for the Settling pill's countdown (D275).
 */
export function settleRemainingSecs(settleBy: number, nowMs: number): number {
  return Math.max(0, Math.ceil(settleBy - nowMs / 1000));
}

/** Whether a scrolled element sits at its bottom, give or take `slack` pixels. */
export function isNearBottom(
  scrollTop: number,
  clientHeight: number,
  scrollHeight: number,
  slack = 8,
): boolean {
  return scrollHeight - scrollTop - clientHeight <= slack;
}
