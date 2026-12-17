import {
  type FocusEvent,
  type JSX,
  type KeyboardEvent,
  memo,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from 'react';
import { formatBytes } from '../lib/format';
import { type GapCause, type Reconciliation, type RunEvent, type Step, stopRun } from '../lib/run';
import type { PrivilegedOp } from '../lib/scan';
import { useNow } from '../state/now';
import { needsPinCheck } from '../state/pinned';
import {
  answerGateDecision,
  RUN_OUTPUT_LIMIT,
  rescanAfterRun,
  type Settling,
  type StepState,
  useGateAnswer,
  useRun,
} from '../state/run';
import {
  COMPRESSED_NOTE,
  describeStep,
  GAP_SUMMARY,
  gapCauseView,
  isNearBottom,
  RUN_ANNOUNCE_INTERVAL_MS,
  reconciliationLabel,
  reconciliationShares,
  runOutcome,
  type StepGlyph,
  settleRemainingSecs,
  signedBytes,
} from '../state/runSteps';
import { useScan } from '../state/scan';
import { GateCard } from './GateCard';
import { Header } from './Header';
import {
  CheckIcon,
  CrossIcon,
  DashIcon,
  type IconProps,
  LockIcon,
  PauseIcon,
  SkipIcon,
  StopIcon,
} from './icons';
import { PinCheckPanel, PinCheckRow } from './PinnedSnapshots';

// The two rings are drawn by the disc's own border in app.css, so they have no icon.
const GLYPH_ICONS = {
  'ring-dashed': null,
  'ring-spin': null,
  check: CheckIcon,
  cross: CrossIcon,
  skip: SkipIcon,
  pause: PauseIcon,
  dash: DashIcon,
  stop: StopIcon,
  lock: LockIcon,
} satisfies Record<StepGlyph, ((props: IconProps) => JSX.Element) | null>;

// The backend Run holds the Scan slot, so a new review cannot start until the Run has ended.
const RETRY_RUNNING_REASON = 'Retry is available once the Run has ended.';

// A gated Step that is not privileged sends no op, so its card shows no op line.
const NO_OPS: readonly PrivilegedOp[] = [];

const STOP_REQUESTED = 'Stop requested. Waiting for the current Step to finish.';
// A Stop never signals a launched Gate (D174): only the polkit dialog cancels it.
// It cannot tell whether the dialog is still open or the helper already runs, so it says both.
const STOP_REQUESTED_GATE =
  'Stop requested. If the polkit dialog is still open, dismiss it to cancel this Step. Once you authenticate, it runs as root and the Run stops after it.';
const GATE_RUNNING_NOTE =
  'Complete or dismiss the polkit dialog if it is open. A Stop does not cancel this Step.';

/** One event of the output window as a line of the well; a finished or waiting Step adds none. */
const OutputLine = memo(function OutputLine({
  event,
  steps,
}: {
  event: RunEvent;
  steps: readonly Step[];
}) {
  switch (event.kind) {
    case 'step-started': {
      const display = steps.find((step) => step.id === event.step)?.display ?? `Step ${event.step}`;
      return (
        <div className="run-output__line run-output__line--command">
          <span className="run-output__prompt">$</span> {display}
        </div>
      );
    }
    case 'line':
      return (
        <div className={`run-output__line run-output__line--${event.stream}`}>
          {event.stream === 'stderr' ? <span className="visually-hidden">stderr: </span> : null}
          {event.line}
        </div>
      );
    case 'lines-omitted':
      return (
        <div className="run-output__line run-output__note">{event.count} output lines omitted</div>
      );
    case 'step-finished':
    case 'gate-waiting':
      return null;
  }
});

/** The latest output line as the announcer reads it, or null before any line. */
function latestLine(events: readonly RunEvent[]): string | null {
  for (let index = events.length - 1; index >= 0; index -= 1) {
    const event = events[index];
    if (event?.kind === 'line') return `Step ${event.step}: ${event.line}`;
  }
  return null;
}

/** What the announcer says when a Gate starts waiting, keyed by its sequence number in the Run. */
function latestGate(
  events: readonly RunEvent[],
  dropped: number,
  steps: readonly Step[],
): { sequence: number; text: string } | null {
  for (let index = events.length - 1; index >= 0; index -= 1) {
    const event = events[index];
    if (event?.kind !== 'gate-waiting') continue;
    const title = steps.find((step) => step.id === event.step)?.title ?? `Step ${event.step}`;
    return { sequence: dropped + index, text: `${title}: waiting on you. Skip or Authenticate.` };
  }
  return null;
}

/** The first line still visible at the top of the well, with where it was laid out. */
interface ScrollAnchor {
  line: HTMLElement;
  offsetTop: number;
}

function findAnchor(well: HTMLElement): ScrollAnchor | null {
  for (const line of well.children) {
    if (line instanceof HTMLElement && line.offsetTop + line.offsetHeight > well.scrollTop) {
      return { line, offsetTop: line.offsetTop };
    }
  }
  return null;
}

/**
 * The output window in a cyan mono well. The well is not a live region: a hidden sibling
 * announces the latest line at most once per `RUN_ANNOUNCE_INTERVAL_MS`. New lines keep the
 * well at its bottom unless the user has scrolled up; then the line they were reading is held
 * in place by hand, because WebKitGTK does not reliably support CSS scroll anchoring.
 * A Gate that starts waiting is announced at once, ahead of any line still pending.
 */
function OutputWell({
  events,
  dropped,
  steps,
  running,
}: {
  events: readonly RunEvent[];
  dropped: number;
  steps: readonly Step[];
  running: boolean;
}) {
  const wellRef = useRef<HTMLElement>(null);
  const followRef = useRef(true);
  const anchorRef = useRef<ScrollAnchor | null>(null);
  const latest = latestLine(events);
  const latestRef = useRef(latest);
  const timerRef = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const [announcement, setAnnouncement] = useState('');
  const gate = latestGate(events, dropped, steps);
  const gateSequence = gate?.sequence ?? null;
  const gateText = gate?.text ?? null;

  useLayoutEffect(() => {
    const well = wellRef.current;
    if (!well) return;
    if (followRef.current) {
      if (events.length > 0) well.scrollTop = well.scrollHeight;
      return;
    }
    // Lines evicted above the reader shift theirs up; scroll back by the same amount.
    const anchor = anchorRef.current;
    if (anchor) {
      well.scrollTop = anchor.line.isConnected
        ? well.scrollTop + anchor.line.offsetTop - anchor.offsetTop
        : 0;
    }
    anchorRef.current = findAnchor(well);
  }, [events]);

  useEffect(() => {
    latestRef.current = latest;
    if (latest === null || timerRef.current !== undefined) return;
    timerRef.current = setTimeout(() => {
      timerRef.current = undefined;
      setAnnouncement(latestRef.current ?? '');
    }, RUN_ANNOUNCE_INTERVAL_MS);
  }, [latest]);

  // Each Gate that starts waiting is announced once, even when its text repeats an earlier one.
  // biome-ignore lint/correctness/useExhaustiveDependencies: gateSequence identifies the gate-waiting event to announce
  useEffect(() => {
    if (gateText === null) return;
    clearTimeout(timerRef.current);
    timerRef.current = undefined;
    setAnnouncement(gateText);
  }, [gateSequence, gateText]);

  useEffect(() => () => clearTimeout(timerRef.current), []);

  function onScroll() {
    const well = wellRef.current;
    if (!well) return;
    followRef.current = isNearBottom(well.scrollTop, well.clientHeight, well.scrollHeight);
    anchorRef.current = followRef.current ? null : findAnchor(well);
  }

  return (
    <div className="run-view__aside">
      <div className="run-output__head" aria-hidden="true">
        <span className="run-output__title mono">Output</span>
        {running ? <span className="run-output__live mono">live</span> : null}
      </div>
      {dropped > 0 ? (
        <p className="run-output__hint">
          Showing the latest {RUN_OUTPUT_LIMIT} Step output events.
        </p>
      ) : null}
      <section
        ref={wellRef}
        aria-label="Output"
        // biome-ignore lint/a11y/noNoninteractiveTabindex: the well scrolls, so the keyboard must reach it
        tabIndex={0}
        className="run-output run-output--live mono"
        onScroll={onScroll}
      >
        {events.map((event, index) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: `dropped + index` is the event's sequence number in the Run, stable across evictions
          <OutputLine key={dropped + index} event={event} steps={steps} />
        ))}
        {events.length === 0 && running ? (
          <div className="run-output__line run-output__note">Waiting for Step output…</div>
        ) : null}
      </section>
      <p className="visually-hidden" aria-live="polite">
        {announcement}
      </p>
    </div>
  );
}

