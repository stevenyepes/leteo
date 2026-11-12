import { type JSX, useEffect, useId, useMemo, useRef, useState } from 'react';
import { formatBytes, messageOf } from '../lib/format';
import type { Plan, RunReport } from '../lib/run';
import type { ScanItem } from '../lib/scan';
import { type ListingGate, type QuotaState, snapshotListingGate } from '../lib/snapshots';
import type { Volume } from '../lib/volumes';
import {
  authenticatePinCheck,
  type PinCheckDecision,
  pinCheckFor,
  skipPinCheck,
  usePinCheck,
} from '../state/pinCheck';
import {
  deletedPaths,
  needsPinCheck,
  PIN_CHECK_TITLE,
  PINNED_NEEDS_QUOTAS,
  pinningSnapshots,
} from '../state/pinned';
import type { RunState } from '../state/run';
import { GATE_SKIPPED, type StepGlyph, type StepView } from '../state/runSteps';
import {
  QUOTAS_INCONSISTENT,
  QUOTAS_UNREAD,
  type SnapshotsState,
  useSnapshots,
} from '../state/snapshots';
import { GateCard } from './GateCard';
import { CheckIcon, CrossIcon, type IconProps, LockIcon, SkipIcon } from './icons';

interface PinnedSnapshotsProps {
  plan: Plan;
  report: RunReport;
  /** When the Run started, in epoch ms. */
  startedAt: number;
  /** The Run's Volume. */
  volume: Volume;
  /** Asks for a new Plan that removes exactly these `snapper:<config>/<n>` paths. */
  onPrune: (paths: readonly string[]) => void;
}

const MAY_PIN = 'may pin this';
const INTRO =
  'Snapper snapshots taken before this Run, of the subvolumes it deleted from, may pin the space not yet returned. Prune opens a new Plan to review.';
const NOT_LISTED =
  'Snapper did not list these snapshots, so Leteo cannot tell which may pin this space or prune them.';
const NONE_COVERING =
  'No snapper snapshot was taken before this Run of the subvolumes it deleted from.';

// Why the sizes are hidden, or may be stale; nothing when they are shown as read.
function QuotasNote({ quotas }: { quotas: QuotaState }) {
  switch (quotas.state) {
    case 'on':
      return quotas.inconsistent ? (
        <p className="pinned-snapshots__note">{QUOTAS_INCONSISTENT}</p>
      ) : null;
    case 'off':
      return <p className="pinned-snapshots__note">{PINNED_NEEDS_QUOTAS}</p>;
    case 'unread':
      return <p className="pinned-snapshots__note">{QUOTAS_UNREAD}</p>;
    case 'failed':
      return (
        <div className="pinned-snapshots__note">
          <p>{QUOTAS_UNREAD}</p>
          <code className="pinned-snapshots__stderr mono">{quotas.stderr}</code>
        </div>
      );
    default: {
      const exhaustive: never = quotas;
      return exhaustive;
    }
  }
}

// An exclusive size only when quotas are on and the reading is whole; otherwise the amber badge.
function Holds({ item, quotas }: { item: ScanItem; quotas: QuotaState }) {
  return (
    <span className="pinned-snapshots__holds">
      {quotas.state === 'on' && item.sizeComplete ? (
        <span className="mono">{formatBytes(item.sizeBytes)}</span>
      ) : (
        <span className="pinned-snapshots__badge">{MAY_PIN}</span>
      )}
    </span>
  );
}

/**
 * The snapper snapshots that may pin the space a finished Run deleted, from the listing the
 * user authenticated. Each row is amber and starts unselected (D18); the selection is the
 * panel's own, and Prune selected hands exactly those paths, in row order, to a new Plan.
 * Shows nothing until the snapshots are listed.
 */
