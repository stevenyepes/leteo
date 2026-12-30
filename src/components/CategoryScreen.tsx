import { type ReactNode, useCallback, useEffect, useId, useMemo } from 'react';
import { formatBytes, scanAgeSecs } from '../lib/format';
import type { CategoryResult, ScanItem } from '../lib/scan';
import type { NavId } from '../nav';
import { itemKeysOf } from '../state/itemKey';
import { useNow } from '../state/now';
import { beginScan, stopScan, useScan } from '../state/scan';
import { CANCEL_KEEPS_ELSEWHERE_COPY, FINISH_SCAN_REASON } from '../state/scanProgress';
import { refreshProtectedPaths, useProtectedPaths } from '../state/selection';
import {
  type AgeProps,
  type CategoryBadge,
  CategoryTable,
  type HintedFlag,
  type TableColumn,
} from './CategoryTable';
import { Header } from './Header';
import { useReviewHost } from './ReviewHost';
import type { VolumeOption } from './VolumePicker';

type CategoryScreenProps = AgeProps & {
  volume?: VolumeOption;
  /**
   * Not used by the shell since Review plan opens the review sheet in place; every screen
   * still passes it, and dropping it is a change to all of them.
   */
  onNavigate: (id: NavId) => void;
  /** The rail id whose results this screen shows, never a detector id. */
  category: NavId;
  /** The Header title, and the table's label. */
  title: string;
  emptyTitle: string;
  emptyHint: ReactNode;
  noScanHint: string;
  badgeFor: (item: ScanItem) => CategoryBadge;
  badgeHeading: string;
  /** Takes the clock the screen ticks, so a flag can age with it; must be stable. */
  flagFor?: (item: ScanItem, nowSecs: number) => string | HintedFlag | null;
  groupKeyOf: (item: ScanItem) => string | null;
  groupLabel?: string;
  ungroupedLabel?: string;
  unavailableReasonFor?: (item: ScanItem) => string | null;
  /** Whether an unavailable Item's command is for the user to run; see CategoryTable. */
  runYourself?: (item: ScanItem) => boolean;
  /** When false the table is not drawn, whatever the report holds; true by default. */
  showRows?: boolean;
  showSize?: boolean;
  sizeHeading?: string;
  /** Columns after the path; keep it module-level or memoised, as the callbacks are. */
  columns?: readonly TableColumn[];
  /** A control at the end of a row, or `null` for none; see CategoryTable. */
  rowActionFor?: (item: ScanItem) => ReactNode | null;
  /** Shown in the table's side panel after Selected; only drawn with the table. */
  aside?: ReactNode;
  /** One line of the "Not measured" list. */
  deniedCopy?: (result: CategoryResult) => string;
  /** Replaces the "Detector errors" list; only called when a result failed. */
  renderErrors?: (errored: readonly CategoryResult[]) => ReactNode;
  /** Shown after the lists and before the table; anything but null keeps the empty state away. */
  renderExtra?: (results: readonly CategoryResult[]) => ReactNode;
};

const SCANNING_REASON = 'A Scan is already running.';

export function defaultDeniedCopy(result: CategoryResult): string {
  const reason = result.denied === 'permission-denied' ? 'permission denied' : 'unreadable';
  return `${result.label} — ${reason}, so its size is not counted.`;
}

function defaultErrors(errored: readonly CategoryResult[]): ReactNode {
  return (
    <ul className="category-errors" aria-label="Detector errors">
      {errored.map((category) => (
        <li key={category.id}>
          {category.label}: {category.error}
        </li>
      ))}
    </ul>
  );
}

// Shown over the rows, which stay at full strength and selectable (Departure 19).
function StaleBanner({ volume, disabled }: { volume: VolumeOption; disabled: boolean }) {
  const reasonId = useId();
  return (
    <div className="stale-banner" role="status">
      <p className="stale-banner__text">
        This is the last Scan of <span className="mono">{volume.mountPoint}</span>, so sizes may be
        out of date.
      </p>
      <button
        type="button"
        className="button button--primary stale-banner__action"
        disabled={disabled}
        aria-describedby={disabled ? reasonId : undefined}
        onClick={() => beginScan(volume.id)}
      >
        Rescan
      </button>
      {disabled ? (
        <span id={reasonId} className="visually-hidden">
          {SCANNING_REASON}
        </span>
      ) : null}
    </div>
  );
}

/*
 * The shell every Category screen shares: the Scan in progress, its error, or the last Scan
 * of the Volume as a Category table, with what could not be measured listed above it.
 */
