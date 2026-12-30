import { type KeyboardEvent, useCallback, useEffect, useId, useRef, useState } from 'react';
import { formatBytes } from '../lib/format';
import {
  buildPlan,
  type MoveRequest,
  type Plan,
  preflight,
  type StepId,
  type StepPreflight,
} from '../lib/run';
import type { AgentWorktree } from '../lib/scan';
import {
  countResults,
  describeResult,
  leaveOutRequest,
  READ_ONLY_HINT,
  type ResultGlyph,
  stepCountLabel,
  stepsThatWontRun,
  summarizePlan,
} from '../state/review';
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
import { WorktreeDetails } from './WorktreeDetails';

interface ReviewSheetProps {
  paths: readonly string[];
  /** The queued moves, sent beside the selection to `buildPlan` and `preflight`. */
  moves: readonly MoveRequest[];
  mountPoint: string;
  /**
   * The paths of the Scan's Items that hold a non-empty read-only folder: a Step covering one
   * carries the read-only hint, since it may fail partway.
   */
  readOnly?: ReadonlySet<string>;
  /** The Scan's agent worktrees, by path: a Step removing one says what goes with it. */
  worktrees?: ReadonlyMap<string, AgentWorktree>;
  onClose(): void;
  /**
   * The user left Steps out: `keys` are the selection keys and `movePaths` the queued moves
   * the sheet dropped before rebuilding the Plan, so the shared selection can follow.
   */
  onLeaveOut?(keys: readonly string[], movePaths: readonly string[]): void;
  /**
   * Starts the Run with the selection and moves the reviewed Plan was built from.
   * `approveGates` is whether the user ticked the approval of every gated Step, so none
   * waits on its Gate card (D285).
   */
  onStartRun(
    paths: readonly string[],
    moves: readonly MoveRequest[],
    plan: Plan,
    approveGates: boolean,
  ): void;
}

