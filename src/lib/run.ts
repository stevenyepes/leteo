import { Channel, invoke } from '@tauri-apps/api/core';
import type { Category, PrivilegedOp } from './scan';

// Sizes below are bytes; u64 on the Rust side, exact in a JS number below 2^53 (~9 PB).

/** A Step's 1-based position in its Plan. */
export type StepId = number;

/** The 16 lower-case hex characters that pin a reviewed Plan; a Run is checked against it. */
export type Fingerprint = string;

/** What a Step runs. Every argv runs without a shell. */
export type StepKind =
  | { kind: 'user-command'; argv: string[] }
  /** A validated op, run as root through polkit: a Gate. */
  | { kind: 'privileged'; op: PrivilegedOp };

/** One action in a Plan, covering one or more Items that run the same command. */
export interface Step {
  id: StepId;
  /** The distinct labels of the covered Items, joined by `", "`. */
  title: string;
  category: Category;
  /** The covered Items' ids in the Scan, ascending. */
  itemIds: number[];
  /** The covered Items' paths, in `itemIds` order. */
  itemPaths: string[];
  /** The exact command line shown to the user. Show verbatim; it is never run. */
  display: string;
  kind: StepKind;
  /** True exactly when `kind` is `privileged`, which makes the Step a Gate. */
  needsRoot: boolean;
  /** The covered Items' sizes summed. */
  expectedBytes: number;
  /** The Steps that must end `done` first; each comes earlier in the Plan. */
  dependsOn: StepId[];
}

/** The Steps that remove a selection of Items, in the order they run. */
export interface Plan {
  steps: Step[];
  fingerprint: Fingerprint;
}

/** Why a remove path was refused. */
export type UnsafePath =
  | 'root'
  | 'home'
  | 'home-ancestor'
  | 'mount-root'
  | 'holds-mount-point'
  | 'relative'
  | 'parent-component'
  | 'non-utf8'
  | 'missing-operand'
  | 'not-canonical';

/**
 * Why a path may not be removed: one of the Plan's refusals, a floor directory, or a
 * user-protected path.
 */
export type Protected =
  | { kind: 'unsafe'; reason: UnsafePath }
  /** The path is, is under or holds `floor`, such as `~/.ssh`. */
  | { kind: 'floor'; floor: string }
  /** The path is, is under or holds `protectedPath`, an entry of the user's protected paths. */
  | { kind: 'user'; protectedPath: string };

/** What one Step's preflight found. `ok` is the only result that lets the Step start. */
export type PreflightResult =
  | { kind: 'ok' }
  | { kind: 'missing'; path: string }
  | { kind: 'symlink'; path: string }
  /** The path now sits on another filesystem; `recorded` and `now` are device ids. */
  | { kind: 'device-changed'; path: string; recorded: number; now: number }
  | { kind: 'device-unknown'; path: string }
  | { kind: 'unreadable'; path: string; error: string }
  /** `resolved` is `path` with symlinks resolved. */
  | { kind: 'protected'; path: string; resolved: string; protected: Protected }
  /** An ancestor of `path` is now a symlink, so it resolves to `resolved`, which was never shown. */
  | { kind: 'resolves-elsewhere'; path: string; resolved: string }
  /** A process is working inside the Step's path; `cwd` is its working directory. */
  | { kind: 'in-use'; pid: number; comm: string; cwd: string }
  | { kind: 'gate-not-available-yet' };

/**
 * Why a Step never started. `depends-on` names a Step it depends on, directly or transitively,
 * that did not end `done`.
 */
export type NotRunReason =
  | { kind: 'depends-on'; step: StepId }
  | { kind: 'stopped' }
  | { kind: 'gate-not-available-yet' };

