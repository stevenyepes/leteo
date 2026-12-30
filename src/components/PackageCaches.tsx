import type { ScanItem } from '../lib/scan';
import type { NavId } from '../nav';
import { CategoryScreen } from './CategoryScreen';
import type { CategoryBadge, HintedFlag } from './CategoryTable';
import type { VolumeOption } from './VolumePicker';

interface PackageCachesProps {
  volume?: VolumeOption;
  onNavigate: (id: NavId) => void;
}

/** The flag's hint: core's `UNPINNED_TOOLTIP` (crates/leteo-core/src/domain/toolchain.rs). */
export const UNPINNED_HINT =
  'No project on the scanned Volume pins this version, and it is not the global default. ' +
  'Pins in projects outside the scanned Volume, in directories the Scan could not read or was ' +
  'told to leave out, and inside toolchain install trees are not seen.';

const UNPINNED_FLAG: HintedFlag = { label: 'No project pins this', hint: UNPINNED_HINT };

// The tool's own label; emerald when the cache regenerates, amber when it is the user's call.
function badgeFor(item: ScanItem): CategoryBadge {
  return { label: item.label, tone: item.safety === 'regenerates' ? 'emerald' : 'amber' };
}

function toolOf(item: ScanItem): string {
  return item.label;
}

// Only a fact about the pins the Scan saw: the row stays amber, and nothing is ticked for it.
function flagFor(item: ScanItem): HintedFlag | null {
  return item.toolchain?.unpinned ? UNPINNED_FLAG : null;
}

/*
 * The Package caches instance of the Category table: what the Scan found, grouped by
 * tool, with toolchains no project pins flagged (D15). Which rows start ticked is the
 * Scan's `preselected` alone.
 */
export function PackageCaches({ volume, onNavigate }: PackageCachesProps) {
  return (
    <CategoryScreen
      volume={volume}
      onNavigate={onNavigate}
      category="package-caches"
      title="Package caches"
      emptyTitle="No package caches found"
      emptyHint={
        <>
          The last Scan of <span className="mono">{volume?.mountPoint}</span> found no package
          caches.
        </>
      }
      noScanHint="Scan this Volume from the Overview to see its package caches."
      badgeFor={badgeFor}
      badgeHeading="Tool"
      flagFor={flagFor}
      ageVerb="used"
      groupKeyOf={toolOf}
      groupLabel="Tool"
    />
  );
}
