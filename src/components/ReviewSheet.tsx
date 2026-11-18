import { type KeyboardEvent, useEffect, useId, useRef, useState } from 'react';
import { formatBytes } from '../lib/format';
import { buildPlan, type MoveRequest, type Plan, preflight, type StepPreflight } from '../lib/run';
import { countResults, describeResult, type ResultGlyph, summarizePlan } from '../state/review';
import {
  ChangedIcon,
  CheckIcon,
  CloseIcon,
  DashIcon,
  InfoIcon,
  LockIcon,
  PauseIcon,
  ShieldIcon,
} from './icons';

interface ReviewSheetProps {
  paths: readonly string[];
  /** The queued moves, sent beside the selection to `buildPlan` and `preflight`. */
  moves: readonly MoveRequest[];
  mountPoint: string;
  onClose(): void;
  /**
   * Starts the Run. `approveGates` is whether the user ticked the approval of every gated
   * Step, so none waits on its Gate card (D285).
   */
  onStartRun(paths: readonly string[], plan: Plan, approveGates: boolean): void;
}

type Phase =
  | { kind: 'loading' }
  | { kind: 'error'; message: string }
  | { kind: 'review'; plan: Plan }
  | { kind: 'preflighting'; plan: Plan }
  | { kind: 'dry-run'; plan: Plan; results: StepPreflight[] }
  | { kind: 'preflight-error'; plan: Plan; message: string };

const glyphs = {
  check: CheckIcon,
  dash: DashIcon,
  pause: PauseIcon,
  shield: ShieldIcon,
  lock: LockIcon,
  changed: ChangedIcon,
} satisfies Record<ResultGlyph, typeof CheckIcon>;

