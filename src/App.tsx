import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { BuildArtifacts } from './components/BuildArtifacts';
import { ComingSoon } from './components/ComingSoon';
import { Containers } from './components/Containers';
import { History } from './components/History';
import { Overview } from './components/Overview';
import { PackageCaches } from './components/PackageCaches';
import { Rail } from './components/Rail';
import { RunView } from './components/RunView';
import { Settings } from './components/Settings';
import { SystemApps } from './components/SystemApps';
import type { VolumeOption, VolumePickerStatus } from './components/VolumePicker';
import { listVolumes, toVolumeOption } from './lib/volumes';
import { NAV_ITEMS, type NavId } from './nav';
import { useRun } from './state/run';
import { loadCached } from './state/scan';

function App() {
  // A rail list entry, or the Settings screen reached from the rail footer.
  const [active, setActive] = useState<NavId | 'settings'>('overview');
  const [showRun, setShowRun] = useState(false);
  const [reviewOpen, setReviewOpen] = useState(false);
  // Paths a Run's Retry asked the Overview to review again; cleared once the Overview handles them.
  const [reviewRequest, setReviewRequest] = useState<readonly string[]>();
  const run = useRun();
  const [volumes, setVolumes] = useState<readonly VolumeOption[]>([]);
  const [selectedVolumeId, setSelectedVolumeId] = useState<string>();
  const [volumeStatus, setVolumeStatus] = useState<VolumePickerStatus>('loading');
  const [volumeError, setVolumeError] = useState<string>();
  const label = NAV_ITEMS.find((item) => item.id === active)?.label ?? active;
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

  // Bumped by every detection attempt and on unmount; only the latest attempt may land.
  const attempt = useRef(0);

  const detect = useCallback(() => {
    attempt.current += 1;
    const mine = attempt.current;
    setVolumeStatus('loading');
    setVolumeError(undefined);
    listVolumes().then(
      (detected) => {
        if (mine !== attempt.current) return;
        // Default to the Volume holding home, else the first.
        const home = detected.find((v) => v.containsHome) ?? detected[0];
        setVolumes(detected.map(toVolumeOption));
        setSelectedVolumeId(home?.uuid);
        setVolumeStatus('ready');
      },
      (reason: unknown) => {
        if (mine !== attempt.current) return;
        // The picker says detection failed and why; the rest of the app carries on.
        const message = typeof reason === 'string' ? reason : String(reason);
        console.error('Volume detection failed:', message);
        setVolumeError(message);
        setVolumeStatus('error');
      },
    );
  }, []);

  useEffect(() => {
    detect();
    return () => {
      attempt.current += 1;
    };
  }, [detect]);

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
        onSelectVolume={setSelectedVolumeId}
        volumeStatus={volumeStatus}
        volumeError={volumeError}
        onRetryVolumes={detect}
      />
      <main className="app-content">
        {!showRun && run.phase !== 'idle' ? (
          <div className="run-return" inert={reviewOpen} aria-hidden={reviewOpen || undefined}>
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
          <RunView onRetry={retry} />
        ) : active === 'overview' ? (
          <Overview
            volume={volumes.find((v) => v.id === selectedVolumeId)}
            onNavigate={navigate}
            onStartRun={() => setShowRun(true)}
            onReviewOpenChange={setReviewOpen}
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
        ) : active === 'system-apps' ? (
          <SystemApps
            volume={volumes.find((v) => v.id === selectedVolumeId)}
            onNavigate={navigate}
          />
        ) : (
          <ComingSoon label={label} />
        )}
      </main>
    </div>
  );
}

export default App;
