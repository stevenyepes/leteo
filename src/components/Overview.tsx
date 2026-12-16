import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { getAppInfo } from '../lib/appInfo';
import { formatBytes, formatScanAge, scanAgeSecs } from '../lib/format';
import type { FoundSoFar, ScanProgress } from '../lib/scan';
import type { Volume } from '../lib/volumes';
import type { NavId } from '../nav';
import { type ItemKeys, itemKey } from '../state/itemKey';
import { useMoves } from '../state/moves';
import { useNow } from '../state/now';
import {
  deriveOverview,
  keptNote,
  type OverviewCard,
  type OverviewData,
  type OverviewStat,
} from '../state/overview';
import { useRun } from '../state/run';
import { beginScan, stopScan, useScan } from '../state/scan';
import {
  CANCEL_KEEPS_COPY,
  FINISH_SCAN_REASON,
  formatElapsed,
  walkMeterView,
} from '../state/scanProgress';
import {
  refreshProtectedPaths,
  setCategorySelected,
  setItemsSelected,
  useKeptFromLastPlan,
  useProtectedPaths,
  useRemovedInLastRun,
  useSelection,
} from '../state/selection';
import { Header, ScanActions } from './Header';
import { CheckIcon, LockIcon, WarningIcon } from './icons';
import { useReviewHost } from './ReviewHost';
import type { VolumeOption } from './VolumePicker';

interface OverviewProps {
  volume?: VolumeOption;
  /** Every detected Volume, to tell whether a queued Move leaves the scanned one. */
  volumes?: readonly Volume[];
  onNavigate: (id: NavId) => void;
  /** Paths to open the review sheet for, such as a Step's Items after an in-use Retry. */
  reviewRequest?: readonly string[];
  /** Called once per request, whether it opened the review sheet or was dropped. */
  onReviewRequestHandled?: () => void;
}

const NO_VOLUME_REASON = 'No Volume detected yet, so there is nothing to scan.';
const SCANNING_REASON = 'A Scan is already running.';
const RUNNING_REASON = 'A Run is already running.';
const NO_SCAN_REASON = 'There is no Scan of this Volume yet.';
const NO_VOLUMES: readonly Volume[] = [];

/** Why a review request was consumed without opening the review sheet. */
type ReviewNotice = { kind: 'gone'; mountPoint: string } | { kind: 'unavailable'; reason: string };

function Stat({ stat, tone }: { stat: OverviewStat; tone?: string }) {
  return (
    <div className={`stat${tone ? ` stat--${tone}` : ''}`}>
      <div className="stat__label label">{stat.label}</div>
      <div className="stat__value mono">
        {stat.qualifier ? <span className="stat__qualifier">{stat.qualifier} </span> : null}
        {stat.value}
      </div>
      <div className="stat__hint">{stat.hint}</div>
    </div>
  );
}