/** How one Step of a Run ended. */
export type StepOutcome =
  | { outcome: 'done' }
  /** Its command did not exit 0, or could not start; `stderrTail` holds its last stderr lines. */
  | { outcome: 'failed'; exitCode: number | null; signal: number | null; stderrTail: string[] }
  | { outcome: 'skipped'; preflight: PreflightResult }
  /** Held, not a failure: the Step can be tried again. */
  | { outcome: 'in-use'; pid: number; comm: string; cwd: string }
  | { outcome: 'not-run'; reason: NotRunReason }
  /** The user stopped the Run while the Step was running. */
  | { outcome: 'stopped' };

/** One Step's preflight result. */
export interface StepPreflight {
  step: StepId;
  result: PreflightResult;
}

/** How one Step of a Run ended, and what it deleted. */
export interface StepResult {
  step: StepId;
  outcome: StepOutcome;
  /** The scanned size of its Items when `done`, else 0. */
  deletedBytes: number;
}

/** The space one Run deleted against the space the Volume actually gained, read with df. */
export interface Reconciliation {
  /** The sum of the done Steps' `deletedBytes`. */
  deletedBytes: number;
  /** The Volume's available space before the first Step; null if it could not be read. */
  availBeforeBytes: number | null;
  /** The Volume's available space after the last Step; null if it could not be read. */
  availAfterBytes: number | null;
  /**
   * `availAfterBytes − availBeforeBytes`; negative when something else wrote to the Volume
   * during the Run. Null when either reading is null.
   */
  gainedBytes: number | null;
  /**
   * `max(0, deletedBytes − gainedBytes)`. Exceeds `deletedBytes` when `gainedBytes` is negative
   * (deleted 100, gained −10 → 110). Null when `gainedBytes` is null.
   */
  notYetReturnedBytes: number | null;
  /** When the after reading was taken, in Unix seconds. */
  measuredAt: number;
  /** True on btrfs, which returns freed space only at its next commit; the numbers may change. */
  mayStillBeSettling: boolean;
}

/** What one Run did, and its Reconciliation. */
export interface RunReport {
  /** One per Plan Step, in Plan order. */
  steps: StepResult[];
  /** Space deleted against space freed, measured around the Run. */
  reconciliation: Reconciliation;
}

/** Which pipe a Step's output line came from. */
export type OutputStream = 'stdout' | 'stderr';

/** What a running Run reports as it goes. */
export type RunEvent =
  | { kind: 'step-started'; step: StepId }
  | { kind: 'line'; step: StepId; stream: OutputStream; line: string }
  /** Lines a Step wrote past the per-Step limit, counted but not sent. */
  | { kind: 'lines-omitted'; step: StepId; count: number }
  | { kind: 'step-finished'; step: StepId; outcome: StepOutcome; deletedBytes: number };

/** Builds the Plan that removes the Items at the `selection` paths of the last Scan. */
export async function buildPlan(selection: string[]): Promise<Plan> {
  return invoke<Plan>('build_plan', { selection });
}

/**
 * Preflights every Step of the Plan for `selection`, refused unless its fingerprint is
 * `reviewedFingerprint`. A dry run: nothing runs and nothing is deleted.
 */
export async function preflight(
  selection: string[],
  reviewedFingerprint: Fingerprint,
): Promise<StepPreflight[]> {
  return invoke<StepPreflight[]>('preflight', { selection, reviewedFingerprint });
}

/**
 * Runs the Plan for `selection`, refused unless its fingerprint is `reviewedFingerprint`,
 * sending each Step's start, output lines and end to `onEvent`.
 */
export async function startRun(
  selection: string[],
  reviewedFingerprint: Fingerprint,
  onEvent: (e: RunEvent) => void,
): Promise<RunReport> {
  const channel = new Channel<RunEvent>();
  channel.onmessage = onEvent;
  return invoke<RunReport>('start_run', { selection, reviewedFingerprint, onEvent: channel });
}

/** Stops the running Run; resolves `false` when nothing runs. */
export async function stopRun(): Promise<boolean> {
  return invoke<boolean>('stop_run');
}
