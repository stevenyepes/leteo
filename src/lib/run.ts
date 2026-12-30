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
  /** Several argvs run as the user in order, each only once the one before exits 0. */
  | { kind: 'user-commands'; argvs: string[][] }
  /** A validated op, run as root through polkit: a Gate. */
  | { kind: 'privileged'; op: PrivilegedOp }
  /**
   * Copies `source` to `destination`, syncs it, verifies it byte for byte, then removes
   * `source`: the four pinned `argvs`, in order, run as the user (D264). Not a Gate.
   */
  | { kind: 'move'; source: string; destination: string; argvs: string[][] };

/** One stage of a Move Step, in the order they run (D264). */
export type MoveStage = 'copy' | 'sync' | 'verify' | 'remove';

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
  | 'not-canonical'
  | 'shell-syntax';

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

/**
 * What one Step's preflight found. Only `ok`, and `gate-asks-polkit` for a Gate, let the Step
 * start.
 */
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
  /**
   * The Step's command names no path, and its tool, asked again, would now clean `cleans`
   * instead of `path`, the one that was shown.
   */
  | { kind: 'tool-cleans-elsewhere'; path: string; cleans: string }
  /**
   * The agent worktree at `path` changed since the review: git would now refuse to remove it,
   * or it holds something the user was not shown. `reason` says which.
   */
  | { kind: 'worktree-blocked'; path: string; reason: string }
  /** A process is working inside the Step's path; `cwd` is its working directory. */
  | { kind: 'in-use'; pid: number; comm: string; cwd: string }
  /** No longer produced; kept so older Runs still read. */
  | { kind: 'gate-not-available-yet' }
  /** A Gate whose helper is installed: the Run asks polkit when it reaches the Step. */
  | { kind: 'gate-asks-polkit' }
  /** A Gate whose helper is not installed, so the Run can only skip it. */
  | { kind: 'gate-needs-package' }
  /** A Move Step's source is not a regular file; only a file is moved. */
  | { kind: 'not-a-file'; path: string }
  /** A process holds `path` open: a Move Step's source, or one file the Step removes. */
  | { kind: 'open-by'; path: string; pid: number; comm: string }
  /** A Move Step's destination already exists; it is never overwritten. */
  | { kind: 'destination-exists'; path: string }
  /** A Move Step's target folder is gone; the Run never creates it (D265). */
  | { kind: 'destination-parent-missing'; path: string }
  /** A Move Step's target folder is not a directory. */
  | { kind: 'destination-not-directory'; path: string }
  /** A Move Step's target folder is on the source's filesystem, so moving there frees nothing. */
  | { kind: 'destination-same-device'; path: string }
  /**
   * The target folder is on an `fsType` pseudo filesystem, such as `tmpfs` or a `fuse.*`
   * mount, that the move target picker leaves out (D270).
   */
  | { kind: 'destination-pseudo-fs'; path: string; fsType: string }
  /**
   * The source, `needed` bytes, is larger than the target folder's `fsType` filesystem can
   * hold in one file (D266).
   */
  | { kind: 'destination-too-large'; path: string; needed: number; fsType: string }
  /**
   * The source, `needed` bytes, does not fit in the `avail` bytes free at the target folder
   * with the headroom left over; `needed` excludes the headroom (D266).
   */
  | { kind: 'no-space'; path: string; needed: number; avail: number };

/**
 * Why a Step never started. `depends-on` names a Step it depends on, directly or transitively,
 * that did not end `done`.
 */
export type NotRunReason =
  { kind: 'depends-on'; step: StepId } | { kind: 'stopped' } | { kind: 'gate-not-available-yet' };

/**
 * Why a Gate did not run: the user chose Skip, dismissed or was denied the polkit dialog, the
 * helper is not installed, no answer came before the wait timed out, or the user stopped the
 * Run while the Gate waited.
 */
export type GateSkipReason =
  'by-you' | 'polkit-dismissed' | 'polkit-denied' | 'helper-missing' | 'timed-out' | 'stopped';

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
  | { outcome: 'stopped' }
  /** A Gate that did not run; not a failure. */
  | { outcome: 'gate-skipped'; reason: GateSkipReason }
  /**
   * A Move Step's command at `stage` did not exit 0, or could not start. The source is kept;
   * `destination`, which may hold a partial copy, is left for the user, never deleted (D267).
   */
  | {
      outcome: 'move-failed';
      stage: MoveStage;
      exitCode: number | null;
      signal: number | null;
      stderrTail: string[];
      destination: string;
    }
  /**
   * The user stopped the Run during a Move Step's `stage`. The source is kept; `destination`
   * is left for the user, never deleted (D267).
   */
  | { outcome: 'move-stopped'; stage: MoveStage; destination: string };

