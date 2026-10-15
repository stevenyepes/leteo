import { useCallback, useEffect, useState } from 'react';
import type { OwnerKind, ScanItem } from '../lib/scan';
import { getSettings } from '../lib/settings';
import type { NavId } from '../nav';
import { isStaleWorktree, projectKeyOf } from '../state/categoryTable';
import { CategoryScreen } from './CategoryScreen';
import type { CategoryBadge } from './CategoryTable';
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

/*
 * The Build artifacts instance of the Category table. A stale worktree is only flagged:
 * which rows start ticked is the Scan's `preselected` alone (D16).
 */
export function BuildArtifacts({ volume, onNavigate }: BuildArtifactsProps) {
  const [staleAfterDays, setStaleAfterDays] = useState<number | null>(null);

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

  const flagFor = useCallback(
    (item: ScanItem, nowSecs: number) =>
      staleAfterDays !== null && isStaleWorktree(item, nowSecs, staleAfterDays)
        ? 'Stale worktree'
        : null,
    [staleAfterDays],
  );

  return (
    <CategoryScreen
      volume={volume}
      onNavigate={onNavigate}
      category="build-artifacts"
      title="Build artifacts"
      emptyTitle="No build output found"
      emptyHint={
        <>
          The last Scan of <span className="mono">{volume?.mountPoint}</span> found no build output
          to reclaim.
        </>
      }
      noScanHint="Scan this Volume from the Overview to see its build output."
      badgeFor={badgeFor}
      badgeHeading="Owner"
      flagFor={flagFor}
      ageVerb="built"
      groupKeyOf={projectKeyOf}
    />
  );
}
