import { invoke } from '@tauri-apps/api/core';
import type { RunRecord } from './history';

// Times are Unix seconds; durations are milliseconds.

/** How a helper run ended. */
export type AuditResult = 'ok' | 'failed' | 'refused';

/** One line of the helper's audit log: one privileged action. */
export interface AuditEntry {
  /** When the helper run started. */
  timestamp: number;
  /** The uid pkexec reported for the caller: attribution, not authentication. */
  pkexecUid: number;
  /** The op's kebab-case name; `null` when the input did not parse. */
  op: string | null;
  /** The op's arguments as compact JSON text, or the helper's truncated string verbatim. */
  args: string | null;
  /** Every command the op built, one argv each; `null` for a refusal. */
  argv: string[][] | null;
  /** One exit status per argv started; `null` = killed by a signal. */
  statuses: (number | null)[];
  /** How the helper run ended. */
  result: AuditResult;
  /** The helper's own exit code, 0 to 9. */
  exit: number;
  /** How long the helper run took. */
  durationMs: number;
  /** Why it failed or was refused; `null` when it succeeded. */
  reason: string | null;
}

/** Lists the helper's privileged actions, newest first; unreadable lines are skipped. */
export async function listPrivilegedActions(): Promise<AuditEntry[]> {
  return invoke<AuditEntry[]>('list_privileged_actions');
}

/**
 * The Run whose time window holds the entry: `startedAt <= timestamp <= endedAt`,
 * inclusive at both ends. Of several, the shortest window wins; on equal length, the
 * later start. The log is system-wide, so another uid's helper run inside a Run's
 * window still links; the UI shows the uid beside it.
 */
export function runOf(entry: AuditEntry, runs: RunRecord[]): RunRecord | undefined {
  let best: RunRecord | undefined;
  for (const run of runs) {
    if (run.startedAt > entry.timestamp || entry.timestamp > run.endedAt) continue;
    if (best === undefined) {
      best = run;
      continue;
    }
    const length = run.endedAt - run.startedAt;
    const bestLength = best.endedAt - best.startedAt;
    if (length < bestLength || (length === bestLength && run.startedAt > best.startedAt)) {
      best = run;
    }
  }
  return best;
}