type WaitingState = Extract<StepState, { state: 'waiting' }>;

/**
 * The Gate a Run waits on, from the `gate-waiting` event and the Step's op as the backend sent
 * them. A Gate whose helper is not installed never waits (D187), so it never shows this card.
 */
function RunGateCard({
  step,
  state,
  onAnswer,
}: {
  step: Step;
  state: WaitingState;
  /** Called before the answer is sent: the buttons are about to be disabled and the card removed. */
  onAnswer: () => void;
}) {
  const answer = useGateAnswer();
  const mine = answer.status !== 'idle' && answer.step === step.id ? answer : null;
  // An accepted answer holds the buttons until the Step starts or finishes.
  const answered = mine?.status === 'pending' || mine?.status === 'accepted';
  return (
    <GateCard
      title={step.title}
      launch={state.launch}
      ops={step.kind.kind === 'privileged' ? [step.kind.op] : NO_OPS}
      commands={state.commands}
      timeoutSecs={state.timeoutSecs}
      subject="Step"
      answered={answered}
      error={mine?.status === 'failed' ? mine.message : null}
      onAnswer={onAnswer}
      onSkip={() => answerGateDecision(step.id, 'skip')}
      onAuthenticate={() => answerGateDecision(step.id, 'authenticate')}
    />
  );
}

