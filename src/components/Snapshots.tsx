import { type ReactNode, useEffect, useMemo, useState } from 'react';
import { formatBytes, formatDate, messageOf } from '../lib/format';
import { listRuns, type RunRecord } from '../lib/history';
import type { CategoryResult, ScanItem } from '../lib/scan';
import {
  type FailedTarget,
  type ListingGate,
  type QuotaState,
  type RawFilesystem,
  snapshotListingGate,
} from '../lib/snapshots';
import type { NavId } from '../nav';
import {
  latestPinSubject,
  type PinSubject,
  pinningSnapshots,
  pinSubjectOfRun,
} from '../state/pinned';
import { useRun } from '../state/run';
import { GATE_SKIPPED } from '../state/runSteps';
import { beginScan, useScan } from '../state/scan';
import { useSelection } from '../state/selection';
import {
  authenticateListing,
  QUOTAS_INCONSISTENT,
  QUOTAS_OFF,
  QUOTAS_UNREAD,
  resetSnapshots,
  type SnapshotsState,
  skipListing,
  useSnapshots,
} from '../state/snapshots';
import { CategoryScreen } from './CategoryScreen';
import type { CategoryBadge, TableColumn } from './CategoryTable';
import { GateCard } from './GateCard';
import { LockIcon, SnapshotsIcon } from './icons';
import { MAY_PIN } from './PinnedSnapshots';
import { useReviewHost } from './ReviewHost';
import type { VolumeOption } from './VolumePicker';

interface SnapshotsProps {
  volume?: VolumeOption;
  onNavigate: (id: NavId) => void;
}

const NO_COMMANDS: readonly (readonly string[])[] = [];

const RAW_HINT = 'Without snapper, Leteo lists these subvolumes but cannot delete them.';
/** Beside a listing on a cached Scan: only the snapshots just listed may enter a Plan (D128). */
export const CACHED_REST =
  'The rest of this Volume is from its last Scan, so a Plan here holds only the snapshots just listed. Scan to plan the rest.';

// Every snapshot is the user's call, opted into one by one (D18).
function badgeFor(item: ScanItem): CategoryBadge {
  return { label: item.label, tone: 'amber' };
}

function configOf(item: ScanItem): string | null {
  return item.snapshot?.config ?? null;
}

function text(value: string | number | undefined): string {
  return value === undefined || value === '' ? '—' : String(value);
}

const COLUMNS: readonly TableColumn[] = [
  {
    heading: 'Config',
    cell: (item) => <span className="mono">{text(item.snapshot?.config)}</span>,
  },
  {
    heading: 'Number',
    cell: (item) => <span className="mono">{text(item.snapshot?.number)}</span>,
  },
  { heading: 'Type', cell: (item) => <span className="mono">{text(item.snapshot?.kind)}</span> },
  { heading: 'Date', cell: (item) => <span className="mono">{text(item.snapshot?.date)}</span> },
  { heading: 'Description', cell: (item) => text(item.snapshot?.description) },
  {
    heading: 'Cleanup',
    cell: (item) => <span className="mono">{text(item.snapshot?.cleanup)}</span>,
  },
];

// Why the sizes are hidden, or may be stale; nothing when they are shown as read.
function QuotasNote({ quotas }: { quotas: QuotaState }) {
  switch (quotas.state) {
    case 'on':
      return quotas.inconsistent ? <p className="snapshots__note">{QUOTAS_INCONSISTENT}</p> : null;
    case 'off':
      return <p className="snapshots__note">{QUOTAS_OFF}</p>;
    case 'unread':
      return <p className="snapshots__note">{QUOTAS_UNREAD}</p>;
    case 'failed':
      return (
        <div className="snapshots__note">
          <p>{QUOTAS_UNREAD}</p>
          <code className="snapshots__stderr mono">{quotas.stderr}</code>
        </div>
      );
    default: {
      const exhaustive: never = quotas;
      return exhaustive;
    }
  }
}