export function PinnedSnapshots({
  plan,
  report,
  startedAt,
  volume,
  onPrune,
}: PinnedSnapshotsProps) {
  const state = useSnapshots();
  const view = state.phase === 'listed' ? state.view : null;
  const rows = useMemo(
    () =>
      view === null ? [] : pinningSnapshots(view, deletedPaths(plan, report), volume, startedAt),
    [view, plan, report, volume, startedAt],
  );
  const [selected, setSelected] = useState<ReadonlySet<string>>(() => new Set());
  const idPrefix = useId();

  if (view === null) return null;

  const notYetReturned = report.reconciliation.notYetReturnedBytes;
  // Only rows still listed and available count, so a stale choice is never pruned.
  const chosen = rows
    .filter((item) => item.unavailable === null && selected.has(item.path))
    .map((item) => item.path);

  function toggle(path: string) {
    setSelected((current) => {
      const next = new Set(current);
      if (!next.delete(path)) next.add(path);
      return next;
    });
  }

  return (
    <section
      className="glass-panel run-view__panel pinned-snapshots"
      aria-label="Pinned by snapshots"
    >
      <h2>Pinned by snapshots</h2>
      {view.source === 'btrfs' ? (
        <p className="pinned-snapshots__empty">{NOT_LISTED}</p>
      ) : rows.length === 0 ? (
        <p className="pinned-snapshots__empty">{NONE_COVERING}</p>
      ) : (
        <>
          <p className="pinned-snapshots__intro">{INTRO}</p>
          <dl className="pinned-snapshots__total">
            <dt>Not yet returned</dt>
            <dd className="mono">
              {notYetReturned === null ? 'not measured' : formatBytes(notYetReturned)}
            </dd>
          </dl>
          <QuotasNote quotas={view.quotas} />
          <ul className="pinned-snapshots__list">
            {rows.map((item, index) => {
              const isSelected = item.unavailable === null && selected.has(item.path);
              const reasonId = `${idPrefix}-reason-${index}`;
              return (
                <li key={item.path} className="pinned-snapshots__row">
                  <button
                    type="button"
                    className="pinned-snapshots__toggle"
                    aria-label={`${isSelected ? 'Exclude' : 'Include'} ${item.path}`}
                    aria-pressed={isSelected}
                    disabled={item.unavailable !== null}
                    aria-describedby={item.unavailable !== null ? reasonId : undefined}
                    onClick={() => toggle(item.path)}
                  >
                    {isSelected ? <CheckIcon /> : null}
                  </button>
                  {item.unavailable !== null ? (
                    <span id={reasonId} className="visually-hidden">
                      {item.unavailable}
                    </span>
                  ) : null}
                  <span className="pinned-snapshots__item">
                    <span className="pinned-snapshots__path mono">{item.path}</span>
                    <span className="pinned-snapshots__description">
                      {item.snapshot?.description || '—'}
                    </span>
                  </span>
                  <span className="pinned-snapshots__date mono">{item.snapshot?.date}</span>
                  <Holds item={item} quotas={view.quotas} />
                </li>
              );
            })}
          </ul>
          <div className="pinned-snapshots__actions">
            <span className="pinned-snapshots__count mono">{chosen.length} selected</span>
            <button
              type="button"
              className="button pinned-snapshots__prune"
              disabled={chosen.length === 0}
              onClick={() => onPrune(chosen)}
            >
              Prune selected
            </button>
          </div>
        </>
      )}
    </section>
  );
}

// A listing Gate runs only query ops, so its card shows no command line.
const NO_COMMANDS: readonly (readonly string[])[] = [];

// The ring-spin glyph is drawn by the disc's own border in app.css, so it has no icon.
const CHECK_GLYPHS: Partial<Record<StepGlyph, (props: IconProps) => JSX.Element>> = {
  lock: LockIcon,
  skip: SkipIcon,
  cross: CrossIcon,
  check: CheckIcon,
};

const CHECK_WAITING: StepView = {
  key: 'waiting',
  label: 'Waiting on you',
  tone: 'decision',
  glyph: 'lock',
};

/**
 * The check row's state: waiting on the user until they answer for this Run, then the listing
 * their Authenticate started. A listing reset since then waits on them again.
 */
function describeCheck(
  decision: PinCheckDecision['decision'] | null,
  listing: SnapshotsState,
): StepView {
  if (decision === null) return CHECK_WAITING;
  if (decision === 'skipped') {
    return {
      key: 'skipped',
      label: 'Skipped',
      tone: 'inert',
      glyph: 'skip',
      detail: GATE_SKIPPED['by-you'],
    };
  }
  switch (listing.phase) {
    case 'idle':
      return CHECK_WAITING;
    case 'listing':
      return {
        key: 'running',
        label: 'Running',
        tone: 'live',
        glyph: 'ring-spin',
        detail: 'Answer the polkit dialog to go on; Leteo never sees your password.',
      };
    case 'listed':
      return { key: 'done', label: 'Done', tone: 'safe', glyph: 'check' };
    case 'skipped':
      // A dismissed or denied polkit dialog is the user's choice, never a failure (D11).
      return {
        key: 'skipped',
        label: 'Skipped',
        tone: 'inert',
        glyph: 'skip',
        detail: GATE_SKIPPED[listing.reason],
      };
    case 'failed':
      return { key: 'failed', label: 'Failed', tone: 'error', glyph: 'cross' };
    default: {
      const exhaustive: never = listing;
      return exhaustive;
    }
  }
}