/**
 * A Step's detail, with the copy a failed or stopped Move left at `destination` in mono:
 * the detail ends with it (D267).
 */
function StepDetail({ detail, destination }: { detail: string; destination: string | null }) {
  if (destination === null || !detail.endsWith(destination)) return <>{detail}</>;
  return (
    <>
      {detail.slice(0, detail.length - destination.length)}
      <span className="mono">{destination}</span>
    </>
  );
}

/** The Step list's rows: its `li` children that take focus, Step rows and the pin check row. */
function rowsOf(list: HTMLOListElement): HTMLLIElement[] {
  return [...list.children].filter(
    (child): child is HTMLLIElement =>
      child instanceof HTMLLIElement && child.hasAttribute('tabindex'),
  );
}

/**
 * Makes the Step list one tab stop: the row last focused keeps tabindex 0, the rest -1, and
 * the arrow keys, Home and End move between rows, wrapping as the category tables do. Until a
 * row is focused, the stop is the Step waiting on the user, else the running one, else the
 * first. Rows are read from the DOM, so the pin check row, drawn elsewhere, is one of them.
 */
function useRovingRows() {
  const listRef = useRef<HTMLOListElement>(null);
  const chosen = useRef<HTMLLIElement | null>(null);

  function sync() {
    const list = listRef.current;
    if (!list) return;
    const rows = rowsOf(list);
    const stop =
      (chosen.current !== null && rows.includes(chosen.current) ? chosen.current : null) ??
      rows.find((row) => row.classList.contains('run-step--waiting')) ??
      rows.find((row) => row.classList.contains('run-step--running')) ??
      rows[0];
    for (const row of rows) row.tabIndex = row === stop ? 0 : -1;
  }

  // Every render: a row may have mounted, or the waiting Step moved on.
  useLayoutEffect(sync);

  function onFocus(event: FocusEvent<HTMLOListElement>) {
    const list = listRef.current;
    if (!list || !(event.target instanceof HTMLLIElement)) return;
    if (!rowsOf(list).includes(event.target)) return;
    chosen.current = event.target;
    sync();
  }

  function onKeyDown(event: KeyboardEvent<HTMLOListElement>) {
    const list = listRef.current;
    // Only the row itself moves; keys inside it (Retry, the Gate card) are left alone.
    if (!list || !(event.target instanceof HTMLLIElement)) return;
    const rows = rowsOf(list);
    const index = rows.indexOf(event.target);
    if (index < 0) return;
    const next =
      event.key === 'ArrowDown'
        ? index + 1
        : event.key === 'ArrowUp'
          ? index - 1
          : event.key === 'Home'
            ? 0
            : event.key === 'End'
              ? rows.length - 1
              : null;
    if (next === null) return;
    event.preventDefault();
    rows[(next + rows.length) % rows.length]?.focus();
  }

  return { listRef, onFocus, onKeyDown };
}

