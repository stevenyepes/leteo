import { type JSX, memo, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { formatBytes } from '../lib/format';
import { type Reconciliation, type RunEvent, type Step, stopRun } from '../lib/run';
import { RUN_OUTPUT_LIMIT, type StepState, useRun } from '../state/run';
import {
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
  LockIcon,
  PauseIcon,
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

/** One event of the output window as a line of the well; a finished Step adds no line. */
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
  const Icon = GLYPH_ICONS[view.glyph];
  const finished = state.state === 'finished' ? state : null;
  const stderrTail =
    finished?.outcome.outcome === 'failed' && finished.outcome.stderrTail.length > 0
      ? finished.outcome.stderrTail
      : null;
  // The row's name stays short; its command and details are read as its description.
  const describedBy = [commandId, view.detail ? detailId : null, stderrTail ? stderrId : null]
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
      setStopMessage(
        accepted
          ? 'Stop requested. Waiting for the current Step to finish.'
          : 'There is no running Run to stop.',
      );
    } catch (reason: unknown) {
      setStopMessage(`Stop failed: ${typeof reason === 'string' ? reason : String(reason)}`);
    } finally {
      setStopping(false);
    }
  }

  const outcome = runOutcome(run);
  const reconciliation = run.phase === 'done' ? run.report.reconciliation : null;
  // A stop request that answers after the Run ended has nothing left to say.
  const shownStopMessage = run.phase === 'running' ? stopMessage : undefined;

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