export function ReviewSheet({ paths, moves, mountPoint, onClose, onStartRun }: ReviewSheetProps) {
  const [phase, setPhase] = useState<Phase>({ kind: 'loading' });
  const [approveGates, setApproveGates] = useState(false);
  const selection = useRef([...paths]);
  const queuedMoves = useRef(moves.map((move) => ({ ...move })));
  const cancelRef = useRef<HTMLButtonElement>(null);
  const backRef = useRef<HTMLButtonElement>(null);
  const preflightAttempt = useRef(0);
  const titleId = useId();
  const hintId = useId();

  useEffect(() => {
    let active = true;
    buildPlan([...selection.current], [...queuedMoves.current]).then(
      (plan) => {
        if (active) setPhase({ kind: 'review', plan });
      },
      (reason: unknown) => {
        if (active)
          setPhase({
            kind: 'error',
            message: typeof reason === 'string' ? reason : String(reason),
          });
      },
    );
    return () => {
      active = false;
      preflightAttempt.current += 1;
    };
  }, []);

  useEffect(() => {
    if (phase.kind === 'dry-run') backRef.current?.focus();
    else cancelRef.current?.focus();
  }, [phase.kind]);

  function onDryRun() {
    if (phase.kind !== 'review' || phase.plan.steps.length === 0) return;
    const plan = phase.plan;
    const attempt = ++preflightAttempt.current;
    setPhase({ kind: 'preflighting', plan });
    preflight([...selection.current], [...queuedMoves.current], plan.fingerprint).then(
      (results) => {
        if (attempt === preflightAttempt.current) setPhase({ kind: 'dry-run', plan, results });
      },
      (reason: unknown) => {
        if (attempt === preflightAttempt.current)
          setPhase({
            kind: 'preflight-error',
            plan,
            message: typeof reason === 'string' ? reason : String(reason),
          });
      },
    );
  }

  function onKeyDown(event: KeyboardEvent<HTMLElement>) {
    if (event.key === 'Escape') {
      event.preventDefault();
      onClose();
      return;
    }
    if (event.key !== 'Tab') return;
    const controls = Array.from(
      event.currentTarget.querySelectorAll<HTMLElement>(
        'button:not([disabled]), [href], [tabindex]:not([tabindex="-1"])',
      ),
    );
    const first = controls[0];
    const last = controls[controls.length - 1];
    if (!first || !last) return;
    if (
      event.shiftKey &&
      (document.activeElement === first || !event.currentTarget.contains(document.activeElement))
    ) {
      event.preventDefault();
      last.focus();
    } else if (
      !event.shiftKey &&
      (document.activeElement === last || !event.currentTarget.contains(document.activeElement))
    ) {
      event.preventDefault();
      first.focus();
    }
  }

  const plan = 'plan' in phase ? phase.plan : null;
  const summary = plan ? summarizePlan(plan) : null;
  const canStart =
    (phase.kind === 'review' || phase.kind === 'dry-run' || phase.kind === 'preflight-error') &&
    phase.plan.steps.length > 0;
  const dryResults =
    phase.kind === 'dry-run' ? new Map(phase.results.map((r) => [r.step, r.result])) : null;
  const counts = phase.kind === 'dry-run' ? countResults(phase.results) : null;
  const gatesNeedPackage =
    phase.kind === 'dry-run' &&
    phase.results.some(({ result }) => result.kind === 'gate-needs-package');
  // Never ticked for the user: approving root Steps is their call, made here, once per Run.
  const canApprove = summary !== null && summary.gatedCount > 0 && !gatesNeedPackage;
  const approved = canApprove && approveGates;

  return (
    <div className="review-sheet-layer">
      <div className="review-sheet__backdrop" aria-hidden="true" />
      <dialog
        open
        className="review-sheet"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={hintId}
        onKeyDown={onKeyDown}
      >
        <header className="review-sheet__header">
          <div>
            <p className="label">Review plan</p>
            <h2 id={titleId}>
              {summary
                ? `${summary.stepCount} Steps on ${mountPoint} · up to ${formatBytes(summary.totalBytes)}`
                : `Review plan on ${mountPoint}`}
            </h2>
          </div>
          <button
            className="review-sheet__close"
            type="button"
            aria-label="Close"
            onClick={onClose}
          >
            <CloseIcon />
          </button>
        </header>
        {phase.kind === 'loading' && (
          <div className="review-sheet__state" role="status">
            Building the Plan…
          </div>
        )}
        {phase.kind === 'error' && (
          <div className="review-sheet__state review-sheet__error" role="alert">
            Could not build the Plan: <span className="mono">{phase.message}</span>
          </div>
        )}
        {phase.kind === 'review' && phase.plan.steps.length === 0 && (
          <div className="review-sheet__state">Nothing to run</div>
        )}
        {phase.kind === 'dry-run' && (
          <div
            className="review-sheet__dry-banner"
            role="status"
            aria-label="Nothing was run or deleted"
          >
            <InfoIcon size={16} />
            <span>Nothing was run or deleted. No command ran and polkit was not asked.</span>
          </div>
        )}
        {phase.kind === 'preflight-error' && (
          <div className="review-sheet__preflight-error" role="alert">
            Could not preflight the Plan: <span className="mono">{phase.message}</span>
          </div>
        )}
        {summary && summary.stepCount > 0 && plan && (
          <>
            <div className="review-sheet__counts">
              {counts ? (
                Object.entries(counts).map(([label, count]) => (
                  <span className="review-sheet__result-count mono" key={label}>
                    {count} {label}
                  </span>
                ))
              ) : (
                <>
                  <span className="review-sheet__user-count mono">
                    {summary.userCount} run as you
                  </span>
                  <span
                    className="review-sheet__gated-count mono"
                    role="status"
                    aria-label={`${summary.gatedCount} gated Step${summary.gatedCount === 1 ? '' : 's'}. Gated Steps ask for your password through polkit when the Run reaches them.`}
                  >
                    {summary.gatedCount} gated · need admin rights
                  </span>
                  <span className="review-sheet__total mono">
                    {summary.stepCount} Steps · {formatBytes(summary.totalBytes)} total
                  </span>
                </>
              )}
            </div>
            <div className="review-sheet__list-wrap">
              <ol
                className="review-sheet__steps"
                aria-label={dryResults ? 'Steps with preflight results' : 'Steps, in Run order'}
              >
                {plan.steps.map((step, index) => {
                  const result = dryResults?.get(step.id);
                  const view = result ? describeResult(result) : null;
                  const Glyph = view ? glyphs[view.glyph] : null;
                  // A Move runs as the user and is approved here, never through polkit (D262).
                  const isMove = step.kind.kind === 'move';
                  const gated = step.needsRoot && !isMove;
                  return (
                    <li
                      className={`review-sheet__step${gated ? ' review-sheet__step--gated' : ''}${isMove ? ' review-sheet__step--move' : ''}`}
                      key={step.id}
                    >
                      <span className="review-sheet__number mono">{index + 1}</span>
                      <span
                        className={`review-sheet__step-icon${view ? ` review-sheet__step-icon--${view.tone}` : ''}`}
                        aria-hidden="true"
                      >
                        {Glyph ? <Glyph size={14} /> : gated && <LockIcon size={14} />}
                      </span>
                      <div className="review-sheet__step-content">
                        <div className="review-sheet__step-heading">
                          <span>{step.title}</span>
                          {gated && <span className="review-sheet__badge mono">gated · admin</span>}
                          {isMove && <span className="review-sheet__badge mono">Move</span>}
                        </div>
                        {isMove ? (
                          // The four command lines exactly as they will run: copy, sync,
                          // verify, then remove the source (D264).
                          step.display.split('\n').map((line) => (
                            <code className="mono review-sheet__display" key={line}>
                              {line}
                            </code>
                          ))
                        ) : (
                          <code className="mono review-sheet__display">{step.display}</code>
                        )}
                        {view?.detail && (
                          <code
                            className={`mono review-sheet__result-detail review-sheet__result-detail--${view.tone}`}
                          >
                            {view.detail}
                          </code>
                        )}
                        {step.kind.kind === 'privileged' && (
                          <code className="mono review-sheet__op">
                            op {JSON.stringify(step.kind.op)}
                          </code>
                        )}
                      </div>
                      <div className="review-sheet__step-end">
                        {view && (
                          <span
                            className={`review-sheet__result-label review-sheet__result-label--${view.tone} mono`}
                          >
                            {view.label}
                          </span>
                        )}
                        <span className="review-sheet__size mono">
                          {formatBytes(step.expectedBytes)}
                        </span>
                      </div>
                    </li>
                  );
                })}
              </ol>
            </div>
          </>
        )}
        {phase.kind === 'dry-run' &&
          phase.results.some(({ result }) => result.kind === 'protected') && (
            <p className="review-sheet__protected-note" role="alert">
              A protected Step was found. The backend will refuse the Run.
            </p>
          )}
        <p className="review-sheet__hint" id={hintId}>
          <InfoIcon size={15} />
          <span>
            Nothing runs until you press Start run.{' '}
            {gatesNeedPackage
              ? 'This copy of Leteo has no installed helper, so gated Steps will be skipped. Install leteo-bin from the AUR, or the .deb or .rpm, to run them. Steps that run as you still run.'
              : approved
                ? 'Gated Steps run as soon as the Run reaches them; polkit asks for your password once and remembers it for a few minutes. Dismissing its dialog brings back the Authenticate card for the rest.'
                : 'Gated Steps ask for your password through polkit when the Run reaches them.'}{' '}
            On btrfs, snapshots can hold deleted data: the Run reports what was deleted and what was
            really freed.
          </span>
        </p>
        {canApprove && summary && (
          <label className="review-sheet__approve">
            <span className="volume-check">
              <input
                className="volume-check__input"
                type="checkbox"
                checked={approveGates}
                onChange={(event) => setApproveGates(event.currentTarget.checked)}
              />
              <CheckIcon size={12} className="volume-check__mark" />
            </span>
            <span>
              Run the{' '}
              {summary.gatedCount === 1 ? 'gated Step' : `${summary.gatedCount} gated Steps`}{' '}
              without asking again
            </span>
          </label>
        )}
        <footer className="review-sheet__footer">
          <span className="review-sheet__escape mono">Esc closes</span>
          <button
            className="button button--secondary"
            type="button"
            ref={cancelRef}
            onClick={onClose}
          >
            Cancel
          </button>
          {phase.kind === 'dry-run' && (
            <button
              className="button button--secondary"
              type="button"
              ref={backRef}
              onClick={() => setPhase({ kind: 'review', plan: phase.plan })}
            >
              Back to review
            </button>
          )}
          <button
            className="button button--secondary"
            type="button"
            disabled={phase.kind !== 'review' || !canStart}
            onClick={onDryRun}
          >
            Dry run
          </button>
          <button
            className="button button--primary"
            type="button"
            disabled={!canStart}
            onClick={() => {
              if (canStart && 'plan' in phase) onStartRun(selection.current, phase.plan, approved);
            }}
          >
            Start run
          </button>
        </footer>
      </dialog>
    </div>
  );
}
