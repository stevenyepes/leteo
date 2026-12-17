import { Fragment, type JSX, useCallback, useEffect, useId, useRef, useState } from 'react';
import { type AuditEntry, listPrivilegedActions } from '../lib/audit';
import { formatBytes, formatDate, messageOf } from '../lib/format';
import { listRuns, type PlannedStep, type RunRecord, stepsRan } from '../lib/history';
import type { StepResult } from '../lib/run';
import { COMPRESSED_HINT } from '../state/runSteps';
import { shortDate, signedBytes, trendOf } from '../state/trend';
import { Header } from './Header';
import {
  CheckIcon,
  ChevronIcon,
  CrossIcon,
  DashIcon,
  type IconProps,
  LockIcon,
  PauseIcon,
  SkipIcon,
  StopIcon,
} from './icons';
import { HistoryPinCheck } from './PinnedSnapshots';
import { PrivilegedActions } from './PrivilegedActions';
import { TrendChart } from './TrendChart';

/* The Volume as the picker names it, or its short UUID when it had no mount point. */
function volumeName({ volume }: RunRecord): string {
  return volume.mountPoint === null
    ? volume.uuid.slice(0, 8)
    : `${volume.mountPoint} · ${volume.fsType}`;
}

/*
 * A missing reading says so, never `0`. Freed space is signed and never clamped: a
 * Volume that lost space during the Run shows a minus.
 */
function FreedCell({ bytes }: { bytes: number | null }) {
  if (bytes === null) return <td className="history__size history__not-measured">not measured</td>;
  const sign = bytes >= 0 ? '+' : '−';
  return (
    <td className="history__size history__freed">{`${sign}${formatBytes(Math.abs(bytes))}`}</td>
  );
}

function NotYetReturnedCell({ bytes }: { bytes: number | null }) {
  if (bytes === null) return <td className="history__size history__not-measured">not measured</td>;
  return (
    <td className={bytes > 0 ? 'history__size history__not-yet' : 'history__size'}>
      {formatBytes(bytes)}
    </td>
  );
}

/* What a failed or stopped removal took with it before it ended (D307); nothing when 0. */
function removed(result: StepResult): string {
  return result.deletedBytes > 0 ? ` · ${formatBytes(result.deletedBytes)} removed` : '';
}

/*
 * How a Step ended, as a glyph, a result text and the tone both take. A planned Step
 * with no result reads as not run.
 */
function stepState(result: StepResult | undefined): {
  Glyph: (props: IconProps) => JSX.Element;
  text: string;
  tone: string;
} {
  if (result === undefined) return { Glyph: DashIcon, text: 'not run', tone: 'inert' };
  const { outcome } = result;
  switch (outcome.outcome) {
    case 'done':
      return { Glyph: CheckIcon, text: formatBytes(result.deletedBytes), tone: 'done' };
    case 'failed': {
      const why =
        outcome.exitCode !== null
          ? ` · exit ${outcome.exitCode}`
          : outcome.signal !== null
            ? ` · signal ${outcome.signal}`
            : '';
      return { Glyph: CrossIcon, text: `failed${why}${removed(result)}`, tone: 'failed' };
    }
    case 'skipped':
      return { Glyph: SkipIcon, text: 'skipped', tone: 'inert' };
    case 'in-use':
      return { Glyph: PauseIcon, text: `in use · ${outcome.comm}`, tone: 'held' };
    case 'not-run':
      return outcome.reason.kind === 'gate-not-available-yet'
        ? { Glyph: LockIcon, text: 'not run · gate', tone: 'held' }
        : { Glyph: DashIcon, text: 'not run', tone: 'inert' };
    case 'stopped':
      return { Glyph: StopIcon, text: `stopped${removed(result)}`, tone: 'stopped' };
    case 'gate-skipped':
      return { Glyph: SkipIcon, text: 'skipped · gate', tone: 'inert' };
    case 'move-failed':
      return { Glyph: CrossIcon, text: `failed · ${outcome.stage}`, tone: 'failed' };
    case 'move-stopped':
      return { Glyph: StopIcon, text: `stopped · ${outcome.stage}`, tone: 'stopped' };
  }
}