function exitText(status: number | null): string {
  return status === null ? '' : ` (exit status ${status})`;
}

// A config that listed nothing is said so beside the ones that did, never hidden.
function FailedConfigs({ failed }: { failed: readonly FailedTarget[] }) {
  return failed.map((entry) => (
    <div key={entry.target} className="snapshots__alert" role="alert">
      <p>
        Snapper couldn't list the <span className="mono">{entry.target}</span> config
        {exitText(entry.status)}.
      </p>
      <code className="snapshots__stderr mono">{entry.stderr}</code>
    </div>
  ));
}

// Without snapper the subvolumes are only shown: no toggle, no Will run, nothing to plan (D12).
function RawPanels({ filesystems }: { filesystems: readonly RawFilesystem[] }) {
  return (
    <>
      <p className="snapshots__note">{RAW_HINT}</p>
      {filesystems.map((filesystem) => (
        <section
          key={filesystem.uuid}
          className="category-screen__panel glass-panel snapshots-raw"
          aria-label={`Subvolumes on ${filesystem.mount}`}
        >
          <h2 className="snapshots-raw__title">
            <span className="mono">{filesystem.mount}</span>
            <span className="snapshots-raw__uuid mono">{filesystem.uuid}</span>
          </h2>
          {filesystem.listing.state === 'failed' ? (
            <div className="snapshots__alert" role="alert">
              <p>Couldn't list its subvolumes{exitText(filesystem.listing.status)}.</p>
              <code className="snapshots__stderr mono">{filesystem.listing.stderr}</code>
            </div>
          ) : filesystem.listing.subvolumes.length ? (
            <ul className="snapshots-raw__list">
              {filesystem.listing.subvolumes.map((subvolume) => (
                <li key={subvolume.id} className="snapshots-raw__row">
                  <span className="snapshots-raw__id mono">{subvolume.id}</span>
                  <span className="snapshots-raw__path mono">{subvolume.path}</span>
                </li>
              ))}
            </ul>
          ) : (
            <p className="snapshots-raw__none">No snapshot subvolumes.</p>
          )}
        </section>
      ))}
    </>
  );
}

type GateDescription =
  | { state: 'loading' }
  | { state: 'ready'; gate: ListingGate }
  | { state: 'failed'; message: string };

/*
 * The List snapshots Gate, showing the launch and every op one Authenticate runs as root, as
 * Rust describes them. Authenticate is offered only once that description has arrived.
 */
function ListingGateCard({ volumeId }: { volumeId: string }) {
  const [description, setDescription] = useState<GateDescription>({ state: 'loading' });
  useEffect(() => {
    let live = true;
    snapshotListingGate().then(
      (gate) => {
        if (live) setDescription({ state: 'ready', gate });
      },
      (error: unknown) => {
        if (live) setDescription({ state: 'failed', message: messageOf(error) });
      },
    );
    return () => {
      live = false;
    };
  }, []);

  switch (description.state) {
    case 'loading':
      return <p className="snapshots__note">Reading what root will run…</p>;
    case 'failed':
      return (
        <div className="snapshots__alert" role="alert">
          <p>Leteo couldn't read what root would run, so it cannot list snapshots.</p>
          <code className="snapshots__stderr mono">{description.message}</code>
        </div>
      );
    case 'ready':
      return (
        <GateCard
          title="List snapshots"
          launch={description.gate.launch}
          ops={description.gate.ops}
          commands={NO_COMMANDS}
          subject="listing"
          onSkip={skipListing}
          onAuthenticate={() => authenticateListing(volumeId)}
        />
      );
    default: {
      const exhaustive: never = description;
      return exhaustive;
    }
  }
}

/*
 * After a listing on a cached Scan: the one line on what still needs a Scan, a one-click Scan,
 * and a review of the selected snapshots alone, since the cached Items are not Plan input.
 */
