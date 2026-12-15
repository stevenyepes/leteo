import { type ReactNode, type Ref, useCallback, useId } from 'react';
import { formatBytes } from '../lib/format';
import { itemCountLabel } from '../state/review';
import { RescanIcon } from './icons';
import { useReviewHost } from './ReviewHost';

interface HeaderProps {
  title: string;
  version?: string;
  /** A screen's own meta line, shown in place of the version. */
  meta?: ReactNode;
  actions?: ReactNode;
}

/*
 * Every screen's header. Under a review host it ends with the Plan tray, so the Plan can be
 * reviewed from any screen.
 */
export function Header({ title, version, meta, actions }: HeaderProps) {
  const host = useReviewHost();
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
      {actions || host.hosted ? (
        <div className="page-header__actions">
          {actions}
          {host.hosted ? <PlanTray /> : null}
        </div>
      ) : null}
    </header>
  );
}

const RESCAN_REASON = 'No Volume detected yet, so there is nothing to scan.';
const REVIEW_PLAN_REASON =
  'Nothing is selected yet. Scan a Volume and choose Items to build a Plan.';

interface ScanActionsProps {
  onRescan?: () => void;
  rescanDisabledReason?: string;
}

/*
 * A selected Volume can be rescanned while no Scan runs. An unavailable action, here and
 * in ReviewPlanButton, is
 * aria-disabled, not disabled, so it keeps its tab stop: its reason is a rendered
 * element, named by aria-describedby and shown under the button on hover and on
 * keyboard focus, never only a title tooltip.
 */
export function ScanActions({ onRescan, rescanDisabledReason }: ScanActionsProps) {
  const rescanReasonId = useId();
  const rescanEnabled = Boolean(onRescan) && !rescanDisabledReason;
  const rescanReason = rescanDisabledReason || RESCAN_REASON;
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

  return rescanEnabled ? (
    rescanButton
  ) : (
    <span className="action-tooltip">
      {rescanButton}
      <span id={rescanReasonId} className="action-tooltip__reason">
        {rescanReason}
      </span>
    </span>
  );
}

interface ReviewPlanButtonProps {
  onReviewPlan?: () => void;
  disabledReason?: string;
  expanded?: boolean;
  buttonRef?: Ref<HTMLButtonElement>;
  /** `primary` in a header, `secondary` beside it; primary by default. */
  variant?: 'primary' | 'secondary';
}

/** Review plan: opens the review sheet, or says why it cannot, as Rescan does. */
export function ReviewPlanButton({
  onReviewPlan,
  disabledReason,
  expanded,
  buttonRef,
  variant = 'primary',
}: ReviewPlanButtonProps) {
  const reasonId = useId();
  const enabled = Boolean(onReviewPlan) && !disabledReason;
  const reason = disabledReason || REVIEW_PLAN_REASON;
  const button = (
    <button
      ref={buttonRef}
      type="button"
      className={`button button--${variant}`}
      aria-disabled={enabled ? undefined : true}
      aria-describedby={enabled ? undefined : reasonId}
      aria-haspopup={enabled ? 'dialog' : undefined}
      aria-expanded={enabled ? (expanded ?? false) : undefined}
      onClick={enabled ? onReviewPlan : undefined}
    >
      Review plan
    </button>
  );
  return enabled ? (
    button
  ) : (
    <span className="action-tooltip">
      {button}
      <span id={reasonId} className="action-tooltip__reason">
        {reason}
      </span>
    </span>
  );
}

/*
 * The Plan as it stands on the shown Volume, moves included, and Review plan. It sits in
 * every screen's header, so the review sheet opens from wherever the user is.
 */
export function PlanTray() {
  const host = useReviewHost();
  const { setReturnFocus } = host;
  // The sheet hands focus back here when the control that opened it is gone.
  const trayRef = useCallback(
    (button: HTMLButtonElement | null) => {
      if (button) setReturnFocus(button);
    },
    [setReturnFocus],
  );
  const totals = host.totals ?? { itemCount: 0, bytes: 0 };
  return (
    <div className="plan-tray">
      <span className="plan-tray__summary">
        <span className="label">Plan</span>
        <span className="plan-tray__figures mono">
          {itemCountLabel(totals.itemCount)} · {formatBytes(totals.bytes)}
        </span>
      </span>
      <ReviewPlanButton
        onReviewPlan={host.disabledReason === undefined ? host.openPlan : undefined}
        disabledReason={host.disabledReason}
        expanded={host.open}
        buttonRef={trayRef}
      />
    </div>
  );
}