/* One planned Step of a Run: its state glyph, title, exact command and result. */
function StepItem({ planned, result }: { planned: PlannedStep; result: StepResult | undefined }) {
  const { Glyph, text, tone } = stepState(result);
  return (
    <li className="history__step">
      <span className={`history__glyph history__glyph--${tone}`} aria-hidden="true">
        <Glyph size={12} />
      </span>
      <span className="history__step-title">{planned.title}</span>
      <code className="history__step-display">{planned.display}</code>
      <span className={`history__step-result history__step-result--${tone}`}>{text}</span>
    </li>
  );
}

/* A Run's planned Steps in Plan order, each with the result of the same Step id. */
function RunSteps({ run, id, date }: { run: RunRecord; id: string; date: string }) {
  return (
    <tr className="history__detail">
      <td colSpan={6}>
        <ol id={id} className="history__step-list" aria-label={`Steps of the Run on ${date}`}>
          {run.plannedSteps.map((planned) => (
            <StepItem
              key={planned.step}
              planned={planned}
              result={run.steps.find(({ step }) => step === planned.step)}
            />
          ))}
        </ol>
        {run.reconciliation.mayStillBeSettling && (
          <p className="history__hint">
            The space may still have been settling on btrfs when this was measured: it returns freed
            space at its next commit.
          </p>
        )}
        {run.reconciliation.mayBeCompressed && <p className="history__hint">{COMPRESSED_HINT}</p>}
        <HistoryPinCheck record={run} />
      </td>
    </tr>
  );
}

/* The header's meta line: how many Runs since the oldest, and the total freed across all of them. */
function runsSummary(runs: RunRecord[]): string {
  const oldest = Math.min(...runs.map((run) => run.startedAt));
  const noun = runs.length === 1 ? 'Run' : 'Runs';
  const total = signedBytes(trendOf(runs).totalFreedBytes);
  return `${runs.length} ${noun} since ${shortDate(oldest)} · ${total} freed`;
}

/*
 * History: the recorded Runs, newest first, whatever order they arrive in, beside the
 * Privileged actions. The two load independently: one failing never hides the other.
 */
