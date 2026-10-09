import { useCallback, useEffect, useId, useMemo, useState } from 'react';
import { formatBytes, scanAgeSecs } from '../lib/format';
import type { CategoryResult, OwnerKind, ScanItem } from '../lib/scan';
import { getSettings } from '../lib/settings';
import type { NavId } from '../nav';
import { isStaleWorktree, projectKeyOf } from '../state/categoryTable';
import { useNow } from '../state/now';
import { beginScan, stopScan, useScan } from '../state/scan';
import { refreshProtectedPaths, useProtectedPaths } from '../state/selection';
import { type CategoryBadge, CategoryTable } from './CategoryTable';
import { Header } from './Header';
import type { VolumeOption } from './VolumePicker';

interface BuildArtifactsProps {
  volume?: VolumeOption;
  onNavigate: (id: NavId) => void;
}

const OWNER_BADGES: Record<OwnerKind, CategoryBadge> = {
  repo: { label: 'Repo', tone: 'slate' },
  'agent-checkout': { label: 'Agent checkout', tone: 'cyan' },
  worktree: { label: 'Worktree', tone: 'cyan' },
  'build-leftover': { label: 'Build leftover', tone: 'emerald' },
};

const ORPHAN_BADGE: CategoryBadge = { label: 'Orphan', tone: 'emerald' };

// Orphan wins over the owner; an Item without one, as in an older cached Scan, shows its kind.
function badgeFor(item: ScanItem): CategoryBadge {
  if (item.orphaned) return ORPHAN_BADGE;
  const kind = item.owner?.kind;
  const badge = kind ? OWNER_BADGES[kind] : undefined;
  return badge ?? { label: item.label, tone: 'slate' };
}

const SCANNING_REASON = 'A Scan is already running.';

function deniedText(result: CategoryResult): string {
  return result.denied === 'permission-denied' ? 'permission denied' : 'unreadable';
}

// Shown over the rows, which stay at full strength and selectable (Departure 19).
function StaleBanner({ volume, disabled }: { volume: VolumeOption; disabled: boolean }) {
  const reasonId = useId();
  return (
    <div className="stale-banner" role="status">
      <p className="stale-banner__text">
        This is the last Scan of <span className="mono">{volume.mountPoint}</span>, so sizes may be
        out of date.
      </p>
      <button
        type="button"
        className="button button--primary stale-banner__action"
        disabled={disabled}
        aria-describedby={disabled ? reasonId : undefined}
        onClick={() => beginScan(volume.id)}
      >
        Rescan
      </button>
      {disabled ? (
        <span id={reasonId} className="visually-hidden">
          {SCANNING_REASON}
        </span>
      ) : null}
    </div>
  );
}

/*
 * The Build artifacts instance of the Category table. A stale worktree is only flagged:
 * which rows start ticked is the Scan's `preselected` alone (D16).
 */
