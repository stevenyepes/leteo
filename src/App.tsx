import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { BuildArtifacts } from './components/BuildArtifacts';
import { Containers } from './components/Containers';
import { History } from './components/History';
import { LargeFiles } from './components/LargeFiles';
import { Overview } from './components/Overview';
import { PackageCaches } from './components/PackageCaches';
import { Rail } from './components/Rail';
import { ReviewProvider, useReviewHost } from './components/ReviewHost';
import { RunView, type RunViewProps } from './components/RunView';
import { Settings } from './components/Settings';
import { Snapshots } from './components/Snapshots';
import { SystemApps } from './components/SystemApps';
import type { VolumePickerStatus } from './components/VolumePicker';
import { listVolumes, toVolumeOption, type Volume } from './lib/volumes';
import type { NavId } from './nav';
import { useRun } from './state/run';
import { applyStaleAfterSecs, loadCached } from './state/scan';
import { getSettingsState, refreshSettings, useSettings } from './state/settings';

/**
 * The Volume to show: `chosen` while it is offered, else the one holding home, else the
 * first. `offered` has the ignored Volumes removed already.
 */
function pickVolume(offered: readonly Volume[], chosen: string | undefined): string | undefined {
  if (offered.some((v) => v.uuid === chosen)) return chosen;
  return (offered.find((v) => v.containsHome) ?? offered[0])?.uuid;
}

/**
 * The Run view, whose Prune selected opens the review sheet in place, over the finished Run,
 * rather than on an Overview that may be stale: the listed snapshots are Items of the held Scan
 * (D246), so the review needs no other screen. Nothing runs until Start run.
 */
function PrunableRunView(props: Omit<RunViewProps, 'onPrune'>) {
  const { openPaths } = useReviewHost();
  return <RunView {...props} onPrune={openPaths} />;
}

