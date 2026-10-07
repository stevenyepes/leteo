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

interface ScanActionsProps {
  onRescan?: () => void;
  rescanDisabledReason?: string;
}

/*
 * A selected Volume can be rescanned while no Scan runs. Disabled actions say why
 * through a tooltip and aria-describedby. The tooltip sits on a wrapper because
 * disabled buttons get no mouse events in some webviews (WebKitGTK among them).
 */
export function ScanActions({ onRescan, rescanDisabledReason }: ScanActionsProps) {
  const rescanReasonId = useId();
  const reviewPlanReasonId = useId();
  const rescanEnabled = Boolean(onRescan) && !rescanDisabledReason;
  const rescanReason = rescanDisabledReason || RESCAN_REASON;
  const rescanButton = (
    <button
      type="button"
      className="button button--secondary"
      disabled={!rescanEnabled}
      aria-describedby={rescanEnabled ? undefined : rescanReasonId}
      onClick={onRescan}
    >
      <RescanIcon size={15} />
      Rescan
    </button>
  );

  return (
    <>
      {rescanEnabled ? (
        rescanButton
      ) : (
        <>
          <span className="action-tooltip" title={rescanReason}>
            {rescanButton}
          </span>
          <span id={rescanReasonId} className="visually-hidden">
            {rescanReason}
          </span>
        </>
      )}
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