/** One Step's preflight result. */
export interface StepPreflight {
  step: StepId;
  result: PreflightResult;
}

/** How one Step of a Run ended, and what it deleted. */
export interface StepResult {
  step: StepId;
  outcome: StepOutcome;
  /**
   * The scanned size of its Items when `done`. A removal that ended `failed` or `stopped` counts
   * what it removed before it ended, measured as that size less what it left; 0 when that could
   * not be measured, and for every other outcome (D307).
   */
  deletedBytes: number;
}

/** One process holding open files a Run deleted. */
export interface HeldOpen {
  pid: number;
  /** The process's name; empty when it could not be read. */
  process: string;
  /** The distinct deleted files it holds: about what closing it frees. */
  bytes: number;
}

/** Which cause of Not yet returned a `GapCause` names, with its details. */
export type GapCauseKind =
  /** A Stop cut the btrfs settle wait short; the next commit may still return space. */
  | { cause: 'settling' }
  /** Deleted files running processes still hold open; `uninspectedProcesses` could not be read. */
  | { cause: 'open-files'; processes: HeldOpen[]; uninspectedProcesses: number }
  /**
   * btrfs snapper snapshots taken before the Run may still reference what it deleted:
   * `atMostBytes` at most, what it deleted from subvolumes snapper snapshots; null when that is
   * not known, and missing in records written before it was measured.
   */
  | { cause: 'snapshots'; atMostBytes?: number | null }
  /** The Volume compresses: Deleted is the uncompressed size, so part was never on disk. */
  | { cause: 'compression' }
  /** Other programs wrote at least `writtenBytes` more than the Run freed while it ran. */
  | { cause: 'other-writers'; writtenBytes: number }
  /** What no measured cause accounts for. */
  | { cause: 'unexplained' };

/** One cause of a Run's Not yet returned. */
export type GapCause = GapCauseKind & {
  /** The part of Not yet returned it accounts for; null when that cannot be measured. */
  bytes: number | null;
  /** Whether it comes back with nothing more than waiting or closing a program. */
  returnsOnItsOwn: boolean;
};

