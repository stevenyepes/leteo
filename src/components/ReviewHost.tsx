import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import type { MoveRequest } from '../lib/run';
import { cancelMove, useMoves } from '../state/moves';
import { planRequest, readOnlyPaths } from '../state/review';
import { beginRun, useRun } from '../state/run';
import { useScan } from '../state/scan';
import { FINISH_SCAN_REASON } from '../state/scanProgress';
import { deselectKeys, useSelection } from '../state/selection';
import { worktreesByPath } from '../state/worktrees';
import { ReviewSheet } from './ReviewSheet';
import type { VolumeOption } from './VolumePicker';

// The one review sheet of the app, and what every screen needs to open it: the Plan tray in
// the header, a Category screen's Review plan, and the Overview's review requests. The sheet
// sits over whichever screen is shown, and everything under it is inert while it is open.

const NOTHING_SELECTED_REASON =
  'Nothing is selected yet. Scan a Volume and choose Items to build a Plan.';
const RUNNING_REASON = 'A Run is already running.';
const SCANNING_REASON = 'A Scan is already running.';
const NO_HOST_REASON = 'Review is not available here.';

export interface ReviewHostValue {
  /** False only for a screen rendered with no host above it, which shows no Plan tray. */
  hosted: boolean;
  /** The Volume shown, whose Scan a review is of; undefined with none, or with no host. */
  volumeId?: string;
  /** Whether the review sheet is open. */
  open: boolean;
  /** The Plan's Items and size on the shown Volume; null when it has no Scan. */
  totals: { itemCount: number; bytes: number } | null;
  /** Why Review plan cannot open, or undefined when it can. */
  disabledReason?: string;
  /** Whether a review may open at all now, selected Items or not. */
  canReview: boolean;
  /** Opens the review sheet for the whole Plan: the selected Items and the queued moves. */
  openPlan(): void;
  /** Opens the review sheet for `paths` alone, such as a Step's Items on Retry. */
  openPaths(paths: readonly string[]): void;
  /** Where focus returns when the sheet closes and the control that opened it is gone. */
  setReturnFocus(element: HTMLElement | null): void;
}

const noHost: ReviewHostValue = {
  hosted: false,
  open: false,
  totals: null,
  disabledReason: NO_HOST_REASON,
  canReview: false,
  openPlan() {},
  openPaths() {},
  setReturnFocus() {},
};

const ReviewHostContext = createContext<ReviewHostValue>(noHost);

/** The review host above this screen; a screen rendered alone gets one that never opens. */
export function useReviewHost(): ReviewHostValue {
  return useContext(ReviewHostContext);
}

interface ReviewProviderProps {
  volume?: VolumeOption;
  /** Called once a reviewed Plan's Run has started. */
  onStartRun?: () => void;
  onOpenChange?: (open: boolean) => void;
  children: ReactNode;
}

interface OpenReview {
  volumeId: string;
  mountPoint: string;
  paths: string[];
  moves: MoveRequest[];
}

export function ReviewProvider({
  volume,
  onStartRun,
  onOpenChange,
  children,
}: ReviewProviderProps) {
  const [review, setReview] = useState<OpenReview | null>(null);
  const { run, report } = useScan();
  const activeRun = useRun();
  const selection = useSelection();
  const queuedMoves = useMoves();
  const opener = useRef<HTMLElement | null>(null);
  const returnFocus = useRef<HTMLElement | null>(null);
  const wasOpen = useRef(false);

  const shown = volume && report && report.volume.uuid === volume.id ? report : null;
  const request = useMemo(
    () => (shown ? planRequest(shown, selection, queuedMoves) : null),
    [shown, selection, queuedMoves],
  );
  const readOnly = useMemo(() => readOnlyPaths(shown), [shown]);
  const worktrees = useMemo(() => worktreesByPath(shown), [shown]);
  const canReview = Boolean(shown && run.phase !== 'scanning' && activeRun.phase !== 'running');
  const disabledReason =
    activeRun.phase === 'running'
      ? RUNNING_REASON
      : shown && run.phase === 'scanning'
        ? SCANNING_REASON
        : !shown && run.phase === 'cancelled' && run.volumeId === volume?.id
          ? FINISH_SCAN_REASON
          : !canReview || !request?.itemCount
            ? NOTHING_SELECTED_REASON
            : undefined;

  const close = useCallback(() => {
    setReview(null);
    onOpenChange?.(false);
  }, [onOpenChange]);

  // A review is of one Volume's Scan: switching Volume closes it before anything can run.
  useEffect(() => {
    if (review !== null && review.volumeId !== volume?.id) close();
  }, [review, volume?.id, close]);

  // Focus goes back to the control that opened the sheet, or to the Plan tray when that is
  // gone, such as a Retry button on a screen the review replaced. Not after Start run: the
  // Run view takes focus then, and an aria-disabled tray button would steal it back.
  const runStarted = useRef(false);
  useEffect(() => {
    if (review !== null) {
      wasOpen.current = true;
      return;
    }
    if (!wasOpen.current) return;
    wasOpen.current = false;
    const back = opener.current;
    opener.current = null;
    if (runStarted.current) {
      runStarted.current = false;
      return;
    }
    if (back?.isConnected && back !== document.body) back.focus();
    else returnFocus.current?.focus();
  }, [review]);

  const openWith = useCallback(
    (paths: string[], moves: MoveRequest[]) => {
      if (!volume || !canReview) return;
      opener.current =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
      setReview({ volumeId: volume.id, mountPoint: volume.mountPoint, paths, moves });
      onOpenChange?.(true);
    },
    [volume, canReview, onOpenChange],
  );

  const value = useMemo<ReviewHostValue>(
    () => ({
      hosted: true,
      volumeId: volume?.id,
      open: review !== null,
      totals: request ? { itemCount: request.itemCount, bytes: request.bytes } : null,
      disabledReason,
      canReview,
      openPlan() {
        if (request && disabledReason === undefined) openWith(request.paths, request.moves);
      },
      openPaths(paths) {
        openWith([...paths], []);
      },
      setReturnFocus(element) {
        returnFocus.current = element;
      },
    }),
    [volume?.id, review, request, disabledReason, canReview, openWith],
  );

  const active = review !== null && review.volumeId === volume?.id ? review : null;

  return (
    <ReviewHostContext.Provider value={value}>
      <div
        className="review-host"
        inert={active !== null}
        aria-hidden={active !== null || undefined}
      >
        {children}
      </div>
      {active !== null && (
        <ReviewSheet
          paths={active.paths}
          moves={active.moves}
          mountPoint={active.mountPoint}
          readOnly={readOnly}
          worktrees={worktrees}
          onClose={close}
          onLeaveOut={(keys, movePaths) => {
            // The user's own choice, made in the sheet: their selection follows it.
            deselectKeys(keys, shown);
            for (const path of movePaths) cancelMove(path);
          }}
          onStartRun={(paths, moves, plan, approveGates) => {
            if (volume?.id !== active.volumeId) return;
            beginRun(paths, moves, plan, approveGates);
            runStarted.current = true;
            close();
            onStartRun?.();
          }}
        />
      )}
    </ReviewHostContext.Provider>
  );
}
