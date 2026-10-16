import { type JSX, memo, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { formatBytes } from '../lib/format';
import { type Reconciliation, type RunEvent, type Step, stopRun } from '../lib/run';
import {
  answerGateDecision,
  RUN_OUTPUT_LIMIT,
  type StepState,
  useGateAnswer,
  useRun,
} from '../state/run';
import {
  COMPRESSED_NOTE,
  describeStep,
  isNearBottom,
  RUN_ANNOUNCE_INTERVAL_MS,
  reconciliationLabel,
  reconciliationShares,
  runOutcome,
  type StepGlyph,
  signedBytes,
} from '../state/runSteps';
import { Header } from './Header';
import {
  CheckIcon,
  CrossIcon,
  DashIcon,
  type IconProps,
  InfoIcon,
  LockIcon,
  PauseIcon,
  ShieldIcon,
  SkipIcon,
  StopIcon,
} from './icons';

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
 * The Gate a Run waits on: exactly what root will run, from the `gate-waiting` event and the
 * Step's op as the backend sent them, and the user's Skip or Authenticate. A Gate whose helper is
 * not installed never waits (D187), so it never shows this card. Nothing here builds a command;
 * it only joins the argvs it was given.
 */
function GateCard({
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
  const op = step.kind.kind === 'privileged' ? step.kind.op : null;
  return (
    <section aria-label={`Gate: ${step.title}`} className="run-gate">
      <div className="run-gate__head">
        <span aria-hidden="true" className="run-gate__disc">
          <LockIcon size={13} />
        </span>
        {/* The title sits in the row above; titles come from the backend, so the heading never inflects one. */}
        <span className="run-gate__title">Needs admin rights</span>
      </div>
      <span className="run-gate__label mono">Root will run</span>
      <div className="run-gate__well mono">
        <div className="run-gate__line">
          <span className="run-gate__prompt">$</span> {state.launch.join(' ')}
        </div>
        {op ? (
          <div className="run-gate__line">
            <span className="run-gate__mark">op</span> {JSON.stringify(op)}
          </div>
        ) : null}
        {state.commands.map((argv, index) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: the commands are fixed for the waiting Gate, in the helper's order
          <div key={index} className="run-gate__line run-gate__line--command">
            <span className="run-gate__mark">→</span> {argv.join(' ')}
          </div>
        ))}
      </div>
      <p className="run-gate__hint">
        <InfoIcon size={14} />
        <span>
          The system will ask for your password; Leteo never sees it. Authenticate opens the polkit
          dialog for <code className="mono">com.stvcloud.leteo.helper</code>. Dismissing or denying
          it skips this Step; it is not a failure.
        </span>
      </p>
      {mine?.status === 'failed' ? (
        <p role="alert" className="run-gate__error">
          {mine.message}
        </p>
      ) : null}
      <div className="run-gate__actions">
        <button
          type="button"
          className="button button--secondary"
          disabled={answered}
          onClick={() => {
            onAnswer();
            answerGateDecision(step.id, 'skip');
          }}
        >
          Skip
        </button>
        <button
          type="button"
          className="button run-gate__authenticate"
          disabled={answered}
          onClick={() => {
            onAnswer();
            answerGateDecision(step.id, 'authenticate');
          }}
        >
          <ShieldIcon size={14} />
          Authenticate
        </button>
      </div>
    </section>
  );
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
  const stderrTail =
    finished?.outcome.outcome === 'failed' && finished.outcome.stderrTail.length > 0
      ? finished.outcome.stderrTail
      : null;
  // A launched Gate: its polkit dialog may still be open, and a Stop does not reach it (D174).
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
  // A stopped Step shows no size: what it removed before the stop is not known per Step.
  // Nor does one the failed Run never reached: it neither ran nor will.
  const size =
    finished === null
      ? view.key === 'not-run'
        ? null
        : step.expectedBytes
      : finished.outcome.outcome === 'stopped'
        ? null
        : finished.deletedBytes;
  return (
    <li
      ref={rowRef}
      // biome-ignore lint/a11y/noNoninteractiveTabindex: each Step row is a keyboard stop so its state can be read in turn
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
            {view.detail}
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
          <GateCard step={step} state={state} onAnswer={() => rowRef.current?.focus()} />
        ) : null}
      </div>
      <span className="run-step__badge mono">{view.label}</span>
      <span className="run-step__size mono">{size === null ? null : formatBytes(size)}</span>
    </li>
  );
});

/** The finished Run's three readings and the bar that splits Deleted into gained and pending. */
function ReconciliationFigures({ reconciliation }: { reconciliation: Reconciliation }) {
  const gainedRef = useRef<HTMLSpanElement>(null);
  const pendingRef = useRef<HTMLSpanElement>(null);
  const shares = reconciliationShares(reconciliation);

  useLayoutEffect(() => {
    gainedRef.current?.style.setProperty('--share', String(shares.gained));
    pendingRef.current?.style.setProperty('--share', String(shares.pending));
  }, [shares.gained, shares.pending]);

  const { gainedBytes, notYetReturnedBytes } = reconciliation;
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
      {reconciliation.mayStillBeSettling ? (
        <p className="run-reconciliation__note">
          Free space may still be settling; it can change after this measurement.
        </p>
      ) : null}
      {reconciliation.mayBeCompressed ? (
        <p className="run-reconciliation__note run-reconciliation__note--hint">{COMPRESSED_NOTE}</p>
      ) : null}
    </>
  );
}

export interface RunViewProps {
  /** Asks to review an in-use Step's paths again; offered only once the Run has ended. */
  onRetry?: (paths: readonly string[]) => void;
}

export function RunView({ onRetry }: RunViewProps = {}) {
  const run = useRun();
  const statusRef = useRef<HTMLSpanElement>(null);
  const [stopping, setStopping] = useState(false);
  const [stopMessage, setStopMessage] = useState<string>();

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
          </>
        }
      />
      <div className="run-view__body">
        <div className="run-view__main">
          {run.phase !== 'idle' ? (
            <ol className="glass-panel run-view__steps" aria-label="Steps">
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
                <ReconciliationFigures reconciliation={reconciliation} />
              ) : (
                <p className="run-reconciliation__pending">
                  Space deleted and space actually freed arrive when the Run ends.
                </p>
              )}
            </section>
          ) : null}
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
