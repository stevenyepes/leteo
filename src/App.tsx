import { useCallback, useEffect, useRef, useState } from 'react';
import { ComingSoon } from './components/ComingSoon';
import { History } from './components/History';
import { Overview } from './components/Overview';
import { Rail } from './components/Rail';
import { Settings } from './components/Settings';
import type { VolumeOption, VolumePickerStatus } from './components/VolumePicker';
import { listVolumes, toVolumeOption } from './lib/volumes';
import { NAV_ITEMS, type NavId } from './nav';
import { loadCached } from './state/scan';

function App() {
  // A rail list entry, or the Settings screen reached from the rail footer.
  const [active, setActive] = useState<NavId | 'settings'>('overview');
  const [volumes, setVolumes] = useState<readonly VolumeOption[]>([]);
  const [selectedVolumeId, setSelectedVolumeId] = useState<string>();
  const [volumeStatus, setVolumeStatus] = useState<VolumePickerStatus>('loading');
  const [volumeError, setVolumeError] = useState<string>();
  const label = NAV_ITEMS.find((item) => item.id === active)?.label ?? active;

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

  return (
    <div className="app-shell">
      <Rail
        active={active}
        onSelect={setActive}
        onOpenSettings={() => setActive('settings')}
        volumes={volumes}
        selectedVolumeId={selectedVolumeId}
        onSelectVolume={setSelectedVolumeId}
        volumeStatus={volumeStatus}
        volumeError={volumeError}
        onRetryVolumes={detect}
      />
      <main className="app-content">
        {active === 'overview' ? (
          <Overview
            volume={volumes.find((v) => v.id === selectedVolumeId)}
            onNavigate={setActive}
          />
        ) : active === 'settings' ? (
          <Settings />
        ) : active === 'history' ? (
          <History />
        ) : (
          <ComingSoon label={label} />
        )}
      </main>
    </div>
  );
}

export default App;