/** What the last leave-out did, said in the sheet so nothing leaves the Plan silently. */
interface LeftOut {
  titles: string[];
  /** Whether the approval of the gated Steps was ticked, and so was cleared. */
  approvalCleared: boolean;
  /** None of the Steps' Items could be told apart in the selection, so nothing changed. */
  unmatched: boolean;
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

export function ReviewSheet({
  paths,
  moves,
  mountPoint,
  readOnly,
  worktrees,
  onClose,
  onLeaveOut,
  onStartRun,
}: ReviewSheetProps) {
  const [phase, setPhase] = useState<Phase>({ kind: 'loading' });
  const [approveGates, setApproveGates] = useState(false);
  const [leftOut, setLeftOut] = useState<LeftOut | null>(null);
  const selection = useRef([...paths]);
  const queuedMoves = useRef(moves.map((move) => ({ ...move })));
  const cancelRef = useRef<HTMLButtonElement>(null);
  const backRef = useRef<HTMLButtonElement>(null);
  // Bumped by every build and preflight, and on unmount: only the latest answer lands.
  const attempt = useRef(0);
  const titleId = useId();
  const hintId = useId();

  // Builds the Plan from the sheet's selection and moves; a rebuild gives a new fingerprint.
  const build = useCallback(() => {
    const mine = ++attempt.current;
    setPhase({ kind: 'loading' });
    buildPlan([...selection.current], [...queuedMoves.current]).then(
      (plan) => {
        if (mine === attempt.current) setPhase({ kind: 'review', plan });
      },
      (reason: unknown) => {
        if (mine === attempt.current)
          setPhase({
            kind: 'error',
            message: typeof reason === 'string' ? reason : String(reason),
          });
      },
    );
  }, []);

  useEffect(() => {
    build();
    return () => {
      attempt.current += 1;
    };
  }, [build]);

  useEffect(() => {
    if (phase.kind === 'dry-run' || phase.kind === 'preflight-error') backRef.current?.focus();
    else cancelRef.current?.focus();
  }, [phase.kind]);

  // Leaves Steps out by unticking what makes them up, then rebuilds the Plan the normal way.
  function leaveOut(stepIds: readonly StepId[]) {
    if (!canEdit || !('plan' in phase)) return;
    const steps = phase.plan.steps.filter((step) => stepIds.includes(step.id));
    if (steps.length === 0) return;
    const { keys, movePaths } = leaveOutRequest(steps, selection.current, queuedMoves.current);
    const titles = steps.map((step) => step.title);
    if (keys.length === 0 && movePaths.length === 0) {
      setLeftOut({ titles, approvalCleared: false, unmatched: true });
      return;
    }
    selection.current = selection.current.filter((key) => !keys.includes(key));
    queuedMoves.current = queuedMoves.current.filter((move) => !movePaths.includes(move.path));
    onLeaveOut?.(keys, movePaths);
    setLeftOut({ titles, approvalCleared: approveGates, unmatched: false });
    // The gated Steps may change with the Plan: their approval is asked for again.
    setApproveGates(false);
    build();
  }

  function onDryRun() {
    if (phase.kind !== 'review' || phase.plan.steps.length === 0) return;
    const plan = phase.plan;
    const mine = ++attempt.current;
    setPhase({ kind: 'preflighting', plan });
    preflight([...selection.current], [...queuedMoves.current], plan.fingerprint).then(
      (results) => {
        if (mine === attempt.current) setPhase({ kind: 'dry-run', plan, results });
      },
      (reason: unknown) => {
        if (mine === attempt.current)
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
        'button:not([disabled]), input:not([disabled]), summary, [href], [tabindex]:not([tabindex="-1"])',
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
  // A Step can be left out whenever the Plan is shown and nothing is in flight.
  const canEdit =
    phase.kind === 'review' || phase.kind === 'dry-run' || phase.kind === 'preflight-error';
  const canStart = canEdit && phase.plan.steps.length > 0;
  const wontRun = phase.kind === 'dry-run' ? stepsThatWontRun(phase.results) : [];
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
                  // By its command: another Item, such as a bytecode cache, may sit at the root.
                  const worktree =
                    step.kind.kind === 'user-command' && step.kind.argv[0] === 'git'
                      ? worktrees?.get(step.itemPaths[0] ?? '')
                      : undefined;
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
                        {worktree && <WorktreeDetails worktree={worktree} />}
                        {readOnly && step.itemPaths.some((path) => readOnly.has(path)) && (
                          <span className="review-sheet__step-hint">{READ_ONLY_HINT}</span>
                        )}
                        {view?.detail && (
                          <code
                            className={`mono review-sheet__result-detail review-sheet__result-detail--${view.tone}`}
                          >
                            {view.detail}
                          </code>
                        )}
                        {step.kind.kind === 'privileged' && (
                          // The helper's raw op, for whoever wants it; the line above is
                          // what runs, in words the user reads.
                          <details className="review-sheet__details">
                            <summary className="review-sheet__details-toggle">Details</summary>
                            <code className="mono review-sheet__op">
                              op {JSON.stringify(step.kind.op)}
                            </code>
                          </details>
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
                        <button
                          type="button"
                          className="review-sheet__leave-out"
                          aria-label={`Leave out Step ${index + 1}: ${step.title}`}
                          disabled={!canEdit}
                          onClick={() => leaveOut([step.id])}
                        >
                          Leave out
                        </button>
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
        {wontRun.length > 0 && (
          <div className="review-sheet__wont-run">
            <span>
              {wontRun.length === 1
                ? '1 Step will not run as things stand.'
                : `${wontRun.length} Steps will not run as things stand.`}
            </span>
            <button
              className="button button--secondary"
              type="button"
              onClick={() => leaveOut(wontRun)}
            >
              Leave out {stepCountLabel(wontRun.length)} that won't run
            </button>
          </div>
        )}
        {leftOut && (
          <p className="review-sheet__left-out" role="status">
            {leftOut.unmatched ? "Couldn't leave out " : 'Left out '}
            {leftOut.titles.length === 1 ? '' : `${leftOut.titles.length} Steps: `}
            <span className="mono">{leftOut.titles.join(', ')}</span>
            {leftOut.unmatched
              ? '. Its Items could not be told apart in this review; untick them on their Category screen.'
              : `. ${leftOut.titles.length === 1 ? 'It is' : 'They are'} out of your selection now, and the Plan was rebuilt.`}
            {leftOut.approvalCleared ? ' Tick the approval of gated Steps again to keep it.' : ''}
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
          {(phase.kind === 'dry-run' || phase.kind === 'preflight-error') && (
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
              if (canStart && 'plan' in phase)
                onStartRun(selection.current, queuedMoves.current, phase.plan, approved);
            }}
          >
            Start run
          </button>
        </footer>
      </dialog>
    </div>
  );
}