type GateDescription =
  | { state: 'loading' }
  | { state: 'ready'; gate: ListingGate }
  | { state: 'failed'; message: string };

/** The listing's Gate for this Run, with the launch and ops read from `snapshot_listing_gate`. */
function CheckGateCard({ startedAt, onAnswer }: { startedAt: number; onAnswer: () => void }) {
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
      return <span className="run-step__detail">Reading what root will run…</span>;
    case 'failed':
      return (
        <div role="alert">
          <span className="run-step__detail">
            Leteo couldn't read what root would run, so it cannot list snapshots.
          </span>
          <pre className="run-step__stderr mono">{description.message}</pre>
        </div>
      );
    case 'ready':
      return (
        <GateCard
          title={PIN_CHECK_TITLE}
          launch={description.gate.launch}
          ops={description.gate.ops}
          commands={NO_COMMANDS}
          subject="check"
          onAnswer={onAnswer}
          onSkip={() => skipPinCheck(startedAt)}
          onAuthenticate={() => authenticatePinCheck(startedAt)}
        />
      );
    default: {
      const exhaustive: never = description;
      return exhaustive;
    }
  }
}

function CheckRow({ startedAt }: { startedAt: number }) {
  const decision = pinCheckFor(usePinCheck(), startedAt);
  const listing = useSnapshots();
  const rowRef = useRef<HTMLLIElement>(null);
  const detailId = useId();
  const messageId = useId();
  const view = describeCheck(decision, listing);
  const Icon = CHECK_GLYPHS[view.glyph];
  const message = view.key === 'failed' && listing.phase === 'failed' ? listing.message : null;
  const describedBy = [view.detail ? detailId : null, message !== null ? messageId : null]
    .filter((id) => id !== null)
    .join(' ');
  return (
    <li
      ref={rowRef}
      // biome-ignore lint/a11y/noNoninteractiveTabindex: a keyboard stop like every Step row, so its state can be read in turn
      tabIndex={0}
      aria-label={`${PIN_CHECK_TITLE}, ${view.label}`}
      aria-describedby={describedBy || undefined}
      className={`run-step run-step--${view.key} run-step--tone-${view.tone}`}
    >
      <span aria-hidden="true" className={`run-step__disc run-step__disc--${view.glyph}`}>
        {Icon ? <Icon size={13} /> : null}
      </span>
      <div className="run-step__body">
        <span className="run-step__title">{PIN_CHECK_TITLE}</span>
        {view.detail ? (
          <span id={detailId} className="run-step__detail">
            {view.detail}
          </span>
        ) : null}
        {message !== null ? (
          <pre id={messageId} className="run-step__stderr mono">
            {message}
          </pre>
        ) : null}
        {view.key === 'waiting' ? (
          // Focus moves to the row, so it never falls to the body when the card goes.
          <CheckGateCard startedAt={startedAt} onAnswer={() => rowRef.current?.focus()} />
        ) : null}
      </div>
      <span className="run-step__badge mono">{view.label}</span>
      <span className="run-step__size mono" />
    </li>
  );
}

/**
 * The post-Run check for snapper snapshots that may pin the space not yet returned (D277), as
 * the last row of the Steps list. It is a query Gate, not a Plan Step: nothing is listed until
 * the user presses Authenticate, and it renders nothing unless `needsPinCheck(run)`.
 */
export function PinCheckRow({ run }: { run: RunState }) {
  if (run.phase !== 'done' || !needsPinCheck(run)) return null;
  return <CheckRow startedAt={run.startedAt} />;
}

/**
 * The Pinned by snapshots panel for a finished Run, shown only once this Run's check row was
 * authenticated: a listing from before it is never this Run's result.
 */
export function PinCheckPanel({
  run,
  onPrune,
}: {
  run: RunState;
  onPrune: (paths: readonly string[]) => void;
}) {
  const decision = usePinCheck();
  if (run.phase !== 'done' || run.volume === null || !needsPinCheck(run)) return null;
  if (pinCheckFor(decision, run.startedAt) !== 'authenticated') return null;
  return (
    <PinnedSnapshots
      plan={run.plan}
      report={run.report}
      startedAt={run.startedAt}
      volume={run.volume}
      onPrune={onPrune}
    />
  );
}