/** One Step of the Plan; memoised so an output line re-renders no row. */
const StepRow = memo(function StepRow({
  step,
  state,
  running,
  ended,
  onRetry,
}: {
  step: Step;
  state: StepState;
  running: boolean;
  /** The Run ended in error, so a Step still queued or running never ran. */
  ended: boolean;
  onRetry?: (paths: readonly string[]) => void;
}) {
  const view = describeStep(step, state, ended);
  const retryReasonId = useId();
  const commandId = useId();
  const detailId = useId();
  const stderrId = useId();
  const gateNoteId = useId();
  const rowRef = useRef<HTMLLIElement>(null);
  const Icon = GLYPH_ICONS[view.glyph];
  const finished = state.state === 'finished' ? state : null;
  const outcome = finished?.outcome;
  const stderrTail =
    (outcome?.outcome === 'failed' || outcome?.outcome === 'move-failed') &&
    outcome.stderrTail.length > 0
      ? outcome.stderrTail
      : null;
  // A failed or stopped Move keeps its source and leaves the copy at its destination.
  const leftAt =
    outcome?.outcome === 'move-failed' || outcome?.outcome === 'move-stopped'
      ? outcome.destination
      : null;
  // A launched Gate: its polkit dialog may still be open, and a Stop does not reach it (D174).
  // A Move runs as the user, never through polkit (D262), so it never shows this note.
  const gateRunning = view.key === 'running' && step.kind.kind === 'privileged';
  // The row's name stays short; its command and details are read as its description.
  const describedBy = [
    commandId,
    view.detail ? detailId : null,
    gateRunning ? gateNoteId : null,
    stderrTail ? stderrId : null,
  ]
    .filter((id) => id !== null)
    .join(' ');
  // A stopped Step shows a size only when it was measured to have removed something (D307).
  // Nor does one the failed Run never reached: it neither ran nor will.
  const size =
    finished === null
      ? view.key === 'not-run'
        ? null
        : step.expectedBytes
      : finished.outcome.outcome === 'stopped' && finished.deletedBytes === 0
        ? null
        : finished.deletedBytes;
  return (
    <li
      ref={rowRef}
      // biome-ignore lint/a11y/noNoninteractiveTabindex: the Step list is one tab stop, its rows reached by arrow keys so each state can be read in turn
      tabIndex={0}
      aria-label={`Step ${step.id}: ${step.title}, ${view.label}`}
      aria-describedby={describedBy}
      className={`run-step run-step--${view.key} run-step--tone-${view.tone}`}
    >
      <span aria-hidden="true" className={`run-step__disc run-step__disc--${view.glyph}`}>
        {Icon ? <Icon size={13} /> : null}
      </span>
      <div className="run-step__body">
        <span className="run-step__title">{step.title}</span>
        <code id={commandId} className="run-step__command mono">
          {step.display}
        </code>
        {view.detail ? (
          <span id={detailId} className="run-step__detail">
            <StepDetail detail={view.detail} destination={leftAt} />
          </span>
        ) : null}
        {gateRunning ? (
          <span id={gateNoteId} className="run-step__note">
            {GATE_RUNNING_NOTE}
          </span>
        ) : null}
        {stderrTail ? (
          <pre id={stderrId} className="run-step__stderr mono">
            {stderrTail.join('\n')}
          </pre>
        ) : null}
        {/* Retry only re-opens review of these paths; it never starts a Run itself (D136). */}
        {finished?.outcome.outcome === 'in-use' && onRetry ? (
          <div className="run-step__actions">
            <button
              type="button"
              className="button button--secondary run-step__retry"
              disabled={running}
              aria-describedby={running ? retryReasonId : undefined}
              onClick={() => onRetry(step.itemPaths)}
            >
              Retry
            </button>
            {running ? (
              <span id={retryReasonId} className="run-step__hint">
                {RETRY_RUNNING_REASON}
              </span>
            ) : null}
          </div>
        ) : null}
        {state.state === 'waiting' && view.key === 'waiting' ? (
          // Focus moves to the row, so it never falls to the body when the card goes.
          <RunGateCard step={step} state={state} onAnswer={() => rowRef.current?.focus()} />
        ) : null}
      </div>
      <span className="run-step__badge mono">{view.label}</span>
      <span className="run-step__size mono">{size === null ? null : formatBytes(size)}</span>
    </li>
  );
});