export function BuildArtifacts({ volume, onNavigate }: BuildArtifactsProps) {
  const { run, report, staleAfterSecs } = useScan();
  const protectedPaths = useProtectedPaths();
  // Ticks while the screen sits idle, so the ages and the stale banner keep up.
  const now = useNow();
  const nowSecs = Math.floor(now / 1000);
  const [staleAfterDays, setStaleAfterDays] = useState<number | null>(null);

  // The Scan marked the paths protected when it ran; this applies the ones protected since.
  useEffect(() => {
    refreshProtectedPaths();
  }, []);

  useEffect(() => {
    let active = true;
    getSettings().then(
      (settings) => {
        if (active) setStaleAfterDays(settings.staleAfterDays);
      },
      (reason: unknown) => {
        // Without the threshold no worktree is flagged, rather than flagged by a guess.
        console.error('[leteo] could not load the settings:', reason);
      },
    );
    return () => {
      active = false;
    };
  }, []);

  const scanning = volume && run.phase === 'scanning' && run.volumeId === volume.id;
  const error = volume && run.phase === 'error' && run.volumeId === volume.id;
  const result = volume && report && report.volume.uuid === volume.id ? report : null;
  const results = useMemo(
    () =>
      result ? result.categories.filter((category) => category.category === 'build-artifacts') : [],
    [result],
  );
  const items = useMemo(() => results.flatMap((category) => category.items), [results]);
  const denied = results.filter((category) => category.denied !== null);
  const errors = results.filter((category) => category.error !== null);
  const stale = result !== null && scanAgeSecs(result.scannedAt, now) > staleAfterSecs;

  const flagFor = useCallback(
    (item: ScanItem) =>
      staleAfterDays !== null && isStaleWorktree(item, nowSecs, staleAfterDays)
        ? 'Stale worktree'
        : null,
    [nowSecs, staleAfterDays],
  );

  return (
    <div className="build-artifacts">
      <Header title="Build artifacts" />
      <div className="build-artifacts__body">
        {scanning ? (
          <section className="build-artifacts__panel glass-panel scan-progress">
            <div role="status">
              <h2>Scanning {volume.mountPoint}</h2>
            </div>
            <dl>
              <dt>Files</dt>
              <dd className="mono">{run.progress?.files.toLocaleString('en-US') ?? '—'}</dd>
              <dt>Bytes</dt>
              <dd className="mono">{run.progress ? formatBytes(run.progress.bytes) : '—'}</dd>
              <dt>Current path</dt>
              <dd className="mono scan-progress__path" title={run.progress?.currentPath}>
                {run.progress?.currentPath ?? '—'}
              </dd>
            </dl>
            <button type="button" className="button button--secondary" onClick={stopScan}>
              Cancel
            </button>
            <p>Nothing found so far is kept.</p>
          </section>
        ) : error ? (
          <section className="build-artifacts__panel glass-panel" role="alert">
            <h2>Couldn't scan {volume.mountPoint}</h2>
            <p className="mono">{run.message}</p>
            <button
              type="button"
              className="button button--primary"
              onClick={() => beginScan(volume.id)}
            >
              Try again
            </button>
          </section>
        ) : volume && result ? (
          <>
            {stale ? <StaleBanner volume={volume} disabled={run.phase === 'scanning'} /> : null}
            {denied.length ? (
              <ul className="denied-list" aria-label="Not measured">
                {denied.map((category) => (
                  <li key={category.id}>
                    {category.label} — {deniedText(category)}, so its size is not counted.
                  </li>
                ))}
              </ul>
            ) : null}
            {errors.length ? (
              <ul className="category-errors" aria-label="Detector errors">
                {errors.map((category) => (
                  <li key={category.id}>
                    {category.label}: {category.error}
                  </li>
                ))}
              </ul>
            ) : null}
            {items.length ? (
              <CategoryTable
                label="Build artifacts"
                items={items}
                badgeFor={badgeFor}
                badgeHeading="Owner"
                flagFor={flagFor}
                ageVerb="built"
                groupKeyOf={projectKeyOf}
                nowSecs={nowSecs}
                protectedPaths={protectedPaths}
                onUpdatePlan={() => onNavigate('overview')}
              />
            ) : (
              <section className="build-artifacts__panel glass-panel">
                <div className="empty-state">
                  <h2 className="empty-state__title">No build output found</h2>
                  <p className="empty-state__hint">
                    The last Scan of <span className="mono">{volume.mountPoint}</span> found no
                    build output to reclaim.
                  </p>
                </div>
              </section>
            )}
          </>
        ) : (
          <section className="build-artifacts__panel glass-panel">
            <div className="empty-state">
              <h2 className="empty-state__title">No Scan yet</h2>
              <p className="empty-state__hint">
                Scan this Volume from the Overview to see its build output.
              </p>
            </div>
          </section>
        )}
      </div>
    </div>
  );
}
