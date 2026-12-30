import { useCallback, useEffect } from 'react';
import type { OwnerKind, ScanItem } from '../lib/scan';
import type { NavId } from '../nav';
import { isStaleWorktree, projectKeyOf } from '../state/categoryTable';
import { getSettingsState, refreshSettings, useSettings } from '../state/settings';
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

const AGENT_WORKTREE_BADGE: CategoryBadge = { label: 'Agent worktree', tone: 'cyan' };

// A whole worktree is told apart from the build output inside it. Orphan wins over the owner; an Item without one, as in an older cached Scan, shows its kind.
function badgeFor(item: ScanItem): CategoryBadge {
  if (item.agentWorktree) return AGENT_WORKTREE_BADGE;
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
  // Without the threshold no worktree is flagged, rather than flagged by a guess.
  const staleAfterDays = useSettings().settings?.staleAfterDays ?? null;

  useEffect(() => {
    // The store follows every write; it is only loaded here if nothing has loaded it yet.
    if (getSettingsState().status === 'idle') refreshSettings();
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