function CachedRest({
  volumeId,
  results,
}: {
  volumeId: string;
  results: readonly CategoryResult[];
}) {
  const selection = useSelection();
  const review = useReviewHost();
  const scanning = useScan().run.phase === 'scanning';
  const chosen = results
    .flatMap((result) => result.items)
    .filter((item) => item.unavailable === null && selection.has(item.path))
    .map((item) => item.path);
  return (
    <div className="snapshots__cached" role="note">
      <p className="snapshots__note">{CACHED_REST}</p>
      <div className="snapshots__cached-actions">
        <button
          type="button"
          className="button button--secondary"
          disabled={scanning}
          onClick={() => beginScan(volumeId)}
        >
          Scan
        </button>
        <button
          type="button"
          className="button button--primary"
          disabled={chosen.length === 0 || !review.canReview}
          onClick={() => review.openPaths(chosen)}
        >
          {`Review ${chosen.length} ${chosen.length === 1 ? 'snapshot' : 'snapshots'}`}
        </button>
      </div>
    </div>
  );
}

/* The Run whose space not yet returned the listed snapshots may pin, and how much it was when
   that Run ended: a History figure can be days old. */
function PinNote({ subject }: { subject: PinSubject }) {
  return (
    <p className="snapshots__note snapshots__pin-note">
      The Run on {formatDate(Math.floor(subject.startedAtMs / 1000))} had{' '}
      <span className="mono">{formatBytes(subject.notYetReturnedBytes)}</span> not yet returned on
      this Volume when it ended; some may have come back since. Snapshots marked {MAY_PIN} were
      taken before it, of the subvolumes it deleted from.
    </p>
  );
}

// The listing in each phase before the table, or beside it once listed.
function listingPanel(
  state: SnapshotsState,
  results: readonly CategoryResult[],
  volumeId: string,
  fromCache: boolean,
  pinned: PinSubject | null,
): ReactNode {
  switch (state.phase) {
    case 'idle':
      return (
        <div className="snapshots__gate">
          <p className="snapshots__intro">
            Snapshots are listed by Leteo's helper, as root. Nothing is read until you authenticate.
          </p>
          <ListingGateCard volumeId={volumeId} />
        </div>
      );
    case 'listing':
      return (
        <section className="category-screen__panel glass-panel snapshots-listing" role="status">
          <h2 className="snapshots-listing__title">
            <LockIcon size={14} />
            Listing snapshots
          </h2>
          <p className="snapshots__note">
            Answer the polkit dialog to go on; Leteo never sees your password.
          </p>
          <p className="snapshots__note">
            No Scan or Run can start until the dialog is answered or dismissed.
          </p>
        </section>
      );
    case 'skipped':
      // Back to the Gate rather than straight to polkit: the user sees what root runs again.
      return (
        <section className="category-screen__panel glass-panel snapshots-skipped">
          <h2 className="snapshots-skipped__title">
            <SnapshotsIcon size={14} />
            List snapshots
          </h2>
          <p className="snapshots-skipped__text">Skipped — {GATE_SKIPPED[state.reason]}</p>
          <button type="button" className="button button--secondary" onClick={resetSnapshots}>
            List snapshots
          </button>
        </section>
      );
    case 'failed':
      return (
        <section className="category-screen__panel glass-panel snapshots-failed" role="alert">
          <h2>Couldn't list snapshots</h2>
          <p className="mono">{state.message}</p>
          {/* Back to the Gate, as after a skip: the user sees what root runs again. */}
          <button type="button" className="button button--primary" onClick={resetSnapshots}>
            Try again
          </button>
        </section>
      );
    case 'listed': {
      const { view } = state;
      if (view.source === 'btrfs') return <RawPanels filesystems={view.filesystems} />;
      // With no rows the empty state says so; a note about their sizes would stand alone.
      const rows = results.some((result) => result.items.length > 0);
      if (!rows && view.failed.length === 0) return null;
      return (
        <>
          <FailedConfigs failed={view.failed} />
          {rows ? <QuotasNote quotas={view.quotas} /> : null}
          {rows && pinned !== null ? <PinNote subject={pinned} /> : null}
          {rows && fromCache ? <CachedRest volumeId={volumeId} results={results} /> : null}
        </>
      );
    }
    default: {
      const exhaustive: never = state;
      return exhaustive;
    }
  }
}