/**
 * Why Not yet returned has not come back, one row per cause, folded away until asked for. Only a
 * cause that comes back on its own is amber, as pending space is; the rest are slate, and a size
 * Leteo cannot measure reads `unknown`. What the user can do is a cyan hint.
 */
function GapCauses({ causes, pinCheck }: { causes: readonly GapCause[]; pinCheck: boolean }) {
  return (
    <details className="run-gap">
      <summary className="run-gap__summary">{GAP_SUMMARY}</summary>
      <ul className="run-gap__list">
        {causes.map((cause) => {
          const view = gapCauseView(cause, causes, pinCheck);
          return (
            <li key={view.key} className="run-gap__cause">
              <span className="run-gap__title">{view.title}</span>
              <span
                className={`mono run-gap__bytes${view.returns ? ' run-gap__bytes--pending' : ''}`}
              >
                {view.bytes}
              </span>
              <p className="run-gap__line">{view.line}</p>
              {view.holders.map((holder) => (
                <p key={`${holder.name}-${holder.pid}`} className="run-gap__action">
                  Closing <span className="mono">{holder.name}</span> (pid{' '}
                  <span className="mono">{holder.pid}</span>) frees about{' '}
                  <span className="mono">{holder.bytes}</span>.
                </p>
              ))}
              {view.actions.map((action) => (
                <p key={action} className="run-gap__action">
                  {action}
                </p>
              ))}
            </li>
          );
        })}
      </ul>
    </details>
  );
}

/**
 * The finished Run's three readings, the bar that splits Deleted into gained and pending, and the
 * causes of what is pending. `pinCheck` is whether the Run offers the snapper pin check row.
 */
function ReconciliationFigures({
  reconciliation,
  pinCheck,
}: {
  reconciliation: Reconciliation;
  pinCheck: boolean;
}) {
  const gainedRef = useRef<HTMLSpanElement>(null);
  const pendingRef = useRef<HTMLSpanElement>(null);
  const shares = reconciliationShares(reconciliation);

  useLayoutEffect(() => {
    gainedRef.current?.style.setProperty('--share', String(shares.gained));
    pendingRef.current?.style.setProperty('--share', String(shares.pending));
  }, [shares.gained, shares.pending]);

  const { gainedBytes, notYetReturnedBytes } = reconciliation;
  const causes = reconciliation.gapCauses ?? [];
  // A listed cause says what the older one-line notes said, so they give way to it.
  const listed = (cause: GapCause['cause']) => causes.some((c) => c.cause === cause);
  return (
    <>
      <dl className="run-reconciliation__figures">
        <div>
          <dt>Deleted</dt>
          <dd className="mono">{formatBytes(reconciliation.deletedBytes)}</dd>
        </div>
        <div>
          <dt>Free space gained</dt>
          <dd
            className={`mono run-reconciliation__value${gainedBytes === null ? '' : ' run-reconciliation__value--gained'}`}
          >
            {signedBytes(gainedBytes)}
          </dd>
        </div>
        <div>
          <dt>Not yet returned</dt>
          <dd
            className={`mono run-reconciliation__value${notYetReturnedBytes === null ? '' : ' run-reconciliation__value--pending'}`}
          >
            {notYetReturnedBytes === null ? 'not measured' : formatBytes(notYetReturnedBytes)}
          </dd>
        </div>
      </dl>
      <div
        className="run-reconciliation__bar"
        role="img"
        aria-label={reconciliationLabel(reconciliation)}
      >
        <span
          ref={gainedRef}
          className="run-reconciliation__segment run-reconciliation__segment--gained"
        />
        <span
          ref={pendingRef}
          className="run-reconciliation__segment run-reconciliation__segment--pending"
        />
      </div>
      {reconciliation.mayStillBeSettling && !listed('settling') ? (
        <p className="run-reconciliation__note">
          The Run was stopped before btrfs settled; free space may still change.
        </p>
      ) : null}
      {reconciliation.mayBeCompressed && !listed('compression') ? (
        <p className="run-reconciliation__note run-reconciliation__note--hint">{COMPRESSED_NOTE}</p>
      ) : null}
      {causes.length > 0 ? <GapCauses causes={causes} pinCheck={pinCheck} /> : null}
    </>
  );
}