export function History() {
  const [runs, setRuns] = useState<RunRecord[] | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [entries, setEntries] = useState<AuditEntry[] | null>(null);
  const [auditFailure, setAuditFailure] = useState<string | null>(null);
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const mounted = useRef(true);
  const toggles = useRef(new Map<string, HTMLButtonElement>());
  const stepsId = useId();

  /* Several Runs may be open at once; each toggle flips only its own. */
  const toggle = (key: string) =>
    setOpen((was) => {
      const now = new Set(was);
      if (!now.delete(key)) now.add(key);
      return now;
    });

  /* An audit entry's link opens its Run's row, never closes it, and moves focus there. */
  const openRun = (run: RunRecord) => {
    const i = runs?.indexOf(run) ?? -1;
    if (i < 0) return;
    const key = `${run.id}:${i}`;
    setOpen((was) => (was.has(key) ? was : new Set(was).add(key)));
    toggles.current.get(key)?.focus();
  };

  /* Retry is offered only after a failure, so one read is in flight at a time. */
  const load = useCallback(() => {
    setFailure(null);
    setRuns(null);
    listRuns().then(
      (records) => {
        if (mounted.current) setRuns([...records].sort((a, b) => b.startedAt - a.startedAt));
      },
      (reason: unknown) => {
        if (mounted.current) setFailure(messageOf(reason));
      },
    );
  }, []);

  const loadAudit = useCallback(() => {
    setAuditFailure(null);
    setEntries(null);
    listPrivilegedActions().then(
      (list) => {
        if (mounted.current) setEntries(list);
      },
      (reason: unknown) => {
        if (mounted.current) setAuditFailure(messageOf(reason));
      },
    );
  }, []);

  useEffect(() => {
    mounted.current = true;
    load();
    loadAudit();
    return () => {
      mounted.current = false;
    };
  }, [load, loadAudit]);

  return (
    <div className="history">
      <Header
        title="History"
        meta={runs !== null && runs.length > 0 ? runsSummary(runs) : undefined}
      />
      <div className="history__body">
        <div className="history__main">
          {failure !== null ? (
            <section className="history__panel history__failure glass-panel" role="alert">
              <h2>Couldn't read the history</h2>
              <p className="mono">{failure}</p>
              <button type="button" className="button button--primary" onClick={load}>
                Retry
              </button>
            </section>
          ) : runs === null ? (
            <p className="history__loading" role="status">
              Loading Runs…
            </p>
          ) : runs.length === 0 ? (
            <section className="history__panel glass-panel" aria-label="Runs">
              <div className="empty-state">
                <h2 className="empty-state__title">No Runs yet</h2>
                <p className="empty-state__hint">A Run is recorded here when it finishes.</p>
              </div>
            </section>
          ) : (
            <>
              <section
                className="history__panel history__trend glass-panel"
                aria-label="Space freed over time"
              >
                <div className="history__trend-head">
                  <span className="history__trend-title mono">Space freed per Run</span>
                  <span className="history__legend">
                    <span
                      className="history__swatch run-reconciliation__segment--gained"
                      aria-hidden="true"
                    />
                    Freed
                  </span>
                  <span className="history__legend">
                    <span
                      className="history__swatch run-reconciliation__segment--pending"
                      aria-hidden="true"
                    />
                    Not yet returned
                  </span>
                </div>
                <TrendChart runs={runs} />
              </section>
              <section className="history__panel glass-panel" aria-label="Runs">
                <table className="history__table">
                  <thead>
                    <tr>
                      <th scope="col">Date</th>
                      <th scope="col">Volume</th>
                      <th scope="col" className="history__numeric">
                        Steps planned / ran
                      </th>
                      <th scope="col" className="history__numeric">
                        Deleted
                      </th>
                      <th scope="col" className="history__numeric">
                        Freed
                      </th>
                      <th scope="col" className="history__numeric">
                        Not yet returned
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {runs.map((run, i) => {
                      const date = formatDate(run.startedAt);
                      /* Ids can repeat on disk (a line restored by hand), so the row's place keys it too. */
                      const key = `${run.id}:${i}`;
                      const expanded = open.has(key);
                      const listId = `${stepsId}-${i}`;
                      return (
                        <Fragment key={key}>
                          <tr
                            className={
                              expanded ? 'history__row history__row--open' : 'history__row'
                            }
                          >
                            <td className="history__date">
                              <button
                                type="button"
                                className="history__toggle"
                                aria-expanded={expanded}
                                aria-controls={expanded ? listId : undefined}
                                aria-label={`Steps of the Run on ${date}`}
                                ref={(button) => {
                                  if (button === null) toggles.current.delete(key);
                                  else toggles.current.set(key, button);
                                }}
                                onClick={() => toggle(key)}
                              >
                                <ChevronIcon
                                  size={14}
                                  className={
                                    expanded
                                      ? 'history__chevron history__chevron--open'
                                      : 'history__chevron'
                                  }
                                />
                                {date}
                              </button>
                            </td>
                            <td className="history__volume">{volumeName(run)}</td>
                            <td className="history__steps">{`${run.plannedSteps.length} / ${stepsRan(run)}`}</td>
                            <td className="history__size">
                              {formatBytes(run.reconciliation.deletedBytes)}
                            </td>
                            <FreedCell bytes={run.reconciliation.gainedBytes} />
                            <NotYetReturnedCell bytes={run.reconciliation.notYetReturnedBytes} />
                          </tr>
                          {expanded && <RunSteps run={run} id={listId} date={date} />}
                        </Fragment>
                      );
                    })}
                  </tbody>
                </table>
              </section>
            </>
          )}
        </div>
        <PrivilegedActions
          entries={entries}
          failure={auditFailure}
          onRetry={loadAudit}
          runs={runs ?? []}
          onShowRun={openRun}
        />
      </div>
    </div>
  );
}