/*
 * The newest Run on `volumeId` whose space not yet returned snapshots may pin: the finished Run,
 * or one History records. History is read once per Volume; a read that fails marks nothing.
 */
function usePinSubject(volumeId: string | undefined): PinSubject | null {
  const run = useRun();
  const live = useMemo(() => pinSubjectOfRun(run), [run]);
  const [records, setRecords] = useState<readonly RunRecord[]>([]);
  useEffect(() => {
    if (volumeId === undefined) return;
    let current = true;
    listRuns().then(
      (found) => {
        if (current) setRecords(Array.isArray(found) ? found : []);
      },
      (reason: unknown) => {
        console.error('[leteo] History not read for the Snapshots screen:', messageOf(reason));
      },
    );
    return () => {
      current = false;
    };
  }, [volumeId]);
  return useMemo(
    () => (volumeId === undefined ? null : latestPinSubject(live, records, volumeId)),
    [live, records, volumeId],
  );
}

/*
 * The Snapshots instance of the Category table. Nothing is listed until the user answers the
 * List snapshots Gate, offered on a Scan run this session or on a cached one: the listing is
 * placed on the Volume shown, read fresh, never on the cached report. Then the snapper snapshots
 * are amber rows, grouped by config, each with its exclusive size only when btrfs quotas are
 * already on; Leteo never turns them on. When a Run on this Volume has space not yet returned,
 * the snapshots that may pin it are marked "may pin this". Without snapper, each btrfs
 * filesystem's snapshot subvolumes are listed read-only.
 */
export function Snapshots({ volume, onNavigate }: SnapshotsProps) {
  const listing = useSnapshots();
  const { fromCache } = useScan();
  // A listing placed on another Volume is not this one's: its Gate is offered again.
  const state: SnapshotsState =
    listing.phase === 'listed' && listing.volumeId !== volume?.id ? { phase: 'idle' } : listing;
  // Rows are toggleable, so only a snapper listing shows them; never under the Gate.
  const snapper = state.phase === 'listed' && state.view.source === 'snapper' ? state.view : null;
  const showSize = snapper?.quotas.state === 'on';
  const subject = usePinSubject(volume?.id);
  const mayPin = useMemo(
    () =>
      snapper === null || subject === null
        ? null
        : new Set(
            pinningSnapshots(snapper, subject.deleted, subject, subject.startedAtMs).map(
              (item) => item.path,
            ),
          ),
    [snapper, subject],
  );
  const pinned = mayPin !== null && mayPin.size > 0 ? subject : null;
  const columns = useMemo<readonly TableColumn[]>(
    () =>
      mayPin === null || mayPin.size === 0
        ? COLUMNS
        : [
            ...COLUMNS,
            {
              heading: 'Pins',
              cell: (item) =>
                mayPin.has(item.path) ? (
                  <span className="pinned-snapshots__badge">{MAY_PIN}</span>
                ) : null,
            },
          ],
    [mayPin],
  );

  return (
    <CategoryScreen
      volume={volume}
      onNavigate={onNavigate}
      category="snapshots"
      title="Snapshots"
      emptyTitle="No snapshots found"
      emptyHint="Snapper lists no snapshots in its configs."
      noScanHint="Scan this Volume from the Overview, then list its snapshots here."
      badgeFor={badgeFor}
      badgeHeading="Kind"
      showAge={false}
      groupKeyOf={configOf}
      groupLabel="Config"
      ungroupedLabel="No config"
      showRows={snapper !== null}
      showSize={showSize}
      sizeHeading="Exclusive"
      columns={columns}
      renderExtra={(results) =>
        volume === undefined ? null : listingPanel(state, results, volume.id, fromCache, pinned)
      }
    />
  );
}
