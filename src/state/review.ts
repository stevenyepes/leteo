import { formatBytes } from '../lib/format';
import type { Plan, PreflightResult, StepPreflight } from '../lib/run';

/** The semantic tone a dry-run result is drawn in. */
export type ResultTone = 'safe' | 'inert' | 'decision' | 'error';

/** Which inline-SVG glyph sits beside the label. */
export type ResultGlyph = 'check' | 'dash' | 'pause' | 'shield' | 'lock' | 'changed';

export interface ResultView {
  label: string;
  tone: ResultTone;
  glyph: ResultGlyph;
  detail?: string;
}

export interface PlanSummary {
  stepCount: number;
  totalBytes: number;
  gatedCount: number;
  userCount: number;
}

/**
 * Summarizes the Steps the user is reviewing. A Move Step runs as the user and is never
 * counted as gated: the user approves it here, not through polkit (D262).
 */
export function summarizePlan(plan: Plan): PlanSummary {
  let totalBytes = 0;
  let gatedCount = 0;
  for (const step of plan.steps) {
    totalBytes += step.expectedBytes;
    if (step.needsRoot && step.kind.kind !== 'move') gatedCount += 1;
  }

  const stepCount = plan.steps.length;
  return { stepCount, totalBytes, gatedCount, userCount: stepCount - gatedCount };
}

/** Maps a backend preflight result to its short, semantic display value. */
export function describeResult(result: PreflightResult): ResultView {
  switch (result.kind) {
    case 'ok':
      return { label: 'ok', tone: 'safe', glyph: 'check' };
    case 'missing':
      return { label: 'missing', tone: 'inert', glyph: 'dash', detail: result.path };
    case 'in-use':
      return {
        label: 'in use',
        tone: 'decision',
        glyph: 'pause',
        detail: `PID ${result.pid} · ${result.comm}`,
      };
    case 'protected':
      return {
        label: 'protected',
        tone: 'inert',
        glyph: 'shield',
        detail:
          result.path === result.resolved ? result.path : `${result.path} → ${result.resolved}`,
      };
    case 'unreadable':
      return { label: 'unreadable', tone: 'error', glyph: 'lock', detail: result.error };
    case 'symlink':
    case 'device-changed':
    case 'device-unknown':
      return {
        label: 'changed since the Scan',
        tone: 'error',
        glyph: 'changed',
        detail: result.path,
      };
    case 'resolves-elsewhere':
      return {
        label: 'changed since the Scan',
        tone: 'error',
        glyph: 'changed',
        detail: `${result.path} → ${result.resolved}`,
      };
    case 'gate-not-available-yet':
      return { label: 'not available yet', tone: 'inert', glyph: 'lock' };
    case 'gate-asks-polkit':
      return { label: 'asks for your password through polkit', tone: 'decision', glyph: 'lock' };
    case 'gate-needs-package':
      return {
        label: 'needs the installed package: leteo-bin from the AUR, or the .deb or .rpm',
        tone: 'inert',
        glyph: 'lock',
      };
    case 'not-a-file':
      return { label: 'not a file', tone: 'error', glyph: 'changed', detail: result.path };
    case 'open-by':
      return {
        label: 'open in a program',
        tone: 'decision',
        glyph: 'pause',
        detail: `PID ${result.pid} · ${result.comm}`,
      };
    case 'destination-exists':
      // Never overwritten: the user decides what to do with the file already there.
      return {
        label: 'destination already exists',
        tone: 'decision',
        glyph: 'shield',
        detail: result.path,
      };
    case 'destination-parent-missing':
      return { label: 'target folder is gone', tone: 'inert', glyph: 'dash', detail: result.path };
    case 'destination-not-directory':
      return {
        label: 'target is not a folder',
        tone: 'error',
        glyph: 'changed',
        detail: result.path,
      };
    case 'destination-same-device':
      return {
        label: 'target is on the same Volume',
        tone: 'inert',
        glyph: 'dash',
        detail: `${result.path} · moving there frees nothing`,
      };
    case 'destination-pseudo-fs':
      // A typed folder is held to the picker's pseudo-filesystem rule (D270).
      return {
        label: 'target is not a disk Volume',
        tone: 'error',
        glyph: 'dash',
        detail: `${result.path} · is on ${result.fsType}, not a disk Volume the file would survive on`,
      };
    case 'destination-too-large':
      return {
        label: 'too large for the target',
        tone: 'error',
        glyph: 'dash',
        detail: `${result.path} · ${result.fsType} cannot hold one file of ${formatBytes(result.needed)}`,
      };
    case 'no-space':
      // `needed` excludes the headroom a move also leaves free (D266).
      return {
        label: 'not enough space',
        tone: 'error',
        glyph: 'dash',
        detail: `${result.path} · needs ${formatBytes(result.needed)} plus room to spare, ${formatBytes(result.avail)} free`,
      };
    default: {
      const exhaustive: never = result;
      return exhaustive;
    }
  }
}

/** Counts preflight results by the label the user sees. */
export function countResults(results: readonly StepPreflight[]): Record<string, number> {
  const counts: Record<string, number> = {};
  for (const { result } of results) {
    const label = describeResult(result).label;
    counts[label] = (counts[label] ?? 0) + 1;
  }
  return counts;
}