// The countdown only needs whole seconds.
const SETTLE_TICK_MS = 1_000;

/** Whole seconds left until the final df reading, re-read every second; never below 0. */
function useSettleRemaining(settleBy: number): number {
  return settleRemainingSecs(settleBy, useNow(SETTLE_TICK_MS));
}

/**
 * The pill's countdown. It is hidden from assistive technology because the pill is a status
 * region: the word Settling is announced once, the seconds are not announced every tick.
 */
function SettleCountdown({ settleBy }: { settleBy: number }) {
  return <span aria-hidden="true"> · {useSettleRemaining(settleBy)} s</span>;
}

/**
 * The Reconciliation while btrfs settles after the last Step (D275): Deleted is final, the gain
 * is only an interim reading, and a cyan bar counts down to the final df reading.
 */
function SettlingFigures({ settling }: { settling: Settling }) {
  const { reconciliation, settleBy, commitSecs, deadlineSecs } = settling;
  const fillRef = useRef<HTMLSpanElement>(null);
  const remaining = useSettleRemaining(settleBy);
  const elapsed = Math.min(deadlineSecs, Math.max(0, deadlineSecs - remaining));
  const progress = deadlineSecs > 0 ? elapsed / deadlineSecs : 1;

  useLayoutEffect(() => {
    fillRef.current?.style.setProperty('--progress', String(progress));
  }, [progress]);

  return (
    <>
      <dl className="run-reconciliation__figures">
        <div>
          <dt>Deleted</dt>
          <dd className="mono">{formatBytes(reconciliation.deletedBytes)}</dd>
        </div>
        <div>
          <dt>Free space gained</dt>
          <dd className="mono run-reconciliation__value run-reconciliation__value--interim">…</dd>
          <dd className="run-reconciliation__sub">
            interim reading <span className="mono">{signedBytes(reconciliation.gainedBytes)}</span>
          </dd>
        </div>
        <div>
          <dt>Not yet returned</dt>
          <dd className="mono run-reconciliation__value">—</dd>
          <dd className="run-reconciliation__sub">after the final reading</dd>
        </div>
      </dl>
      <div
        className="run-reconciliation__progress"
        role="progressbar"
        aria-label="Waiting for btrfs to commit"
        aria-valuemin={0}
        aria-valuemax={deadlineSecs}
        aria-valuenow={elapsed}
      >
        <span ref={fillRef} className="run-reconciliation__progress-fill" />
      </div>
      <p className="run-reconciliation__note">
        btrfs returns freed space at its next commit, every{' '}
        <span className="mono">{commitSecs} s</span> on this Volume.{' '}
        {remaining > 0 ? (
          <>
            Final <code className="mono">df</code> reading in{' '}
            <span className="mono run-reconciliation__countdown">{remaining} s</span>.
          </>
        ) : (
          <>
            Taking the final <code className="mono">df</code> reading…
          </>
        )}
      </p>
    </>
  );
}

export interface RunViewProps {
  /** Asks to review an in-use Step's paths again; offered only once the Run has ended. */
  onRetry?: (paths: readonly string[]) => void;
  /** Asks to review the chosen snapper snapshots for a new Plan; never starts a Run itself. */
  onPrune?: (paths: readonly string[]) => void;
  /** Called with the Volume's id once "Rescan now" has started a Scan of it. */
  onRescan?: (volumeId: string) => void;
}

