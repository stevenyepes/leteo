import { useEffect, useRef, useState } from 'react';
import { formatBytes } from '../lib/format';
import { type RunEvent, type StepOutcome, stopRun } from '../lib/run';
import { describeResult } from '../state/review';
import { RUN_OUTPUT_LIMIT, useRun } from '../state/run';
import { Header } from './Header';

function outcomeText(outcome: StepOutcome): string {
  switch (outcome.outcome) {
    case 'done':
      return 'Done';
    case 'failed':
      return `Failed${outcome.exitCode === null ? '' : ` (exit ${outcome.exitCode})`}`;
    case 'stopped':
      return 'Stopped';
    case 'skipped': {
      const result = describeResult(outcome.preflight);
      return `Skipped: ${result.label}${result.detail ? ` · ${result.detail}` : ''}`;
    }
    case 'in-use':
      return `In use by ${outcome.comm} (PID ${outcome.pid}) at ${outcome.cwd}`;
    case 'not-run': {
      switch (outcome.reason.kind) {
        case 'depends-on':
          return `Not run: depends on Step ${outcome.reason.step}`;
        case 'stopped':
          return 'Not run: Run stopped';
        case 'gate-not-available-yet':
          return 'Not run: Gate not available yet';
      }
    }
  }
}

function EventRow({ event }: { event: RunEvent }) {
  switch (event.kind) {
    case 'step-started':
      return <li>Step {event.step} started</li>;
    case 'line':
      return (
        <li className="run-view__output mono">
          <span className="visually-hidden">
            Step {event.step} {event.stream}:{' '}
          </span>
          {event.line}
        </li>
      );
    case 'lines-omitted':
      return (
        <li>
          Step {event.step}: {event.count} output lines omitted
        </li>
      );
    case 'step-finished':
      return (
        <li>
          Step {event.step}: {outcomeText(event.outcome)} · {formatBytes(event.deletedBytes)}{' '}
          deleted
        </li>
      );
  }
}

export function RunView() {
  const run = useRun();
  const statusRef = useRef<HTMLParagraphElement>(null);
  const [stopping, setStopping] = useState(false);
  const [stopMessage, setStopMessage] = useState<string>();

  useEffect(() => {
    statusRef.current?.focus();
  }, []);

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

  const outcome =
    run.phase === 'done'
      ? run.report.steps.some((step) => step.outcome.outcome === 'failed')
        ? 'Failed'
        : run.report.steps.some((step) => step.outcome.outcome === 'stopped')
          ? 'Stopped'
          : run.report.steps.some((step) =>
                ['skipped', 'in-use', 'not-run'].includes(step.outcome.outcome),
              )
            ? 'Incomplete'
            : 'Finished'
      : run.phase === 'running'
        ? 'Running'
        : run.phase === 'error'
          ? 'Failed'
          : 'No Run yet';
  const reconciliation = run.phase === 'done' ? run.report.reconciliation : null;

  return (
    <div className="run-view">
      <Header
        title="Run"
        actions={
          run.phase === 'running' ? (
            <button
              type="button"
              className="button button--secondary"
              onClick={onStop}
              disabled={stopping}
            >
              Stop run
            </button>
          ) : undefined
        }
      />
      <div className="run-view__body">
        <section className="glass-panel run-view__panel" aria-label="Run status">
          <p
            ref={statusRef}
            role="status"
            tabIndex={-1}
            className={`run-view__status run-view__status--${outcome.toLowerCase().replace(/ /g, '-')}`}
          >
            {outcome}
          </p>
          {stopMessage ? (
            <p role={stopMessage.startsWith('Stop failed') ? 'alert' : 'status'}>{stopMessage}</p>
          ) : null}
          {run.phase === 'error' ? (
            <p role="alert">
              Run failed: <span className="mono">{run.message}</span>
            </p>
          ) : null}
          {run.phase !== 'idle' && run.events.length > 0 ? (
            <>
              {run.events.length === RUN_OUTPUT_LIMIT ? (
                <p>Showing the latest {RUN_OUTPUT_LIMIT} Step output events.</p>
              ) : null}
              <ol className="run-view__events" aria-label="Step output">
                {run.events.map((event, index) => (
                  // This bounded window may evict old events; each row has no local state.
                  // biome-ignore lint/suspicious/noArrayIndexKey: display-only window
                  <EventRow key={index} event={event} />
                ))}
              </ol>
            </>
          ) : run.phase === 'running' ? (
            <p>Waiting for Step output…</p>
          ) : null}
          {run.phase === 'done' ? (
            <ol className="run-view__steps" aria-label="Step results">
              {run.report.steps.map((step) => (
                <li key={step.step}>
                  Step {step.step}: {outcomeText(step.outcome)} ·{' '}
                  <span className="mono">{formatBytes(step.deletedBytes)}</span> deleted
                  {step.outcome.outcome === 'failed' && step.outcome.stderrTail.length > 0 ? (
                    <pre className="run-view__output mono">
                      {step.outcome.stderrTail.join('\n')}
                    </pre>
                  ) : null}
                </li>
              ))}
            </ol>
          ) : null}
        </section>
        {reconciliation ? (
          <section className="glass-panel run-view__panel" aria-label="Reconciliation">
            <h2>Reconciliation</h2>
            <dl className="run-view__figures">
              <div>
                <dt>Space deleted</dt>
                <dd className="mono">{formatBytes(reconciliation.deletedBytes)}</dd>
              </div>
              <div>
                <dt>Space actually freed</dt>
                <dd className="mono">
                  {reconciliation.gainedBytes === null
                    ? 'Unavailable'
                    : reconciliation.gainedBytes < 0
                      ? `−${formatBytes(-reconciliation.gainedBytes)}`
                      : formatBytes(reconciliation.gainedBytes)}
                </dd>
              </div>
            </dl>
            {reconciliation.gainedBytes === null ? (
              <p>
                Available space could not be measured before or after this Run, so space actually
                freed is unknown.
              </p>
            ) : null}
            {reconciliation.notYetReturnedBytes !== null &&
            reconciliation.notYetReturnedBytes > 0 ? (
              <p>
                {formatBytes(reconciliation.notYetReturnedBytes)} deleted space has not yet returned
                as free space. Snapshots or filesystem settlement may be holding it.
              </p>
            ) : null}
            {reconciliation.mayStillBeSettling ? (
              <p>
                The filesystem may still be settling; free space can change after this measurement.
              </p>
            ) : null}
          </section>
        ) : null}
      </div>
    </div>
  );
}