export function CategoryScreen({
  volume,
  category,
  title,
  emptyTitle,
  emptyHint,
  noScanHint,
  badgeFor,
  badgeHeading,
  flagFor,
  showAge,
  ageVerb,
  groupKeyOf,
  groupLabel,
  ungroupedLabel,
  unavailableReasonFor,
  runYourself,
  showRows = true,
  showSize,
  sizeHeading,
  columns,
  rowActionFor,
  aside,
  deniedCopy = defaultDeniedCopy,
  renderErrors = defaultErrors,
  renderExtra,
}: CategoryScreenProps) {
  const { run, report, staleAfterSecs } = useScan();
  const protectedPaths = useProtectedPaths();
  // Review plan opens the app's review sheet over this screen.
  const review = useReviewHost();
  // Ticks while the screen sits idle, so the ages and the stale banner keep up.
  const now = useNow();
  const nowSecs = Math.floor(now / 1000);

  // The Scan marked the paths protected when it ran; this applies the ones protected since.
  useEffect(() => {
    refreshProtectedPaths();
  }, []);

  const scanning = volume && run.phase === 'scanning' && run.volumeId === volume.id;
  const error = volume && run.phase === 'error' && run.volumeId === volume.id;
  const cancelled = volume && run.phase === 'cancelled' && run.volumeId === volume.id;
  const result = volume && report && report.volume.uuid === volume.id ? report : null;
  const results = useMemo(
    () => (result ? result.categories.filter((entry) => entry.category === category) : []),
    [result, category],
  );
  const items = useMemo(() => results.flatMap((entry) => entry.items), [results]);
  // Over the whole report: a path another Category also claims is shared here too.
  const keys = useMemo(() => (result ? itemKeysOf(result) : undefined), [result]);
  const denied = results.filter((entry) => entry.denied !== null);
  const errors = results.filter((entry) => entry.error !== null);
  const stale = result !== null && scanAgeSecs(result.scannedAt, now) > staleAfterSecs;
  const extra = renderExtra?.(results) ?? null;
  // A failed detector found nothing, which is not nothing to find: its error stands alone.
  const empty = errors.length === 0 && (extra === null || extra === false);

  const tableFlagFor = useCallback(
    (item: ScanItem) => (flagFor ? flagFor(item, nowSecs) : null),
    [flagFor, nowSecs],
  );

  return (
    <div className="category-screen">
      <Header title={title} />
      <div className="category-screen__body">
        {scanning ? (
          <section className="category-screen__panel glass-panel scan-progress">
            <div role="status">
              <h2>Scanning {volume.mountPoint}</h2>
            </div>
            <dl>
              <dt>Files</dt>
              <dd className="mono">{run.progress?.files.toLocaleString('en-US') ?? '—'}</dd>
              <dt>Bytes</dt>
              <dd className="mono">{run.progress ? formatBytes(run.progress.bytes) : '—'}</dd>
              <dt>Current path</dt>
              <dd className="mono scan-progress__path" title={run.progress?.currentPath}>
                {run.progress?.currentPath ?? '—'}
              </dd>
            </dl>
            <button type="button" className="button button--secondary" onClick={stopScan}>
              Cancel
            </button>
            <p>{CANCEL_KEEPS_ELSEWHERE_COPY}</p>
          </section>
        ) : error ? (
          <section className="category-screen__panel glass-panel" role="alert">
            <h2>Couldn't scan {volume.mountPoint}</h2>
            <p className="mono">{run.message}</p>
            <button
              type="button"
              className="button button--primary"
              onClick={() => beginScan(volume.id)}
            >
              Try again
            </button>
          </section>
        ) : volume && result ? (
          <>
            {cancelled ? <CancelledNotice volume={volume} hasReport /> : null}
            {stale ? <StaleBanner volume={volume} disabled={run.phase === 'scanning'} /> : null}
            {denied.length ? (
              <ul className="denied-list" aria-label="Not measured">
                {denied.map((entry) => (
                  <li key={entry.id}>{deniedCopy(entry)}</li>
                ))}
              </ul>
            ) : null}
            {errors.length ? renderErrors(errors) : null}
            {extra}
            {showRows && items.length ? (
              <CategoryTable
                label={title}
                items={items}
                badgeFor={badgeFor}
                badgeHeading={badgeHeading}
                flagFor={flagFor ? tableFlagFor : undefined}
                {...(showAge === false ? { showAge } : { ageVerb })}
                groupKeyOf={groupKeyOf}
                groupLabel={groupLabel}
                ungroupedLabel={ungroupedLabel}
                nowSecs={nowSecs}
                protectedPaths={protectedPaths}
                unavailableReasonFor={unavailableReasonFor}
                runYourself={runYourself}
                itemKeys={keys}
                onReviewPlan={review.disabledReason === undefined ? review.openPlan : undefined}
                reviewPlanDisabledReason={review.disabledReason}
                reviewPlanExpanded={review.open}
                planTotals={review.totals}
                showSize={showSize}
                sizeHeading={sizeHeading}
                columns={columns}
                rowActionFor={rowActionFor}
                aside={aside}
              />
            ) : empty ? (
              <section className="category-screen__panel glass-panel">
                <div className="empty-state">
                  <h2 className="empty-state__title">{emptyTitle}</h2>
                  <p className="empty-state__hint">{emptyHint}</p>
                </div>
              </section>
            ) : null}
          </>
        ) : cancelled ? (
          <CancelledNotice volume={volume} hasReport={false} />
        ) : (
          <section className="category-screen__panel glass-panel">
            <div className="empty-state">
              <h2 className="empty-state__title">No Scan yet</h2>
              <p className="empty-state__hint">{noScanHint}</p>
            </div>
          </section>
        )}
      </div>
    </div>
  );
}

/**
 * A cancelled Scan seen from a Category screen. Its partial figures are shown on the Overview
 * only; here it says so, and that only a finished Scan can be planned.
 */
function CancelledNotice({ volume, hasReport }: { volume: VolumeOption; hasReport: boolean }) {
  return (
    <section className="category-screen__panel glass-panel scan-progress--cancelled">
      <div role="status">
        <h2>Incomplete — Scan cancelled</h2>
      </div>
      <p>
        The Scan of <span className="mono">{volume.mountPoint}</span> was cancelled. What it found
        so far is on the Overview, marked incomplete.
      </p>
      <p className="scan-progress__reason">
        {hasReport
          ? 'Below is the last completed Scan, which you can still plan from.'
          : FINISH_SCAN_REASON}
      </p>
      <button type="button" className="button button--primary" onClick={() => beginScan(volume.id)}>
        Scan again
      </button>
    </section>
  );
}