export function RunView({ onRetry, onPrune, onRescan }: RunViewProps = {}) {
  const run = useRun();
  const scanning = useScan().run.phase === 'scanning';
  const statusRef = useRef<HTMLSpanElement>(null);
  const [stopping, setStopping] = useState(false);
  const [stopMessage, setStopMessage] = useState<string>();
  const steps = useRovingRows();

  useEffect(() => {
    statusRef.current?.focus();
  }, []);

  // Once the Run has ended, the pill and the Step rows carry the outcome of a stop.
  useEffect(() => {
    if (run.phase !== 'running') setStopMessage(undefined);
  }, [run.phase]);

  async function onStop() {
    setStopping(true);
    setStopMessage(undefined);
    try {
      const accepted = await stopRun();
      setStopMessage(accepted ? STOP_REQUESTED : 'There is no running Run to stop.');
    } catch (reason: unknown) {
      setStopMessage(`Stop failed: ${typeof reason === 'string' ? reason : String(reason)}`);
    } finally {
      setStopping(false);
    }
  }

  const outcome = runOutcome(run);
  const reconciliation = run.phase === 'done' ? run.report.reconciliation : null;
  const settling = run.phase === 'running' ? run.settling : null;
  const gateRunning =
    run.phase === 'running' &&
    run.steps.some(
      (state, index) =>
        state.state === 'running' && run.plan.steps[index]?.kind.kind === 'privileged',
    );
  // A stop request that answers after the Run ended has nothing left to say. The Gate's own
  // message follows the Steps, so it also shows for a Gate that starts just after the Stop.
  const shownStopMessage =
    run.phase !== 'running'
      ? undefined
      : stopMessage === STOP_REQUESTED && gateRunning
        ? STOP_REQUESTED_GATE
        : stopMessage;

  return (
    <div className="run-view">
      <Header
        title="Cleaning run"
        actions={
          <>
            <span
              ref={statusRef}
              role="status"
              tabIndex={-1}
              className={`run-view__status run-view__status--${outcome.toLowerCase().replace(/ /g, '-')} mono`}
            >
              {outcome}
              {outcome === 'Settling' && settling ? (
                <SettleCountdown settleBy={settling.settleBy} />
              ) : null}
            </span>
            {run.phase === 'running' ? (
              <button
                type="button"
                className="button button--danger"
                onClick={onStop}
                disabled={stopping}
              >
                Stop run
              </button>
            ) : null}
            {(run.phase === 'done' || run.phase === 'error') && run.volume !== null ? (
              <button
                type="button"
                className="button button--secondary"
                disabled={scanning}
                onClick={() => {
                  const volumeId = rescanAfterRun();
                  if (volumeId !== null) onRescan?.(volumeId);
                }}
              >
                Rescan now
              </button>
            ) : null}
          </>
        }
      />
      <div className="run-view__body">
        <div className="run-view__main">
          {run.phase !== 'idle' ? (
            <ol
              ref={steps.listRef}
              className="glass-panel run-view__steps"
              aria-label="Steps"
              onFocus={steps.onFocus}
              onKeyDown={steps.onKeyDown}
            >
              {run.plan.steps.map((step, index) => {
                const state = run.steps[index];
                return state ? (
                  <StepRow
                    key={step.id}
                    step={step}
                    state={state}
                    running={run.phase === 'running'}
                    ended={run.phase === 'error'}
                    onRetry={onRetry}
                  />
                ) : null;
              })}
              <PinCheckRow run={run} />
            </ol>
          ) : null}
          {shownStopMessage || run.phase === 'error' ? (
            <section className="glass-panel run-view__panel" aria-label="Run status">
              {shownStopMessage ? (
                <p role={shownStopMessage.startsWith('Stop failed') ? 'alert' : 'status'}>
                  {shownStopMessage}
                </p>
              ) : null}
              {run.phase === 'error' ? (
                <p role="alert">
                  Run failed: <span className="mono">{run.message}</span>
                </p>
              ) : null}
            </section>
          ) : null}
          {run.phase === 'running' || run.phase === 'done' ? (
            <section className="glass-panel run-view__panel" aria-label="Reconciliation">
              <h2>Reconciliation</h2>
              {reconciliation ? (
                <ReconciliationFigures
                  reconciliation={reconciliation}
                  pinCheck={needsPinCheck(run)}
                />
              ) : settling ? (
                <SettlingFigures settling={settling} />
              ) : (
                <p className="run-reconciliation__pending">
                  Space deleted and space actually freed arrive when the Run ends.
                </p>
              )}
            </section>
          ) : null}
          {onPrune ? <PinCheckPanel run={run} onPrune={onPrune} /> : null}
        </div>
        {run.phase !== 'idle' ? (
          <OutputWell
            events={run.events}
            dropped={run.dropped}
            steps={run.plan.steps}
            running={run.phase === 'running'}
          />
        ) : null}
      </div>
    </div>
  );
}
