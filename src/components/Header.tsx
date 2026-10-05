import { type ReactNode, useId } from 'react';
import { RescanIcon } from './icons';

interface HeaderProps {
  title: string;
  version?: string;
  actions?: ReactNode;
}

export function Header({ title, version, actions }: HeaderProps) {
  return (
    <header className="page-header">
      <div className="page-header__heading">
        <h1 className="page-header__title">{title}</h1>
        {/* Always rendered, so the header keeps its height before the version loads. */}
        {version ? (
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

/*
 * The Overview's header actions. Nothing can be scanned or planned yet, so both
 * are disabled and say why: in a tooltip, and to assistive tech through
 * aria-describedby, since a disabled button's title is not reliably announced.
 * The tooltip sits on a wrapper because disabled buttons get no mouse events in
 * some webviews (WebKitGTK among them), so a title on the button may never show.
 */
export function ScanActions() {
  const rescanReasonId = useId();
  const reviewPlanReasonId = useId();

  return (
    <>
      <span className="action-tooltip" title={RESCAN_REASON}>
        <button
          type="button"
          className="button button--secondary"
          disabled
          aria-describedby={rescanReasonId}
        >
          <RescanIcon size={15} />
          Rescan
        </button>
      </span>
      <span id={rescanReasonId} className="visually-hidden">
        {RESCAN_REASON}
      </span>
      <span className="action-tooltip" title={REVIEW_PLAN_REASON}>
        <button
          type="button"
          className="button button--primary"
          disabled
          aria-describedby={reviewPlanReasonId}
        >
          Review plan
        </button>
      </span>
      <span id={reviewPlanReasonId} className="visually-hidden">
        {REVIEW_PLAN_REASON}
      </span>
    </>
  );
}