/** The space one Run deleted against the space the Volume actually gained, read with df. */
export interface Reconciliation {
  /** The sum of the Steps' `deletedBytes`. */
  deletedBytes: number;
  /**
   * The expected bytes of the `move` Steps that ended `done`, already counted in
   * `deletedBytes`. The Reconciliation measures only the source Volume, never a destination.
   * 0 in records written before moves.
   */
  movedBytes: number;
  /** The Volume's available space before the first Step; null if it could not be read. */
  availBeforeBytes: number | null;
  /** The Volume's available space after the last Step; null if it could not be read. */
  availAfterBytes: number | null;
  /**
   * The Volume's used space before the first Step, read with the same df as
   * `availBeforeBytes`; null if it could not be read or the record predates it.
   */
  usedBeforeBytes?: number | null;
  /** The Volume's used space after the last Step, as `usedBeforeBytes`. */
  usedAfterBytes?: number | null;
  /**
   * `usedBeforeBytes − usedAfterBytes`, which a full ext4's reserved blocks never clamp; negative
   * when something else wrote more than the Run freed. Null when either reading is null. Records
   * from before used was read hold `availAfterBytes − availBeforeBytes`.
   */
  gainedBytes: number | null;
  /**
   * `deletedBytes − gainedBytes`, clamped to `0..deletedBytes`. Null when `gainedBytes` is null.
   * Older records may exceed `deletedBytes` (deleted 100, gained −10 → 110).
   */
  notYetReturnedBytes: number | null;
  /** `−gainedBytes` when it is negative, else 0: written by others beyond what was freed. */
  otherWritesBytes?: number;
  /** When the after reading was taken, in Unix seconds. */
  measuredAt: number;
  /**
   * True when the numbers were published before btrfs settled: on btrfs with something
   * deleted, a Stop cut the settle wait short or skipped it, so free space may still change at
   * the next commit. Records written before the settle wait are true for every btrfs Run.
   * False when the Volume does not settle, nothing was deleted, or the wait completed. Interim
   * `settling` events always carry true.
   */
  mayStillBeSettling: boolean;
  /**
   * True on btrfs when a mount the Run read compresses what it writes (`compress=`,
   * `compress-force=`): `deletedBytes` is the uncompressed size, so part of
   * `notYetReturnedBytes` may never have been on disk. False in records written before it.
   */
  mayBeCompressed: boolean;
  /**
   * Why Not yet returned has not come back, cause by cause; comes-back-on-its-own causes first.
   * Empty when nothing is missing, while btrfs settles, and in records from before it.
   */
  gapCauses?: GapCause[];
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
  | { kind: 'step-finished'; step: StepId; outcome: StepOutcome; deletedBytes: number }
  /**
   * A Gate waits on the user's decision. `launch` is the argv that starts the helper as root;
   * `commands` are the argvs the helper runs for the Step's op. Sent only when the helper is
   * installed: without it the Gate finishes `gate-skipped` (`helper-missing`) without waiting.
   * Unanswered for `timeoutSecs`, the Gate finishes `gate-skipped` (`timed-out`), nothing run.
   */
  | {
      kind: 'gate-waiting';
      step: StepId;
      launch: string[];
      commands: string[][];
      timeoutSecs: number;
    }
  /**
   * Every Step is over and btrfs is settling: interim figures from the latest good df reading,
   * sent again after each re-read until the final reading. `settleBy` is the Unix second of the
   * final reading (the deadline); `deadlineSecs` is `commitSecs` plus the margin.
   */
  | {
      kind: 'settling';
      reconciliation: Reconciliation;
      settleBy: number;
      commitSecs: number;
      deadlineSecs: number;
    };

/** What the user chose for the Gate a Run waits on. */
export type GateDecision = 'skip' | 'authenticate';

/** A move the user asked for: the Item at `path` in the last Scan, copied into `targetDir`. */
export interface MoveRequest {
  path: string;
  targetDir: string;
}

/**
 * Builds the Plan that removes the Items at the `selection` paths of the last Scan and
 * moves those of `moves`.
 */
export async function buildPlan(selection: string[], moves: MoveRequest[] = []): Promise<Plan> {
  return invoke<Plan>('build_plan', { selection, moves });
}

/**
 * Preflights every Step of the Plan for `selection` and `moves`, refused unless its
 * fingerprint is `reviewedFingerprint`. A dry run: nothing runs and nothing is deleted.
 */
export async function preflight(
  selection: string[],
  moves: MoveRequest[],
  reviewedFingerprint: Fingerprint,
): Promise<StepPreflight[]> {
  return invoke<StepPreflight[]>('preflight', { selection, moves, reviewedFingerprint });
}

/**
 * Runs the Plan for `selection` and `moves`, refused unless its fingerprint is
 * `reviewedFingerprint`, sending each Step's start, output lines and end to `onEvent`.
 * With `approveGates`, the user approved every gated Step on the Review sheet: each one
 * launches without a Gate card until a polkit dialog is dismissed or denied (D285).
 */
export async function startRun(
  selection: string[],
  moves: MoveRequest[],
  reviewedFingerprint: Fingerprint,
  onEvent: (e: RunEvent) => void,
  approveGates = false,
): Promise<RunReport> {
  const channel = new Channel<RunEvent>();
  channel.onmessage = onEvent;
  return invoke<RunReport>('start_run', {
    selection,
    moves,
    reviewedFingerprint,
    approveGates,
    onEvent: channel,
  });
}

/** Stops the running Run; resolves `false` when nothing runs. */
export async function stopRun(): Promise<boolean> {
  return invoke<boolean>('stop_run');
}

/**
 * Answers the Gate the running Run waits on at Step `step`. Carries only the Step id and the
 * decision; what runs as root comes from the reviewed Plan. Resolves `false` when the answer
 * is refused: no Run waits on that Step, a Stop is pending, it was already answered, or
 * `authenticate` was sent while the helper is not installed. Rejects with a string when `step` is not a Step id.
 */
export async function answerGate(step: StepId, decision: GateDecision): Promise<boolean> {
  return invoke<boolean>('answer_gate', { step, decision });
}
