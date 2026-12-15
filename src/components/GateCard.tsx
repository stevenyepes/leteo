import type { PrivilegedOp } from '../lib/scan';
import { InfoIcon, LockIcon, ShieldIcon } from './icons';

/** What the Details disclosure holds, counted: `1 op · 2 commands`. */
function detailsCount(ops: number, commands: number): string {
  const parts: string[] = [];
  if (ops > 0) parts.push(`${ops} op${ops === 1 ? '' : 's'}`);
  if (commands > 0) parts.push(`${commands} command${commands === 1 ? '' : 's'}`);
  return parts.join(' · ');
}

/**
 * A Gate that waits on the user: exactly what root will run, as the backend sent it, and the
 * user's Skip or Authenticate. Nothing here builds a command; it only joins the argvs it was
 * given. A query Gate runs no command of its own, so `commands` may be empty and adds no line.
 * One launch per op: a listing's Gate shows every op its Authenticate runs as root.
 */
export function GateCard({
  title,
  launch,
  ops,
  commands,
  subject,
  timeoutSecs = null,
  answered = false,
  error = null,
  onAnswer,
  onSkip,
  onAuthenticate,
}: {
  /** The Step's title; the card is named `Gate: <title>`. */
  title: string;
  /** The argv that starts the helper as root. */
  launch: readonly string[];
  /** The ops the launch is given as the backend sent them, one line each; empty shows none. */
  ops: readonly PrivilegedOp[];
  /** The argvs the helper runs for the ops, in its order. */
  commands: readonly (readonly string[])[];
  /** What dismissing the dialog skips, as the hint names it: `Step` in a Run. */
  subject: string;
  /** How long the Gate waits unanswered before it is skipped; null when it never times out. */
  timeoutSecs?: number | null;
  /** An answer is in flight or accepted, so both buttons are held. */
  answered?: boolean;
  /** Why the last answer failed, shown as an alert. */
  error?: string | null;
  /** Called before either answer: the buttons are about to be disabled and the card removed. */
  onAnswer?: () => void;
  onSkip: () => void;
  onAuthenticate: () => void;
}) {
  return (
    <section aria-label={`Gate: ${title}`} className="run-gate">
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
          <span className="run-gate__prompt">$</span> {launch.join(' ')}
        </div>
      </div>
      {/* The pkexec line stays in view; the op JSON and the helper's argvs are one click away. */}
      {ops.length > 0 || commands.length > 0 ? (
        <details className="run-gate__details">
          <summary className="run-gate__summary">
            Details <span className="mono">· {detailsCount(ops.length, commands.length)}</span>
          </summary>
          <div className="run-gate__well mono">
            {ops.map((op, index) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: the ops are fixed for the waiting Gate, in launch order
              <div key={index} className="run-gate__line">
                <span className="run-gate__mark">op</span> {JSON.stringify(op)}
              </div>
            ))}
            {commands.map((argv, index) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: the commands are fixed for the waiting Gate, in the helper's order
              <div key={index} className="run-gate__line run-gate__line--command">
                <span className="run-gate__mark">→</span> {argv.join(' ')}
              </div>
            ))}
          </div>
        </details>
      ) : null}
      <p className="run-gate__hint">
        <InfoIcon size={14} />
        <span>
          The system will ask for your password; Leteo never sees it. Authenticate opens the polkit
          dialog for <code className="mono">com.stvcloud.leteo.helper</code>. Dismissing or denying
          it skips this {subject}; it is not a failure.
          {timeoutSecs !== null ? ` ${timeoutCopy(timeoutSecs, subject)}` : null}
        </span>
      </p>
      {error !== null ? (
        <p role="alert" className="run-gate__error">
          {error}
        </p>
      ) : null}
      <div className="run-gate__actions">
        <button
          type="button"
          className="button button--secondary"
          disabled={answered}
          onClick={() => {
            onAnswer?.();
            onSkip();
          }}
        >
          Skip
        </button>
        <button
          type="button"
          className="button run-gate__authenticate"
          disabled={answered}
          onClick={() => {
            onAnswer?.();
            onAuthenticate();
          }}
        >
          <ShieldIcon size={14} />
          Authenticate
        </button>
      </div>
    </section>
  );
}

/** "Left unanswered for 10 minutes, this Step is skipped and nothing runs." */
function timeoutCopy(timeoutSecs: number, subject: string): string {
  const minutes = Math.round(timeoutSecs / 60);
  const span =
    timeoutSecs >= 60 && timeoutSecs % 60 === 0
      ? `${minutes} minute${minutes === 1 ? '' : 's'}`
      : `${timeoutSecs} second${timeoutSecs === 1 ? '' : 's'}`;
  return `Left unanswered for ${span}, this ${subject} is skipped and nothing runs.`;
}
