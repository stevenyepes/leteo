import { type ReactNode, type Ref, useId } from 'react';
import { RescanIcon } from './icons';

interface HeaderProps {
  title: string;
  version?: string;
  /** A screen's own meta line, shown in place of the version. */
  meta?: ReactNode;
  actions?: ReactNode;
}

export function Header({ title, version, meta, actions }: HeaderProps) {
  return (
    <header className="page-header">
      <div className="page-header__heading">
        <h1 className="page-header__title">{title}</h1>
        {/* Always rendered, so the header keeps its height before the version loads. */}
        {meta ? (
          <span className="page-header__meta mono">{meta}</span>
        ) : version ? (
          <span className="page-header__meta mono">v{version}</span>
        ) : (
          <span className="page-header__meta mono" aria-hidden="true">
            {' '}
          </span>
        )}
      </div>
      {actions ? <div className="page-header__actions">{actions}</div> : null}
    </header>
  );
}

const RESCAN_REASON = 'No Volume detected yet, so there is nothing to scan.';
const REVIEW_PLAN_REASON =
  'Nothing is selected yet. Scan a Volume and choose Items to build a Plan.';

interface ScanActionsProps {
  onRescan?: () => void;
  rescanDisabledReason?: string;
  onReviewPlan?: () => void;
  reviewPlanDisabledReason?: string;
  reviewPlanExpanded?: boolean;
  reviewPlanRef?: Ref<HTMLButtonElement>;
}

/*
 * A selected Volume can be rescanned while no Scan runs. An unavailable action is
 * aria-disabled, not disabled, so it keeps its tab stop: its reason is a rendered
 * element, named by aria-describedby and shown under the button on hover and on
 * keyboard focus, never only a title tooltip.
 */
export function ScanActions({
  onRescan,
  rescanDisabledReason,
  onReviewPlan,
  reviewPlanDisabledReason,
  reviewPlanExpanded,
  reviewPlanRef,
}: ScanActionsProps) {
  const rescanReasonId = useId();
  const reviewPlanReasonId = useId();
  const rescanEnabled = Boolean(onRescan) && !rescanDisabledReason;
  const rescanReason = rescanDisabledReason || RESCAN_REASON;
  const reviewPlanEnabled = Boolean(onReviewPlan) && !reviewPlanDisabledReason;
  const reviewPlanReason = reviewPlanDisabledReason || REVIEW_PLAN_REASON;
  const rescanButton = (
    <button
      type="button"
      className="button button--secondary"
      aria-disabled={rescanEnabled ? undefined : true}
      aria-describedby={rescanEnabled ? undefined : rescanReasonId}
      onClick={rescanEnabled ? onRescan : undefined}
    >
      <RescanIcon size={15} />
      Rescan
    </button>
  );
  const reviewPlanButton = (
    <button
      ref={reviewPlanRef}
      type="button"
      className="button button--primary"
      aria-disabled={reviewPlanEnabled ? undefined : true}
      aria-describedby={reviewPlanEnabled ? undefined : reviewPlanReasonId}
      aria-haspopup={reviewPlanEnabled ? 'dialog' : undefined}
      aria-expanded={reviewPlanEnabled ? (reviewPlanExpanded ?? false) : undefined}
      onClick={reviewPlanEnabled ? onReviewPlan : undefined}
    >
      Review plan
    </button>
  );

  return (
    <>
      {rescanEnabled ? (
        rescanButton
      ) : (
        <span className="action-tooltip">
          {rescanButton}
          <span id={rescanReasonId} className="action-tooltip__reason">
            {rescanReason}
          </span>
        </span>
      )}
      {reviewPlanEnabled ? (
        reviewPlanButton
      ) : (
        <span className="action-tooltip">
          {reviewPlanButton}
          <span id={reviewPlanReasonId} className="action-tooltip__reason">
            {reviewPlanReason}
          </span>
        </span>
      )}
    </>
  );
}