function CapacityPanel({ data }: { data: OverviewData }) {
  const keptRef = useRef<HTMLSpanElement>(null);
  const reclaimRef = useRef<HTMLSpanElement>(null);
  const freeRef = useRef<HTMLSpanElement>(null);
  const { capacity, stats, notes } = data;
  const caveat = capacity.reclaimCaveat;
  const qualifier = capacity.reclaimQualifier;
  // The bar's reclaim reads as a most when snapshots or compression may keep some of it.
  const reclaim = `${qualifier ? `${qualifier} ` : ''}${formatBytes(capacity.reclaimBytes)}${caveat ? ` (${caveat})` : ''}`;

  useLayoutEffect(() => {
    keptRef.current?.style.setProperty('--share', String(capacity.keptShare));
    reclaimRef.current?.style.setProperty('--share', String(capacity.reclaimShare));
    freeRef.current?.style.setProperty('--share', String(capacity.freeShare));
  }, [capacity.keptShare, capacity.reclaimShare, capacity.freeShare]);

  return (
    <section className="capacity glass-panel" aria-label="Capacity">
      <div className="capacity__stats">
        <Stat stat={stats.freeNow} />
        <Stat stat={stats.selectedToReclaim} tone="selected" />
        <Stat stat={stats.freeAfterPlan} tone="after" />
        <Stat stat={stats.needsYourCall} tone="decision" />
      </div>
      <div className="capacity__meter">
        <div
          className="capacity__bar"
          role="img"
          aria-label={`Kept ${formatBytes(capacity.keptBytes)}, reclaim ${reclaim}, free ${formatBytes(capacity.freeBytes)}`}
        >
          <span ref={keptRef} className="capacity__segment capacity__segment--kept" />
          <span
            ref={reclaimRef}
            className={`capacity__segment capacity__segment--reclaim${caveat ? ' capacity__segment--caveat' : ''}`}
            title={caveat || qualifier ? reclaim : undefined}
          />
          <span ref={freeRef} className="capacity__segment capacity__segment--free" />
        </div>
        <div className="capacity__legend" aria-hidden="true">
          <span className="capacity__legend-item capacity__legend-item--kept">Kept</span>
          <span className="capacity__legend-item capacity__legend-item--reclaim">
            Selected to reclaim
            {qualifier ? <span className="capacity__legend-caveat">{qualifier}</span> : null}
          </span>
          <span className="capacity__legend-item capacity__legend-item--free">Free</span>
        </div>
      </div>
      {notes.length ? (
        <ul className="capacity__notes">
          {notes.map((note) => (
            <li key={note.id} className={`capacity__note capacity__note--${note.tone}`}>
              {note.text}
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}

function SnapshotNote({ onNavigate }: { onNavigate: OverviewProps['onNavigate'] }) {
  return (
    <div className="snapshot-note" role="note">
      <WarningIcon className="snapshot-note__icon" />
      <div className="snapshot-note__content">
        <div className="snapshot-note__title">Snapper snapshots can pin deleted data on btrfs</div>
        <div className="snapshot-note__body">
          Files you remove stay on disk until the snapshots that contain them are pruned, so less
          space may be freed than deleted.
        </div>
      </div>
      <button
        type="button"
        className="snapshot-note__action"
        onClick={() => onNavigate('snapshots')}
      >
        Inspect snapshots
      </button>
    </div>
  );
}

/**
 * The early findings: whole known locations sized beside the walk. Display only, so no toggle
 * and no link to a Category: a Plan is built from a completed Scan alone.
 */
function FoundSoFarList({ found, heading }: { found: readonly FoundSoFar[]; heading: string }) {
  const headingId = useId();
  if (!found.length) return null;
  return (
    <section className="found-so-far" aria-labelledby={headingId}>
      <h3 id={headingId} className="found-so-far__heading label">
        {heading}
      </h3>
      <ul className="found-so-far__list">
        {found.map((item) => (
          <li key={item.id} className="found-so-far__row">
            <span className="found-so-far__label">{item.label}</span>
            <span className="found-so-far__size mono">
              {item.sizeComplete ? '' : '≥ '}
              {formatBytes(item.totalBytes)}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** About how far the walk has got against the Volume's used space, and for how long. */
function WalkMeter({ progress }: { progress: ScanProgress | null }) {
  const fillRef = useRef<HTMLSpanElement>(null);
  const view = progress ? walkMeterView(progress.bytes, progress.usedBytes) : null;
  const share = view?.share;
  useLayoutEffect(() => {
    if (share !== undefined) fillRef.current?.style.setProperty('--share', String(share));
  }, [share]);
  if (view === null) return null;
  return (
    <div className="scan-progress__meter">
      <div
        className="scan-progress__bar"
        role="progressbar"
        aria-label="Walked so far"
        aria-valuemin={view.min}
        aria-valuemax={view.max}
        aria-valuenow={view.percent}
        aria-valuetext={view.text}
      >
        <span ref={fillRef} className="scan-progress__fill" />
      </div>
      <span className="scan-progress__share mono">{view.text}</span>
    </div>
  );
}

function ScanFigures({ progress }: { progress: ScanProgress | null }) {
  return (
    <dl>
      <dt>Elapsed</dt>
      <dd className="mono">{progress ? formatElapsed(progress.elapsedMs) : '—'}</dd>
      <dt>Files</dt>
      <dd className="mono">{progress?.files.toLocaleString('en-US') ?? '—'}</dd>
      <dt>Bytes</dt>
      <dd className="mono">{progress ? formatBytes(progress.bytes) : '—'}</dd>
      <dt>Current path</dt>
      <dd className="mono scan-progress__path" title={progress?.currentPath}>
        {progress?.currentPath ?? '—'}
      </dd>
    </dl>
  );
}

/**
 * A cancelled Scan's figures, kept and marked incomplete. They are never Plan input and never
 * cached; a completed report held from before is still shown below, as it was.
 */
function CancelledScan({
  volume,
  progress,
  found,
  hasReport,
  disabledReason,
}: {
  volume: VolumeOption;
  progress: ScanProgress | null;
  found: readonly FoundSoFar[];
  hasReport: boolean;
  disabledReason?: string;
}) {
  const headingId = useId();
  const reasonId = useId();
  const view = progress ? walkMeterView(progress.bytes, progress.usedBytes) : null;
  return (
    <section
      className="overview__panel glass-panel scan-progress scan-progress--cancelled"
      aria-labelledby={headingId}
    >
      <div role="status">
        <h2 id={headingId}>Incomplete — Scan cancelled</h2>
      </div>
      <p>
        The Scan of <span className="mono">{volume.mountPoint}</span> stopped
        {view ? ` at ${view.text}` : ''}. These figures are what it had found by then, so they are
        lower bounds.
      </p>
      <ScanFigures progress={progress} />
      <FoundSoFarList found={found} heading="Found before the cancel" />
      <p className="scan-progress__reason">
        {FINISH_SCAN_REASON}
        {hasReport ? ' Below is the last completed Scan, which you can still plan from.' : ''}
      </p>
      <div>
        <button
          type="button"
          className="button button--primary"
          disabled={Boolean(disabledReason)}
          aria-describedby={disabledReason ? reasonId : undefined}
          onClick={() => beginScan(volume.id)}
        >
          Scan {volume.mountPoint}
        </button>
        {disabledReason ? (
          <span id={reasonId} className="visually-hidden">
            {disabledReason}
          </span>
        ) : null}
      </div>
    </section>
  );
}

// Shown over the cached data, which stays as it was: a Rescan replaces it.
function StaleBanner({
  volume,
  disabledReason,
}: {
  volume: VolumeOption;
  disabledReason?: string;
}) {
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
        disabled={Boolean(disabledReason)}
        aria-describedby={disabledReason ? reasonId : undefined}
        onClick={() => beginScan(volume.id)}
      >
        Rescan
      </button>
      {disabledReason ? (
        <span id={reasonId} className="visually-hidden">
          {disabledReason}
        </span>
      ) : null}
    </div>
  );
}

function CategoryCards({
  cards,
  keys,
  selection,
  onNavigate,
}: {
  cards: OverviewCard[];
  keys: ItemKeys;
  selection: ReadonlySet<string>;
  onNavigate: OverviewProps['onNavigate'];
}) {
  return (
    <section className="category-section" aria-labelledby="category-heading">
      <div className="category-section__heading">
        <h2 id="category-heading">What can go</h2>
        <p>Safe items regenerate on their own. Amber items are yours to decide.</p>
      </div>
      <ul className="category-grid">
        {cards.map((card) => {
          const selected = card.result.items.some((item) => selection.has(itemKey(item, keys)));
          // On selects only the card's toggle set, so an Item no key names alone is never
          // pulled in; off clears every emerald Item, such an Item already selected too.
          const toggle = () =>
            card.pressed === 'true'
              ? setCategorySelected(card.result, false, keys)
              : setItemsSelected(
                  card.result.items.filter((item) =>
                    card.emeraldKeys.includes(itemKey(item, keys)),
                  ),
                  true,
                  keys,
                );
          return (
            <li
              key={card.id}
              className={`category-card${card.tone === 'decision' ? ' category-card--decision' : ''}${selected ? ' category-card--selected' : ''}`}
            >
              <div className="category-card__header">
                {card.emeraldKeys.length ? (
                  <button
                    type="button"
                    className="category-card__toggle"
                    aria-label={`${card.pressed === 'true' ? 'Exclude' : card.pressed === 'mixed' ? 'Include all of' : 'Include'} ${card.label}`}
                    aria-pressed={card.pressed}
                    onKeyDown={(event) => {
                      if (event.key === ' ') {
                        event.preventDefault();
                        event.stopPropagation();
                        toggle();
                      }
                    }}
                    onClick={toggle}
                  >
                    {card.pressed !== 'false' ? <CheckIcon /> : null}
                  </button>
                ) : null}
                <div className="category-card__content">
                  {card.tone === 'safe' ? (
                    <button
                      type="button"
                      className="category-card__open"
                      aria-label={`Open ${card.label}`}
                      onClick={() => onNavigate(card.category)}
                    >
                      {card.label}
                    </button>
                  ) : (
                    <>
                      <div className="category-card__title">{card.label}</div>
                      <button
                        type="button"
                        className="category-card__open"
                        aria-label={`Choose items in ${card.label}`}
                        onClick={() => onNavigate(card.category)}
                      >
                        Choose items
                      </button>
                    </>
                  )}
                  <div className="category-card__detail">{card.detail}</div>
                </div>
                <span className="category-card__size mono">{card.size}</span>
              </div>
              <div className="category-card__footer">
                <span className={`badge badge--${card.tone}`}>
                  {card.tone === 'safe' ? 'Safe · regenerates' : 'Your call'}
                </span>
                {card.gated ? (
                  // Privilege is its own amber mark beside the safety badge, never a recolour of it.
                  <span className="badge badge--gated">
                    <LockIcon className="badge__lock" />
                    <span className="visually-hidden">Some Items are </span>
                    gated · admin
                    <span className="visually-hidden">: they need admin rights through polkit</span>
                  </span>
                ) : null}
                {card.protectedCount ? (
                  <span className="category-card__protected">
                    <LockIcon />
                    <span className="mono">{card.protectedCount} protected</span>
                  </span>
                ) : null}
                <span className="mono category-card__command" title={card.command}>
                  {card.command}
                </span>
                {card.moreCommands ? (
                  <span className="category-card__more">and {card.moreCommands} more</span>
                ) : null}
              </div>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

export function Overview({
  volume,
  volumes = NO_VOLUMES,
  onNavigate,
  reviewRequest,
  onReviewRequestHandled,
}: OverviewProps) {
  const [version, setVersion] = useState<string>();
  // The review sheet is the host's, over every screen; the header's Plan tray opens it.
  const host = useReviewHost();
  const handledRequest = useRef<readonly string[]>(undefined);
  const [reviewNotice, setReviewNotice] = useState<ReviewNotice | null>(null);
  const { run, report, staleAfterSecs } = useScan();
  const activeRun = useRun();
  const selection = useSelection();
  const protectedPaths = useProtectedPaths();
  const keptChoices = keptNote(useKeptFromLastPlan());
  const removed = useRemovedInLastRun();
  const moves = useMoves();
  // Ticks while the Overview sits idle, so the age and the stale banner keep up.
  const now = useNow();
  const scanReasonId = useId();

  // Opening a review, from here or the tray, answers any notice about a dropped request.
  useEffect(() => {
    if (host.open) setReviewNotice(null);
  }, [host.open]);

  // The Scan marked the paths protected when it ran; this applies the ones protected since.
  useEffect(() => {
    refreshProtectedPaths();
  }, []);

  useEffect(() => {
    let active = true;
    getAppInfo().then(
      (info) => {
        if (active) setVersion(info.version);
      },
      () => {
        // No backend: leave the version empty rather than show a guess.
      },
    );
    return () => {
      active = false;
    };
  }, []);

  const disabledReason = !volume
    ? NO_VOLUME_REASON
    : run.phase === 'scanning'
      ? SCANNING_REASON
      : undefined;
  const scanning = volume && run.phase === 'scanning' && run.volumeId === volume.id;
  const cancelled = volume && run.phase === 'cancelled' && run.volumeId === volume.id;
  const error = volume && run.phase === 'error' && run.volumeId === volume.id;
  const result = volume && report && report.volume.uuid === volume.id;
  const data = result
    ? deriveOverview(
        report,
        selection,
        protectedPaths,
        removed?.volume === report.volume.uuid ? removed.keys : undefined,
        { moves, volumes },
      )
    : null;
  const reportItemPaths = result
    ? new Set(report.categories.flatMap((category) => category.items.map((item) => item.path)))
    : null;
  const age = report ? scanAgeSecs(report.scannedAt, now) : null;

  // Declared before the request effect, so a request handled in the same commit keeps its notice.
  useEffect(() => {
    if (run.phase === 'scanning') setReviewNotice(null);
  }, [run.phase]);

  // A request is consumed once: it opens the review sheet for its paths still in this Scan, or is
  // dropped with a notice saying why. Either way the user still has to press Start run.
  useEffect(() => {
    if (!reviewRequest || handledRequest.current === reviewRequest) return;
    handledRequest.current = reviewRequest;
    const paths = reviewRequest.filter((path) => reportItemPaths?.has(path));
    if (host.canReview && paths.length) {
      host.openPaths(paths);
    } else if (volume && reportItemPaths && !paths.length) {
      setReviewNotice({ kind: 'gone', mountPoint: volume.mountPoint });
    } else {
      setReviewNotice({
        kind: 'unavailable',
        reason: !volume
          ? NO_VOLUME_REASON
          : run.phase === 'scanning'
            ? SCANNING_REASON
            : activeRun.phase === 'running'
              ? RUNNING_REASON
              : NO_SCAN_REASON,
      });
    }
    onReviewRequestHandled?.();
  });

  return (
    <div className="overview">
      <div className="overview__content">
        <Header
          title="Overview"
          version={version}
          actions={
            <ScanActions
              onRescan={volume ? () => beginScan(volume.id) : undefined}
              rescanDisabledReason={disabledReason}
            />
          }
        />
        <div className="overview__body">
          {reviewNotice ? (
            <section className="overview__panel glass-panel" role="status">
              {reviewNotice.kind === 'gone' ? (
                <p>
                  Those paths are no longer in this Scan of{' '}
                  <span className="mono">{reviewNotice.mountPoint}</span>, so there is nothing to
                  review again.
                </p>
              ) : (
                <p>{reviewNotice.reason} Review is not available right now.</p>
              )}
            </section>
          ) : null}
          {cancelled ? (
            <CancelledScan
              volume={volume}
              progress={run.progress}
              found={run.found}
              hasReport={Boolean(data)}
              disabledReason={disabledReason}
            />
          ) : null}
          {scanning ? (
            <section className="overview__panel glass-panel scan-progress">
              <div role="status">
                <h2>Scanning {volume.mountPoint}</h2>
              </div>
              <WalkMeter progress={run.progress} />
              <ScanFigures progress={run.progress} />
              <FoundSoFarList found={run.found} heading="Found so far" />
              {run.found.length ? (
                <p className="scan-progress__note">
                  Measured at the known locations while the walk goes on. The finished Scan replaces
                  these figures.
                </p>
              ) : null}
              <button type="button" className="button button--secondary" onClick={stopScan}>
                Cancel
              </button>
              <p>{CANCEL_KEEPS_COPY}</p>
            </section>
          ) : error ? (
            <section className="overview__panel glass-panel" role="alert">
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
          ) : data && volume && report && age !== null ? (
            <>
              <p className="scan-age mono">Scanned {formatScanAge(age)}</p>
              {keptChoices ? <p className="kept-note">{keptChoices}</p> : null}
              {age > staleAfterSecs ? (
                <StaleBanner volume={volume} disabledReason={disabledReason} />
              ) : null}
              <CapacityPanel data={data} />
              {report?.volume.fsType === 'btrfs' && report?.snapperConfigured === true ? (
                <SnapshotNote onNavigate={onNavigate} />
              ) : null}
              {data.cards.length ? (
                <CategoryCards
                  cards={data.cards}
                  keys={data.keys}
                  selection={selection}
                  onNavigate={onNavigate}
                />
              ) : (
                <section className="overview__panel glass-panel">
                  <div className="empty-state">
                    <h2 className="empty-state__title">Nothing to reclaim here</h2>
                    <p className="empty-state__hint">
                      No reclaimable space was found on{' '}
                      <span className="mono">{volume.mountPoint}</span>.
                    </p>
                  </div>
                </section>
              )}
              {data.errors.length ? (
                <ul className="category-errors">
                  {data.errors.map(({ id, label, error }) => (
                    <li key={id}>
                      {label}: {error}
                    </li>
                  ))}
                </ul>
              ) : null}
              {report.denied.length ? (
                <section aria-label={data.deniedHeading}>
                  <h2>{data.deniedHeading}</h2>
                  <p>Their size is not counted.</p>
                  <ul className="denied-list">
                    {report.denied.map((denied) => (
                      <li key={denied.path}>
                        <span className="mono">{denied.path}</span> —{' '}
                        {denied.reason === 'permission-denied' ? 'permission denied' : 'unreadable'}
                      </li>
                    ))}
                  </ul>
                </section>
              ) : null}
            </>
          ) : cancelled ? null : (
            <section className="overview__panel glass-panel">
              <div className="empty-state">
                <h2 className="empty-state__title">No Scan yet</h2>
                <p className="empty-state__hint">
                  Leteo reads one Volume and changes nothing until you approve a Plan.
                </p>
                <button
                  type="button"
                  className="button button--primary"
                  disabled={Boolean(disabledReason)}
                  aria-describedby={disabledReason ? scanReasonId : undefined}
                  onClick={volume ? () => beginScan(volume.id) : undefined}
                >
                  Scan{volume ? ` ${volume.mountPoint}` : ''}
                </button>
                {disabledReason ? (
                  <span id={scanReasonId} className="visually-hidden">
                    {disabledReason}
                  </span>
                ) : null}
                <p className="empty-state__hint">
                  Stays on this Volume and never follows symlinks.
                </p>
              </div>
            </section>
          )}
        </div>
      </div>
    </div>
  );
}
