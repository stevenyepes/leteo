import { formatBytes } from '../lib/format';
import type { MoveRequest, Plan, PreflightResult, Step, StepId, StepPreflight } from '../lib/run';
import type { ScanReport } from '../lib/scan';
import { itemKey, itemKeysOf, pathOfKey } from './itemKey';

/**
 * The cyan hint on an Item that holds a non-empty read-only folder: `rm -rf` cannot unlink
 * what such a folder holds, so the Step may stop partway. Shown in the Category table and on
 * the Step in the review sheet; the command is unchanged.
 */
export const READ_ONLY_HINT = 'Holds read-only folders, so removing it may fail partway.';

/** The paths of the Items in `report` that hold a non-empty read-only folder. */
export function readOnlyPaths(report: ScanReport | null): ReadonlySet<string> {
  const paths = new Set<string>();
  for (const category of report?.categories ?? []) {
    for (const item of category.items) if (item.readOnlyDirs) paths.add(item.path);
  }
  return paths;
}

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
    case 'tool-cleans-elsewhere':
      return {
        label: 'changed since the Scan',
        tone: 'error',
        glyph: 'changed',
        detail: `${result.path} → ${result.cleans}`,
      };
    case 'worktree-blocked':
      return {
        label: 'worktree kept',
        tone: 'decision',
        glyph: 'shield',
        detail: `${result.path} · ${result.reason}`,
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

/** `1 Item` or `N Items`. */
export function itemCountLabel(count: number): string {
  return `${count} ${count === 1 ? 'Item' : 'Items'}`;
}

/** `1 Step` or `N Steps`. */
export function stepCountLabel(count: number): string {
  return `${count} ${count === 1 ? 'Step' : 'Steps'}`;
}

/**
 * What a review of `report` would be opened with, and the Plan tray's figures: the selected
 * keys and the queued moves whose Item is in the report, in the stores' own order. A moved
 * Item counts as one Item of its scanned size, as a removed one does.
 */
export interface PlanRequest {
  /** The selection keys of the report's selected Items, in selection order. */
  paths: string[];
  /** The queued moves of the report's Items, in the order they were queued. */
  moves: MoveRequest[];
  itemCount: number;
  /** The scanned size of every selected and every moved Item. */
  bytes: number;
}

export function planRequest(
  report: ScanReport,
  selection: ReadonlySet<string>,
  queuedMoves: ReadonlyMap<string, string>,
): PlanRequest {
  const keys = itemKeysOf(report);
  const sizeByKey = new Map<string, number>();
  const sizeByPath = new Map<string, number>();
  for (const result of report.categories) {
    for (const item of result.items) {
      sizeByKey.set(itemKey(item, keys), item.sizeBytes);
      if (!sizeByPath.has(item.path)) sizeByPath.set(item.path, item.sizeBytes);
    }
  }
  let bytes = 0;
  const paths: string[] = [];
  for (const key of selection) {
    const size = sizeByKey.get(key);
    if (size === undefined) continue;
    paths.push(key);
    bytes += size;
  }
  const moves: MoveRequest[] = [];
  for (const [path, targetDir] of queuedMoves) {
    const size = sizeByPath.get(path);
    if (size === undefined) continue;
    moves.push({ path, targetDir });
    bytes += size;
  }
  return { paths, moves, itemCount: paths.length + moves.length, bytes };
}

/**
 * The selection keys and queued move paths that make up `steps`, among the ones a review
 * holds: leaving them out of the selection leaves those Steps out of the rebuilt Plan.
 *
 * A Move Step is its source's move. Any other Step is the selected keys of its Item paths.
 * When several selected Items share a path (qualified keys, see ./itemKey), only those
 * whose label is one of the Step's own labels are taken, so another Step at that path is
 * never left out with it; a Step none of them matches stays in the Plan, in plain view.
 */
export function leaveOutRequest(
  steps: readonly Step[],
  selection: readonly string[],
  moves: readonly MoveRequest[],
): { keys: string[]; movePaths: string[] } {
  const keys = new Set<string>();
  const movePaths = new Set<string>();
  for (const step of steps) {
    if (step.kind.kind === 'move') {
      const source = step.kind.source;
      if (moves.some((move) => move.path === source)) movePaths.add(source);
      continue;
    }
    const labels = new Set([step.title, ...step.title.split(', ')]);
    for (const path of new Set(step.itemPaths)) {
      const candidates = selection.filter((key) => pathOfKey(key) === path);
      const named =
        candidates.length > 1
          ? candidates.filter((key) => labels.has(key.split('\0')[2] ?? ''))
          : candidates;
      for (const key of named) keys.add(key);
    }
  }
  return { keys: [...keys], movePaths: [...movePaths] };
}

/**
 * The Steps a dry run found will not start: every result but `ok`, and `gate-asks-polkit`
 * for a Gate, which are the only ones that let a Step start.
 */
export function stepsThatWontRun(results: readonly StepPreflight[]): StepId[] {
  return results
    .filter(({ result }) => result.kind !== 'ok' && result.kind !== 'gate-asks-polkit')
    .map(({ step }) => step);
}
