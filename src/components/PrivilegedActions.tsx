import { useId } from 'react';
import { type AuditEntry, runOf } from '../lib/audit';
import { formatDate } from '../lib/format';
import type { RunRecord } from '../lib/history';

export interface PrivilegedActionsProps {
  /** The audit log's entries, newest first; `null` while they are read. */
  entries: AuditEntry[] | null;
  /** Why the log could not be read, or `null`. */
  failure: string | null;
  onRetry: () => void;
  /** The recorded Runs, to link each entry to the one whose window holds it. */
  runs: RunRecord[];
  onShowRun: (run: RunRecord) => void;
}

/* One exit status per argv started; a status-less one was killed by a signal. */
function statusesText(statuses: (number | null)[]): string | null {
  if (statuses.length === 0) return null;
  const noun = statuses.length === 1 ? 'status' : 'statuses';
  return `${noun} ${statuses.map((status) => status ?? 'signal').join(', ')}`;
}

/*
 * One helper run, as its audit line records it. Everything here comes from a root-owned
 * file but is still rendered as text, never as markup.
 */
function AuditItem({
  entry,
  runs,
  onShowRun,
}: {
  entry: AuditEntry;
  runs: RunRecord[];
  onShowRun: (run: RunRecord) => void;
}) {
  const run = runOf(entry, runs);
  const statuses = statusesText(entry.statuses);
  return (
    <li className="audit__entry">
      <div className="audit__head">
        <span className="audit__time">{formatDate(entry.timestamp)}</span>
        <span className={`audit__result audit__result--${entry.result}`}>{entry.result}</span>
      </div>
      <p className="audit__op">
        {entry.op ?? 'unparsed input'}
        {entry.args !== null && (
          <>
            {' '}
            <code className="audit__args">{entry.args}</code>
          </>
        )}
      </p>
      {entry.argv !== null && (
        <div className="audit__argv">
          {entry.argv.map((argv, i) => {
            const command = argv.join(' ');
            return (
              // biome-ignore lint/suspicious/noArrayIndexKey: an op may build the same command twice, and the argvs keep the helper's order
              <code key={`${i}:${command}`} className="audit__command">
                {command}
              </code>
            );
          })}
        </div>
      )}
      <p className="audit__meta">
        {`uid ${entry.pkexecUid} · exit ${entry.exit}`}
        {statuses !== null && ` · ${statuses}`}
      </p>
      {entry.reason !== null && <p className="audit__reason">{entry.reason}</p>}
      {run !== undefined ? (
        <button type="button" className="audit__run-link" onClick={() => onShowRun(run)}>
          {`Show the Run of ${formatDate(run.startedAt)}`}
        </button>
      ) : (
        <p className="audit__no-run">No matching Run</p>
      )}
    </li>
  );
}

/*
 * Privileged actions: the helper's audit log beside the Runs, read without root (D13).
 * Presentational; History reads the log and passes it in.
 */
export function PrivilegedActions({
  entries,
  failure,
  onRetry,
  runs,
  onShowRun,
}: PrivilegedActionsProps) {
  const headingId = useId();
  return (
    <aside className="audit glass-panel" aria-labelledby={headingId}>
      <div className="audit__header">
        <h2 id={headingId} className="audit__title">
          Privileged actions
        </h2>
        <p className="audit__source">
          Read from <code>/var/log/leteo/audit.jsonl</code>, which <code>leteo-helper</code> writes.
          {entries !== null &&
            entries.length > 0 &&
            ' A dismissed polkit dialog never starts the helper, so it is not listed.'}
        </p>
      </div>
      {failure !== null ? (
        <div className="audit__failure" role="alert">
          <p className="audit__failure-title">Couldn't read the audit log</p>
          <p className="audit__failure-message">{failure}</p>
          <button type="button" className="button button--secondary" onClick={onRetry}>
            Retry
          </button>
        </div>
      ) : entries === null ? (
        <p className="audit__loading" role="status">
          Reading the audit log…
        </p>
      ) : entries.length === 0 ? (
        <div className="audit__empty">
          <p className="audit__empty-title">No privileged actions logged</p>
          <p className="audit__empty-hint">
            A dismissed polkit dialog never starts the helper, so it leaves no entry. The log does
            not exist on an AppImage install, or before any gated Step has run.
          </p>
        </div>
      ) : (
        <ol className="audit__list">
          {entries.map((entry, i) => (
            <AuditItem
              // biome-ignore lint/suspicious/noArrayIndexKey: two helper runs can start in the same second, and the log's order is fixed for one read
              key={`${entry.timestamp}:${i}`}
              entry={entry}
              runs={runs}
              onShowRun={onShowRun}
            />
          ))}
        </ol>
      )}
    </aside>
  );
}
