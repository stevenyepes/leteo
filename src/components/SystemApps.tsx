import type { ScanItem } from '../lib/scan';
import type { NavId } from '../nav';
import { CategoryScreen } from './CategoryScreen';
import type { CategoryBadge } from './CategoryTable';
import type { VolumeOption } from './VolumePicker';

interface SystemAppsProps {
  volume?: VolumeOption;
  onNavigate: (id: NavId) => void;
}

// The detector's own label; emerald when the space regenerates, amber when it is the user's call.
function badgeFor(item: ScanItem): CategoryBadge {
  return { label: item.label, tone: item.safety === 'regenerates' ? 'emerald' : 'amber' };
}

// A privileged clean needs polkit, so it is set apart from what the user's account can free.
function sectionOf(item: ScanItem): string {
  return item.clean.kind === 'privileged' ? 'Needs admin rights' : 'Your account';
}

/*
 * The System & apps instance of the Category table: app caches, Trash and what is left
 * in ~/.cache, grouped by Section. Only what the Scan found is listed — no rows for
 * detectors that do not exist yet (Decision 8).
 */
export function SystemApps({ volume, onNavigate }: SystemAppsProps) {
  return (
    <CategoryScreen
      volume={volume}
      onNavigate={onNavigate}
      category="system-apps"
      title="System & apps"
      emptyTitle="No app caches found"
      emptyHint={
        <>
          The last Scan of <span className="mono">{volume?.mountPoint}</span> found no app caches or
          Trash.
        </>
      }
      noScanHint="Scan this Volume from the Overview to see its app caches and Trash."
      badgeFor={badgeFor}
      badgeHeading="Kind"
      ageVerb="used"
      groupKeyOf={sectionOf}
      groupLabel="Section"
    />
  );
}
