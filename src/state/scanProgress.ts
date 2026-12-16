import type { FoundSoFar } from '../lib/scan';

// Display rules for a running or cancelled Scan's progress. None of this is Plan input.

/** Why Review plan is off while a cancelled Scan's partial figures are shown: never Plan input. */
export const FINISH_SCAN_REASON = 'Finish a Scan to plan.';

/** What a running Scan promises about Cancel, on the Overview, where the kept figures show. */
export const CANCEL_KEEPS_COPY =
  'If you cancel, what was found so far stays on screen, marked incomplete. Only a finished Scan can be planned.';

/** The same promise from a Category screen, which names where the kept figures show. */
export const CANCEL_KEEPS_ELSEWHERE_COPY =
  'If you cancel, what was found so far stays on the Overview, marked incomplete. Only a finished Scan can be planned.';

/** The highest share a walk still running is shown at: it is never shown done until it is. */
export const MAX_RUNNING_SHARE = 0.99;

/**
 * About how far the walk has got: `bytes` counted as a share of the Volume's `usedBytes`,
 * capped at {@link MAX_RUNNING_SHARE}, since counted bytes can differ from used ones (hard
 * links, other subvolumes, files that changed). `null` when the Volume reports no used space.
 */
export function walkShare(bytes: number, usedBytes: number): number | null {
  if (!(usedBytes > 0)) return null;
  return Math.min(Math.max(bytes, 0) / usedBytes, MAX_RUNNING_SHARE);
}

/** `share` as a whole percentage, rounded down, so it never reads 100 early. */
export function sharePercent(share: number): number {
  // The epsilon keeps a product such as 0.29 × 100 = 28.999… from reading one low.
  return Math.floor(share * 100 + 1e-9);
}

/** What the walk meter shows: its fill, and the percentage it reads against a 0–100 range. */
export interface WalkMeterView {
  /** The fill, 0 to {@link MAX_RUNNING_SHARE}. */
  share: number;
  percent: number;
  min: number;
  max: number;
  /** "about N% of used space": never more precise than the count allows. */
  text: string;
}

/** The meter for `bytes` counted of `usedBytes`; `null` when there is no share to show. */
export function walkMeterView(bytes: number, usedBytes: number): WalkMeterView | null {
  const share = walkShare(bytes, usedBytes);
  if (share === null) return null;
  const percent = sharePercent(share);
  return { share, percent, min: 0, max: 100, text: `about ${percent}% of used space` };
}

/** Elapsed time as `m:ss`, or `h:mm:ss` from an hour on. No estimate of what is left. */
export function formatElapsed(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = String(total % 60).padStart(2, '0');
  return hours > 0
    ? `${hours}:${String(minutes).padStart(2, '0')}:${seconds}`
    : `${minutes}:${seconds}`;
}

/**
 * `held` with each of `incoming` in place of the early finding with the same id, or added:
 * largest first, then by label. Returns `held` itself when `incoming` is empty.
 */
export function mergeFound(
  held: readonly FoundSoFar[],
  incoming: readonly FoundSoFar[],
): readonly FoundSoFar[] {
  if (!incoming.length) return held;
  const byId = new Map(held.map((found) => [found.id, found]));
  for (const found of incoming) byId.set(found.id, found);
  return [...byId.values()].sort(
    (a, b) => b.totalBytes - a.totalBytes || a.label.localeCompare(b.label),
  );
}