function App() {
  // A rail list entry, or the Settings screen reached from the rail footer.
  const [active, setActive] = useState<NavId | 'settings'>('overview');
  const [showRun, setShowRun] = useState(false);
  const [reviewOpen, setReviewOpen] = useState(false);
  // Paths a Run's Retry asked the Overview to review again; cleared once the Overview handles them.
  const [reviewRequest, setReviewRequest] = useState<readonly string[]>();
  const run = useRun();
  // Every Volume `list_volumes` found; the picker offers those not ignored in Settings.
  const [detected, setDetected] = useState<readonly Volume[]>([]);
  const [chosenVolumeId, setChosenVolumeId] = useState<string>();
  const [detectionStatus, setDetectionStatus] = useState<'loading' | 'ready' | 'error'>('loading');
  const [volumeError, setVolumeError] = useState<string>();
  const settingsState = useSettings();
  // Until the first load settles the ignored set is unknown, so nothing is offered yet. A
  // failed load ignores nothing (the store logs why) rather than hide every Volume. Once
  // settled it stays so: a reload keeps offering what was offered, and the chosen Volume.
  const [settledOnce, setSettledOnce] = useState(false);
  const settledNow = settingsState.settings !== null || settingsState.status === 'error';
  if (settledNow && !settledOnce) setSettledOnce(true);
  const settingsSettled = settledNow || settledOnce;
  const ignored = settingsState.settings?.ignoredVolumes;
  const offered = useMemo(
    () => (settingsSettled ? detected.filter((v) => !ignored?.includes(v.uuid)) : []),
    [settingsSettled, detected, ignored],
  );
  const volumes = useMemo(() => offered.map(toVolumeOption), [offered]);
  const navigate = (id: NavId | 'settings') => {
    setShowRun(false);
    setActive(id);
  };

  // Retry never starts a Run: it goes back to the Overview and re-opens review (D136). A fresh
  // array each time, since the Overview handles a request once per identity. Stable for StepRow.
  const retry = useCallback((paths: readonly string[]) => {
    setShowRun(false);
    setActive('overview');
    setReviewRequest([...paths]);
  }, []);
  const clearReviewRequest = useCallback(() => setReviewRequest(undefined), []);
  // "Rescan now" on an ended Run: back to the Overview of the Run's Volume, where the Scan shows.
  const rescan = useCallback((volumeId: string) => {
    setShowRun(false);
    setActive('overview');
    setChosenVolumeId(volumeId);
  }, []);

  // Bumped by every detection attempt and on unmount; only the latest attempt may land.
  const attempt = useRef(0);

  const detect = useCallback(() => {
    attempt.current += 1;
    const mine = attempt.current;
    setDetectionStatus('loading');
    setVolumeError(undefined);
    listVolumes().then(
      (found) => {
        if (mine !== attempt.current) return;
        setDetected(found);
        setChosenVolumeId(undefined);
        setDetectionStatus('ready');
      },
      (reason: unknown) => {
        if (mine !== attempt.current) return;
        // The picker says detection failed and why; the rest of the app carries on.
        const message = typeof reason === 'string' ? reason : String(reason);
        console.error('Volume detection failed:', message);
        setVolumeError(message);
        setDetectionStatus('error');
      },
    );
  }, []);

  useEffect(() => {
    detect();
    return () => {
      attempt.current += 1;
    };
  }, [detect]);

  useEffect(() => {
    if (getSettingsState().status === 'idle') refreshSettings();
  }, []);

  // The cache age reaches the Scan store once the Settings load, so a fresh Scan goes stale
  // at it even when no cached Scan was loaded to carry it.
  const scanStaleAfterHours = settingsState.settings?.scanStaleAfterHours;
  useEffect(() => {
    if (scanStaleAfterHours !== undefined) applyStaleAfterSecs(scanStaleAfterHours * 3600);
  }, [scanStaleAfterHours]);

  // A Volume ignored while shown falls back the way the default does; so does a fresh detection.
  const selectedVolumeId = pickVolume(offered, chosenVolumeId);
  if (selectedVolumeId !== chosenVolumeId) setChosenVolumeId(selectedVolumeId);
  const volumeStatus: VolumePickerStatus =
    detectionStatus !== 'ready'
      ? detectionStatus
      : !settingsSettled
        ? 'loading'
        : detected.length > 0 && offered.length === 0
          ? 'all-ignored'
          : 'ready';

  // Show the Volume's last Scan from the cache, at startup and on every switch.
  useEffect(() => {
    if (selectedVolumeId !== undefined) loadCached(selectedVolumeId);
  }, [selectedVolumeId]);

  // Native inert keeps the background out of tab order and the accessibility tree.
  // The focus listener also covers programmatic focus (and environments without inert).
  useLayoutEffect(() => {
    if (!reviewOpen) return;
    let lastInside: HTMLElement | null = null;
    const keepFocusInside = (event: FocusEvent) => {
      const dialog = document.querySelector<HTMLDialogElement>('.review-sheet');
      if (!dialog) return;
      const target = event.target;
      if (target instanceof HTMLElement && dialog.contains(target)) {
        lastInside = target;
        return;
      }
      const fallback = dialog.querySelector<HTMLElement>(
        '.review-sheet__footer button:not([disabled])',
      );
      const destination = lastInside && dialog.contains(lastInside) ? lastInside : fallback;
      destination?.focus();
    };
    document.addEventListener('focusin', keepFocusInside);
    return () => document.removeEventListener('focusin', keepFocusInside);
  }, [reviewOpen]);

  return (
    <div className="app-shell">
      <Rail
        active={showRun ? 'history' : active}
        modalOpen={reviewOpen}
        onSelect={navigate}
        onOpenSettings={() => navigate('settings')}
        volumes={volumes}
        selectedVolumeId={selectedVolumeId}
        onSelectVolume={setChosenVolumeId}
        volumeStatus={volumeStatus}
        volumeError={volumeError}
        onRetryVolumes={detect}
      />
      <main className="app-content">
        {/* The review sheet opens over any screen; the host makes the screen inert under it. */}
        <ReviewProvider
          volume={volumes.find((v) => v.id === selectedVolumeId)}
          onStartRun={() => setShowRun(true)}
          onOpenChange={setReviewOpen}
        >
          {!showRun && run.phase !== 'idle' ? (
            <div className="run-return">
              <span>
                {run.phase === 'running' ? 'A Run is in progress.' : 'A Run result is available.'}
              </span>
              <button
                type="button"
                className="button button--secondary"
                onClick={() => setShowRun(true)}
              >
                View Run
              </button>
            </div>
          ) : null}
          {showRun ? (
            <PrunableRunView onRetry={retry} onRescan={rescan} />
          ) : active === 'overview' ? (
            <Overview
              volume={volumes.find((v) => v.id === selectedVolumeId)}
              volumes={detected}
              onNavigate={navigate}
              reviewRequest={reviewRequest}
              onReviewRequestHandled={clearReviewRequest}
            />
          ) : active === 'settings' ? (
            <Settings />
          ) : active === 'history' ? (
            <History />
          ) : active === 'build-artifacts' ? (
            <BuildArtifacts
              volume={volumes.find((v) => v.id === selectedVolumeId)}
              onNavigate={navigate}
            />
          ) : active === 'package-caches' ? (
            <PackageCaches
              volume={volumes.find((v) => v.id === selectedVolumeId)}
              onNavigate={navigate}
            />
          ) : active === 'containers' ? (
            <Containers
              volume={volumes.find((v) => v.id === selectedVolumeId)}
              onNavigate={navigate}
            />
          ) : active === 'snapshots' ? (
            <Snapshots
              volume={volumes.find((v) => v.id === selectedVolumeId)}
              onNavigate={navigate}
            />
          ) : active === 'system-apps' ? (
            <SystemApps
              volume={volumes.find((v) => v.id === selectedVolumeId)}
              onNavigate={navigate}
            />
          ) : active === 'large-files' ? (
            <LargeFiles
              volume={volumes.find((v) => v.id === selectedVolumeId)}
              onNavigate={navigate}
            />
          ) : (
            // Every rail entry has a screen; tsc fails here if a new one is not routed.
            (active satisfies never)
          )}
        </ReviewProvider>
      </main>
    </div>
  );
}

export default App;
