import { invoke } from '@tauri-apps/api/core';
import type { Fingerprint, Reconciliation, StepId, StepResult } from './run';

// Sizes below are bytes; times are Unix seconds.

/** The Volume a Run ran on, as it was at Run time. */
export interface RunVolume {
  /** The filesystem UUID. */
  uuid: string;
  /** The filesystem type, such as `btrfs`. */
  fsType: string;
  /** The Volume's first mount target, if it had one; shown with `fsType`. */
  mountPoint: string | null;
  /**
   * Every mount of the Volume, in findmnt order, with its btrfs subvolume. Absent or null in
   * records written before History could offer the pin check.
   */
  mounts?: RunMount[] | null;
}

/** One place the Run's Volume was mounted, as it was at Run time. */
export interface RunMount {
  /** The mount point. */
  target: string;
  /** Its btrfs subvolume; null on other filesystems. */
  subvolume: string | null;
}

/** One Step of the Plan, as shown to the user before the Run. */
export interface PlannedStep {
  step: StepId;
  /** The Step's title. */
  title: string;
  /** The exact command line shown to the user. Show verbatim; it is never run. */
  display: string;
  /** The scanned size of its Items. */
  expectedBytes: number;
  /** True when the Step is a Gate. */
  gated: boolean;
  /**
   * Where a `move` Step copies its file to; null for any other Step. Absent from records
   * written before moves.
   */
  destination?: string | null;
  /**
   * The Step's Item paths when it ended `done`, `snapper:` identifiers included; empty for any
   * other outcome. Absent or null in records written before History could offer the pin check.
   */
  deletedPaths?: string[] | null;
}

/** One finished Run as the history records it. */
export interface RunRecord {
  /** The version of the record's shape; records of any other version are never returned. */
  schemaVersion: number;
  /** Unique per record: `{startedAt}-{pid}-{n}`. */
  id: string;
  /** When the Run started. */
  startedAt: number;
  /** When the Run ended: the Reconciliation's `measuredAt`. */
  endedAt: number;
  /** The Volume the Run ran on. */
  volume: RunVolume;
  /** The fingerprint of the Plan the user reviewed. */
  fingerprint: Fingerprint;
  /** Every Step of the Plan, in Plan order. */
  plannedSteps: PlannedStep[];
  /** One result per Plan Step, in Plan order. */
  steps: StepResult[];
  /** Space deleted against space freed, measured around the Run. */
  reconciliation: Reconciliation;
  /**
   * Whether the Scan the Run was planned from reported snapper configured. Absent or null in
   * records written before History could offer the pin check.
   */
  snapperConfigured?: boolean | null;
}

/** Lists the recorded Runs, newest first; unreadable records are skipped. */
export async function listRuns(): Promise<RunRecord[]> {
  return invoke<RunRecord[]>('list_runs');
}

/**
 * How many of the Run's Steps were attempted: those that ended `done`, `failed`
 * (including a command that could not start) or `stopped`. A `gate-skipped` Step
 * never counts, whatever its reason, polkit dismissed or denied included: the helper
 * never executed.
 */
export function stepsRan(record: RunRecord): number {
  return record.steps.filter(
    ({ outcome }) =>
      outcome.outcome === 'done' || outcome.outcome === 'failed' || outcome.outcome === 'stopped',
  ).length;
}
