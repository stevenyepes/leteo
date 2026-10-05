import { useEffect, useState } from 'react';
import { getAppInfo } from '../lib/appInfo';
import { Header, ScanActions } from './Header';

/*
 * The empty Overview. Nothing has been scanned yet, so every panel shows its
 * empty state; the app version is the only value read from the backend.
 */
export function Overview() {
  const [version, setVersion] = useState<string>();

  useEffect(() => {
    let active = true;
    getAppInfo().then(
      (info) => {
        if (active) setVersion(info.version);
      },
      () => {
        // No backend: leave the version empty rather than show a guess.
      },
    );
    return () => {
      active = false;
    };
  }, []);

  return (
    <div className="overview">
      <Header title="Overview" version={version} actions={<ScanActions />} />
      <div className="overview__body">
        <section
          className="overview__panel overview__panel--wide glass-panel"
          aria-labelledby="overview-volumes"
        >
          <h2 id="overview-volumes" className="label">
            Volumes
          </h2>
          <div className="empty-state">
            <p className="empty-state__title">No scan yet</p>
            <p className="empty-state__hint">
              Scan your volumes to see where the space goes and what can be freed.
            </p>
            <button type="button" className="button button--primary" disabled>
              Scan
            </button>
          </div>
        </section>
        <section className="overview__panel glass-panel" aria-labelledby="overview-summary">
          <h2 id="overview-summary" className="label">
            Summary
          </h2>
          <div className="empty-state">
            <p className="empty-state__title">No scan yet</p>
            <p className="empty-state__hint">Reclaimable space appears here after a scan.</p>
          </div>
        </section>
      </div>
    </div>
  );
}
